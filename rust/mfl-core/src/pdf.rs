//! PDF operations on top of lopdf: info, merge, split, delete pages, metadata.

use crate::fsutil::{atomic_write, file_name};
use crate::pages::{parse_page_groups, parse_page_range};
use anyhow::{Context, Result, anyhow, bail};
use lopdf::{
    Dictionary, Document, Error as PdfError, Object, ObjectId, decode_text_string, text_string,
};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// Metadata fields, in the same order and with the same keys as the Python app.
pub const META_KEYS: [(&str, &str); 8] = [
    ("title", "Title"),
    ("author", "Author"),
    ("subject", "Subject"),
    ("keywords", "Keywords"),
    ("creator", "Creator"),
    ("producer", "Producer"),
    ("created", "CreationDate"),
    ("modified", "ModDate"),
];

/// Open a PDF. PDFs with only an owner password ("can open, can't edit") are
/// unlocked; PDFs that need a password to open get a clear error.
pub fn open(path: &Path) -> Result<Document> {
    let name = file_name(path);
    // Loading with the empty password unlocks owner-password-only PDFs and is a
    // no-op for normal ones.
    let doc = match Document::load_with_password(path, "") {
        Ok(d) => d,
        Err(PdfError::IO(e)) => return Err(anyhow!("Could not read '{name}': {e}")),
        Err(PdfError::InvalidPassword) if has_inline_encrypt(path) => bail!(unsupported_msg(&name)),
        Err(PdfError::InvalidPassword) => bail!(locked_msg(&name)),
        Err(e) => return Err(anyhow!("'{name}' is not a valid PDF or is damaged ({e}).")),
    };
    // lopdf cannot decrypt an /Encrypt dictionary written inline in the trailer
    // (MuPDF does this). It then "loads" with no objects. Never treat that as
    // a valid empty document.
    if doc.trailer.has(b"Encrypt") && !doc.was_encrypted() {
        bail!(unsupported_msg(&name));
    }
    if doc.get_pages().is_empty() {
        bail!("'{name}' has no pages or is damaged.");
    }
    Ok(doc)
}

fn has_inline_encrypt(path: &Path) -> bool {
    Document::load(path)
        .map(|d| matches!(d.trailer.get(b"Encrypt"), Ok(Object::Dictionary(_))))
        .unwrap_or(false)
}

fn locked_msg(name: &str) -> String {
    format!("'{name}' is password-protected. Remove the password first, then try again.")
}

/// Callers (the Python app) look for "UNSUPPORTED_ENCRYPTION" to fall back.
fn unsupported_msg(name: &str) -> String {
    format!(
        "UNSUPPORTED_ENCRYPTION: '{name}' uses an encryption layout the Rust core can't read yet."
    )
}

fn save(doc: &mut Document, out: &Path) -> Result<()> {
    atomic_write(out, |f| {
        let mut buf = std::io::BufWriter::new(f);
        doc.save_to(&mut buf).context("Could not write the PDF")?;
        Ok(())
    })
}

// ── info ─────────────────────────────────────────────────────────────────────

#[derive(Serialize)]
pub struct Info {
    pub pages: u32,
    pub encrypted: bool,
    pub metadata: BTreeMap<String, Option<String>>,
}

pub fn info(path: &Path) -> Result<Info> {
    let doc = open(path)?;
    Ok(Info {
        pages: doc.get_pages().len() as u32,
        encrypted: doc.was_encrypted(),
        metadata: read_metadata_doc(&doc),
    })
}

// ── page selection ───────────────────────────────────────────────────────────

/// Copy of `doc` that keeps only `keep` (1-based). Catalog, outlines and forms
/// are kept; objects only used by removed pages are dropped.
fn keep_pages(doc: &Document, keep: &[u32]) -> Result<Document> {
    let total = doc.get_pages().len() as u32;
    let keep: HashSet<u32> = keep.iter().copied().collect();
    let remove: Vec<u32> = (1..=total).filter(|p| !keep.contains(p)).collect();
    if remove.len() as u32 == total {
        bail!("Cannot delete all pages from the document.");
    }
    let mut out = doc.clone();
    if !remove.is_empty() {
        out.delete_pages(&remove);
        out.prune_objects();
    }
    Ok(out)
}

/// Remove pages, e.g. "1, 3, 5-10".
pub fn delete_pages(src: &Path, ranges: &str, out: &Path) -> Result<u32> {
    let doc = open(src)?;
    let total = doc.get_pages().len() as u32;
    if ranges.trim().is_empty() {
        bail!("Please specify pages to delete.");
    }
    let remove: HashSet<u32> = parse_page_range(ranges, total)?.into_iter().collect();
    let keep: Vec<u32> = (1..=total).filter(|p| !remove.contains(p)).collect();
    let mut result = keep_pages(&doc, &keep)?;
    save(&mut result, out)?;
    Ok(keep.len() as u32)
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn push_refs(obj: &Object, skip_parent: bool, out: &mut Vec<ObjectId>) {
    match obj {
        Object::Reference(id) => out.push(*id),
        Object::Array(a) => a.iter().for_each(|o| push_refs(o, false, out)),
        Object::Dictionary(d) => d
            .iter()
            .filter(|(k, _)| !(skip_parent && k.as_slice() == b"Parent"))
            .for_each(|(_, o)| push_refs(o, false, out)),
        Object::Stream(s) => s.dict.iter().for_each(|(_, o)| push_refs(o, false, out)),
        _ => {}
    }
}

/// New document with only `pages` (1-based), copying just the objects those
/// pages use. Cost depends on the pages kept, not on the whole file, which
/// makes splitting a big PDF fast.
fn extract_pages(doc: &Document, pages: &[u32]) -> Result<Document> {
    let all = doc.get_pages();
    let selected: Vec<ObjectId> = pages
        .iter()
        .map(|n| {
            all.get(n)
                .copied()
                .ok_or_else(|| anyhow!("Page {n} does not exist."))
        })
        .collect::<Result<_>>()?;
    let selected_set: HashSet<ObjectId> = selected.iter().copied().collect();
    let mut out = Document::with_version(doc.version.clone());
    let pages_id = (doc.max_id + 1, 0);
    let catalog_id = (doc.max_id + 2, 0);

    let mut queue = Vec::new();
    for &id in &selected {
        let mut page = doc.get_dictionary(id)?.clone();
        for key in [&b"MediaBox"[..], b"CropBox", b"Resources", b"Rotate"] {
            if !page.has(key)
                && let Some(v) = inherited(doc, id, key)
            {
                page.set(key.to_vec(), v);
            }
        }
        if !page.has(b"MediaBox") {
            page.set("MediaBox", vec![0.into(), 0.into(), 612.into(), 792.into()]);
        }
        page.set("Parent", pages_id);
        let page = Object::Dictionary(page);
        push_refs(&page, true, &mut queue);
        out.objects.insert(id, page);
    }
    if let Ok(Object::Reference(info)) = doc.trailer.get(b"Info") {
        queue.push(*info);
        out.trailer.set("Info", *info);
    }
    let mut seen: HashSet<ObjectId> = selected_set.clone();
    while let Some(id) = queue.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Ok(obj) = doc.get_object(id) else {
            continue;
        };
        // Links/annotations may point at other pages: don't drag those pages in.
        if obj.type_name().ok() == Some(b"Page".as_slice())
            || obj.type_name().ok() == Some(b"Pages".as_slice())
        {
            continue;
        }
        push_refs(obj, false, &mut queue);
        out.objects.insert(id, obj.clone());
    }

    let mut tree = Dictionary::new();
    tree.set("Type", Object::Name(b"Pages".to_vec()));
    tree.set("Count", selected.len() as u32);
    tree.set(
        "Kids",
        selected
            .into_iter()
            .map(Object::Reference)
            .collect::<Vec<_>>(),
    );
    out.objects.insert(pages_id, Object::Dictionary(tree));
    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", pages_id);
    out.objects.insert(catalog_id, Object::Dictionary(catalog));
    out.trailer.set("Root", catalog_id);
    out.max_id = catalog_id.0;
    out.renumber_objects();
    Ok(out)
}

fn write_groups(doc: &Document, jobs: Vec<(Vec<u32>, PathBuf)>) -> Result<Vec<PathBuf>> {
    use rayon::prelude::*;
    jobs.into_par_iter()
        .map(|(pages, out)| {
            save(&mut extract_pages(doc, &pages)?, &out)?;
            Ok(out)
        })
        .collect()
}

/// One PDF per page: `<name>_page_<n>.pdf`.
pub fn split_pages(src: &Path, out_dir: &Path) -> Result<Vec<PathBuf>> {
    let doc = open(src)?;
    let total = doc.get_pages().len() as u32;
    let base = stem(src);
    let jobs = (1..=total)
        .map(|n| (vec![n], out_dir.join(format!("{base}_page_{n}.pdf"))))
        .collect();
    write_groups(&doc, jobs)
}

/// One PDF per range: "1-3, 5" -> `<name>_p1-3.pdf`, `<name>_p5.pdf`.
pub fn split_ranges(src: &Path, ranges: &str, out_dir: &Path) -> Result<Vec<PathBuf>> {
    let doc = open(src)?;
    let groups = parse_page_groups(ranges, doc.get_pages().len() as u32)?;
    let base = stem(src);
    let jobs = groups
        .into_iter()
        .map(|g| {
            let (first, last) = (g[0], g[g.len() - 1]);
            let name = if first == last {
                format!("{base}_p{first}.pdf")
            } else {
                format!("{base}_p{first}-{last}.pdf")
            };
            (g, out_dir.join(name))
        })
        .collect();
    write_groups(&doc, jobs)
}

// ── merge ────────────────────────────────────────────────────────────────────

/// Walk up the page tree to find an inherited attribute (MediaBox, Resources...).
fn inherited(doc: &Document, page: ObjectId, key: &[u8]) -> Option<Object> {
    let mut current = page;
    let mut seen = HashSet::new();
    while seen.insert(current) {
        let node = doc.get_dictionary(current).ok()?;
        if let Ok(v) = node.get(key) {
            match doc.dereference(v) {
                Ok((_, Object::Null)) | Err(_) => {}
                Ok(_) => return Some(v.clone()),
            }
        }
        current = node.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

/// Copy inherited attributes onto each page, so pages can move to a new tree.
fn materialize(doc: &mut Document) {
    for id in doc.get_pages().into_values() {
        let Ok(mut page) = doc.get_dictionary(id).cloned() else {
            continue;
        };
        let media = inherited(doc, id, b"MediaBox")
            .unwrap_or_else(|| vec![0.into(), 0.into(), 612.into(), 792.into()].into());
        let crop = inherited(doc, id, b"CropBox").unwrap_or_else(|| media.clone());
        let res = inherited(doc, id, b"Resources").unwrap_or_else(|| Dictionary::new().into());
        let rot = inherited(doc, id, b"Rotate").unwrap_or(Object::Integer(0));
        page.set("MediaBox", media);
        page.set("CropBox", crop);
        page.set("Resources", res);
        page.set("Rotate", rot);
        doc.objects.insert(id, Object::Dictionary(page));
    }
}

/// Merge PDFs. Each input has an optional page range ("" = all pages).
pub fn merge(inputs: &[(PathBuf, String)], out: &Path) -> Result<u32> {
    if inputs.is_empty() {
        bail!("The file list is empty.");
    }
    let mut merged = Document::with_version("1.7");
    let pages_id = merged.new_object_id();
    let mut kids: Vec<Object> = Vec::new();
    let mut next_id = pages_id.0 + 1;

    for (path, ranges) in inputs {
        let mut doc = open(path)?;
        let total = doc.get_pages().len() as u32;
        let wanted =
            parse_page_range(ranges, total).with_context(|| format!("In '{}'", file_name(path)))?;
        if wanted.len() as u32 != total {
            doc = keep_pages(&doc, &wanted)?;
        }
        materialize(&mut doc);
        doc.renumber_objects_with(next_id);
        next_id = doc.max_id + 1;

        let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
        let page_set: HashSet<ObjectId> = page_ids.iter().copied().collect();
        for (id, obj) in doc.objects {
            match obj.type_name().unwrap_or(b"") {
                // Old tree nodes are replaced by our own; outlines don't survive a merge.
                b"Catalog" | b"Pages" | b"Outlines" | b"Outline" => {}
                b"Page" if !page_set.contains(&id) => {}
                b"Page" => {
                    let mut d = obj.as_dict()?.clone();
                    d.set("Parent", pages_id);
                    merged.objects.insert(id, Object::Dictionary(d));
                }
                _ => {
                    merged.objects.insert(id, obj);
                }
            }
        }
        kids.extend(page_ids.into_iter().map(Object::Reference));
    }

    if kids.is_empty() {
        bail!("The merged document contains no pages.");
    }
    let count = kids.len() as u32;
    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Kids", kids);
    pages.set("Count", count);
    merged.objects.insert(pages_id, Object::Dictionary(pages));
    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", pages_id);
    let catalog_id = merged.add_object(catalog);
    merged.trailer.set("Root", catalog_id);
    merged.max_id = merged.objects.keys().map(|k| k.0).max().unwrap_or(0);
    merged.prune_objects();
    merged.renumber_objects();
    save(&mut merged, out)?;
    Ok(count)
}

// ── metadata ─────────────────────────────────────────────────────────────────

fn info_dict(doc: &Document) -> Option<&Dictionary> {
    match doc.trailer.get(b"Info").ok()? {
        Object::Reference(id) => doc.get_dictionary(*id).ok(),
        Object::Dictionary(d) => Some(d),
        _ => None,
    }
}

fn read_metadata_doc(doc: &Document) -> BTreeMap<String, Option<String>> {
    let info = info_dict(doc);
    META_KEYS
        .iter()
        .map(|(key, pdf_key)| {
            let val = info
                .and_then(|d| d.get(pdf_key.as_bytes()).ok())
                .and_then(|o| match o {
                    Object::Reference(id) => doc.get_object(*id).ok(),
                    other => Some(other),
                })
                .and_then(|o| decode_text_string(o).ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            (key.to_string(), val)
        })
        .collect()
}

pub fn read_metadata(path: &Path) -> Result<BTreeMap<String, Option<String>>> {
    Ok(read_metadata_doc(&open(path)?))
}

/// Update metadata in place. `""` removes a field; keys not given are kept.
pub fn write_metadata(path: &Path, changes: &BTreeMap<String, String>) -> Result<()> {
    for key in changes.keys() {
        if !META_KEYS.iter().any(|(k, _)| k == key) {
            bail!("Unknown metadata field '{key}'.");
        }
    }
    let mut doc = open(path)?;
    if doc.was_encrypted() {
        // Saving would silently drop the encryption, so refuse instead.
        bail!("Encrypted PDFs are not supported by the Metadata Editor yet.");
    }
    let mut info = info_dict(&doc).cloned().unwrap_or_default();
    for (key, pdf_key) in META_KEYS {
        match changes.get(key).map(String::as_str) {
            None => {}
            Some("") => {
                info.remove(pdf_key.as_bytes());
            }
            Some(v) => info.set(pdf_key, text_string(v)),
        }
    }
    let info_id = match doc.trailer.get(b"Info") {
        Ok(Object::Reference(id)) => *id,
        _ => doc.new_object_id(),
    };
    doc.objects.insert(info_id, Object::Dictionary(info));
    doc.trailer.set("Info", info_id);
    save(&mut doc, path)
}
