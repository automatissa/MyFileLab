//! Office (docx / xlsx / pptx) metadata in docProps/core.xml and docProps/app.xml.
//!
//! Edits are surgical: only the bytes of the changed elements are replaced,
//! and every other ZIP entry is copied as-is without recompressing.
//! quick-xml never resolves external entities or loads DTDs, so XXE is not possible.

use crate::fsutil::{atomic_write, file_name};
use anyhow::{Context, Result, anyhow, bail};
use quick_xml::escape::{escape, unescape};
use quick_xml::events::Event;
use quick_xml::reader::Reader;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

const NS_DC: &str = "http://purl.org/dc/elements/1.1/";
const NS_CP: &str = "http://schemas.openxmlformats.org/package/2006/metadata/core-properties";
const NS_DCTERMS: &str = "http://purl.org/dc/terms/";
const NS_XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";

/// (our key, local name, prefix, namespace) in core.xml
const CORE: [(&str, &str, &str, &str); 10] = [
    ("title", "title", "dc", NS_DC),
    ("author", "creator", "dc", NS_DC),
    ("subject", "subject", "dc", NS_DC),
    ("description", "description", "dc", NS_DC),
    ("last_mod_by", "lastModifiedBy", "cp", NS_CP),
    ("keywords", "keywords", "cp", NS_CP),
    ("category", "category", "cp", NS_CP),
    ("revision", "revision", "cp", NS_CP),
    ("created", "created", "dcterms", NS_DCTERMS),
    ("modified", "modified", "dcterms", NS_DCTERMS),
];

/// (our key, element name) in app.xml (default namespace)
const APP: [(&str, &str); 11] = [
    ("application", "Application"),
    ("app_version", "AppVersion"),
    ("template", "Template"),
    ("company", "Company"),
    ("manager", "Manager"),
    ("pages", "Pages"),
    ("words", "Words"),
    ("characters", "Characters"),
    ("lines", "Lines"),
    ("paragraphs", "Paragraphs"),
    ("total_time", "TotalTime"),
];

const CORE_XML: &str = "docProps/core.xml";
const APP_XML: &str = "docProps/app.xml";
/// Metadata parts are tiny; refuse anything bigger (zip-bomb guard).
const MAX_PART: u64 = 4 * 1024 * 1024;

/// A direct child of the root element and where it sits in the text.
struct Field {
    local: String,
    qname: String,
    /// byte range of the whole element, `<a ...>value</a>` or `<a/>`
    span: (usize, usize),
    /// raw start tag, e.g. `<dcterms:created xsi:type="dcterms:W3CDTF">`
    open_tag: String,
    value: Option<String>,
}

struct Parsed {
    fields: Vec<Field>,
    /// where `</root>` starts, for inserting new elements
    root_end: usize,
}

fn parse(xml: &str) -> Result<Parsed> {
    let mut r = Reader::from_str(xml);
    let mut depth = 0usize;
    let mut fields = Vec::new();
    let mut current: Option<(String, String, usize, String, usize)> = None; // local, qname, start, open_tag, content_start
    let mut root_end = None;
    loop {
        let before = r.buffer_position() as usize;
        let ev = r.read_event().map_err(|e| anyhow!("Invalid XML: {e}"))?;
        let after = r.buffer_position() as usize;
        match ev {
            Event::DocType(_) => bail!("Document type declarations are not allowed in metadata."),
            Event::Start(s) => {
                depth += 1;
                if depth == 2 {
                    let local = s.local_name().as_ref().to_string();
                    let qname = s.name().as_ref().to_string();
                    current = Some((local, qname, before, xml[before..after].to_string(), after));
                }
            }
            Event::Empty(s) if depth == 1 => {
                let raw = &xml[before..after];
                let open = format!(
                    "{}>",
                    raw.trim_end_matches('>').trim_end_matches('/').trim_end()
                );
                fields.push(Field {
                    local: s.local_name().as_ref().to_string(),
                    qname: s.name().as_ref().to_string(),
                    span: (before, after),
                    open_tag: open,
                    value: None,
                });
            }
            Event::End(_) => {
                if depth == 2 {
                    if let Some((local, qname, start, open_tag, content_start)) = current.take() {
                        let raw = &xml[content_start..before];
                        let value = unescape(raw)
                            .map(|v| v.trim().to_string())
                            .unwrap_or_default();
                        fields.push(Field {
                            local,
                            qname,
                            span: (start, after),
                            open_tag,
                            value: (!value.is_empty()).then_some(value),
                        });
                    }
                } else if depth == 1 {
                    root_end = Some(before);
                }
                depth = depth.saturating_sub(1);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(Parsed {
        fields,
        root_end: root_end.ok_or_else(|| anyhow!("Invalid XML: no root element"))?,
    })
}

fn read_part<R: Read + std::io::Seek>(
    zip: &mut ZipArchive<R>,
    name: &str,
) -> Result<Option<String>> {
    let mut f = match zip.by_name(name) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if f.size() > MAX_PART {
        bail!("{name} is unexpectedly large.");
    }
    let mut s = String::new();
    f.by_ref().take(MAX_PART).read_to_string(&mut s)?;
    Ok(Some(s))
}

fn open_zip(path: &Path) -> Result<ZipArchive<std::fs::File>> {
    let f = std::fs::File::open(path)
        .with_context(|| format!("Could not open '{}'", file_name(path)))?;
    ZipArchive::new(f).map_err(|_| anyhow!("'{}' is not a valid Office file.", file_name(path)))
}

pub fn read_metadata(path: &Path) -> Result<BTreeMap<String, Option<String>>> {
    let mut zip = open_zip(path)?;
    let mut out = BTreeMap::new();
    for (key, ..) in CORE {
        out.insert(key.to_string(), None);
    }
    for (key, _) in APP {
        out.insert(key.to_string(), None);
    }
    if let Some(xml) = read_part(&mut zip, CORE_XML)? {
        for f in parse(&xml)?.fields {
            if let Some((key, ..)) = CORE.iter().find(|(_, local, ..)| *local == f.local) {
                out.insert(key.to_string(), f.value);
            }
        }
    }
    if let Some(xml) = read_part(&mut zip, APP_XML)? {
        for f in parse(&xml)?.fields {
            if let Some((key, _)) = APP.iter().find(|(_, name)| *name == f.local) {
                out.insert(key.to_string(), f.value);
            }
        }
    }
    Ok(out)
}

/// Apply changes to one XML part. `wanted` maps local name -> new value ("" = remove).
fn edit_part(xml: &str, wanted: &[(&str, String, String)]) -> Result<String> {
    // wanted: (local name, value, xml to use if the element must be created)
    let parsed = parse(xml)?;
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for (local, value, new_elem) in wanted {
        let existing: Vec<&Field> = parsed.fields.iter().filter(|f| f.local == *local).collect();
        if existing.is_empty() {
            if !value.is_empty() {
                edits.push((parsed.root_end, parsed.root_end, new_elem.clone()));
            }
            continue;
        }
        for (i, f) in existing.iter().enumerate() {
            let replacement = if value.is_empty() || i > 0 {
                String::new()
            } else {
                format!("{}{}</{}>", f.open_tag, escape(value.as_str()), f.qname)
            };
            edits.push((f.span.0, f.span.1, replacement));
        }
    }
    edits.sort_by_key(|e| (e.0, e.1));
    let mut out = String::with_capacity(xml.len() + 256);
    let mut pos = 0;
    for (start, end, text) in edits {
        out.push_str(&xml[pos..start]);
        out.push_str(&text);
        pos = end;
    }
    out.push_str(&xml[pos..]);
    parse(&out).context("internal error: edited XML is invalid")?;
    Ok(out)
}

/// Update metadata in place. `""` removes a field; keys not given are kept.
pub fn write_metadata(path: &Path, changes: &BTreeMap<String, String>) -> Result<()> {
    let mut core_wanted = Vec::new();
    let mut app_wanted = Vec::new();
    for (key, value) in changes {
        if let Some((_, local, prefix, ns)) = CORE.iter().find(|(k, ..)| k == key) {
            let v = escape(value.as_str());
            let elem = if *prefix == "dcterms" {
                format!(
                    "<dcterms:{local} xmlns:dcterms=\"{ns}\" xmlns:xsi=\"{NS_XSI}\" \
                     xsi:type=\"dcterms:W3CDTF\">{v}</dcterms:{local}>"
                )
            } else {
                format!("<{prefix}:{local} xmlns:{prefix}=\"{ns}\">{v}</{prefix}:{local}>")
            };
            core_wanted.push((*local, value.clone(), elem));
        } else if let Some((_, name)) = APP.iter().find(|(k, _)| k == key) {
            let elem = format!("<{name}>{}</{name}>", escape(value.as_str()));
            app_wanted.push((*name, value.clone(), elem));
        } else {
            bail!("Unknown metadata field '{key}'.");
        }
    }

    let mut zip = open_zip(path)?;
    let mut new_parts: BTreeMap<&str, String> = BTreeMap::new();
    for (part, wanted) in [(CORE_XML, &core_wanted), (APP_XML, &app_wanted)] {
        if wanted.is_empty() {
            continue;
        }
        match read_part(&mut zip, part)? {
            Some(xml) => {
                new_parts.insert(part, edit_part(&xml, wanted)?);
            }
            None if wanted.iter().any(|w| !w.1.is_empty()) => {
                bail!("This file has no {part}; adding one is not supported yet.")
            }
            None => {}
        }
    }
    if new_parts.is_empty() {
        return Ok(());
    }

    atomic_write(path, |f| {
        let mut w = ZipWriter::new(std::io::BufWriter::new(f));
        for i in 0..zip.len() {
            let name = zip.by_index_raw(i)?.name()?.to_string();
            if let Some(xml) = new_parts.get(name.as_str()) {
                let entry = zip.by_index_raw(i)?;
                let opts = SimpleFileOptions::default().compression_method(entry.compression());
                drop(entry);
                w.start_file(name, opts)?;
                w.write_all(xml.as_bytes())?;
            } else {
                w.raw_copy_file(zip.by_index_raw(i)?)?;
            }
        }
        w.finish()?.flush()?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CORE_SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:title>Old &amp; gold</dc:title><dc:creator>Me</dc:creator><cp:keywords/><dcterms:created xsi:type="dcterms:W3CDTF">2024-01-01T00:00:00Z</dcterms:created></cp:coreProperties>"#;

    #[test]
    fn parse_reads_values_and_entities() {
        let p = parse(CORE_SAMPLE).unwrap();
        let get = |n: &str| {
            p.fields
                .iter()
                .find(|f| f.local == n)
                .unwrap()
                .value
                .clone()
        };
        assert_eq!(get("title").as_deref(), Some("Old & gold"));
        assert_eq!(get("keywords"), None);
    }

    #[test]
    fn edit_replaces_removes_and_adds_without_touching_the_rest() {
        let out = edit_part(
            CORE_SAMPLE,
            &[
                ("title", "A < B".into(), String::new()),
                ("creator", "".into(), String::new()),
                ("keywords", "k1".into(), String::new()),
                (
                    "subject",
                    "New".into(),
                    "<dc:subject>New</dc:subject>".into(),
                ),
            ],
        )
        .unwrap();
        assert!(out.contains("<dc:title>A &lt; B</dc:title>"));
        assert!(!out.contains("creator"));
        assert!(out.contains("<cp:keywords>k1</cp:keywords>"));
        assert!(out.contains("<dc:subject>New</dc:subject></cp:coreProperties>"));
        assert!(out.contains(
            r#"<dcterms:created xsi:type="dcterms:W3CDTF">2024-01-01T00:00:00Z</dcterms:created>"#
        ));
    }

    #[test]
    fn doctype_is_rejected() {
        let xml = r#"<?xml version="1.0"?><!DOCTYPE x [<!ENTITY s SYSTEM "file:///etc/passwd">]><r><t>&s;</t></r>"#;
        assert!(parse(xml).is_err());
    }
}
