//! `mfl`: command-line front end for mfl-core.
//!
//! Every command prints one JSON object on stdout:
//!   {"ok": true, ...}                    on success (exit code 0)
//!   {"ok": false, "error": "message"}    on failure (exit code 1)
//! so callers (the Python app, scripts, a future UI) never parse free text.

use anyhow::{Result, bail};
use clap::{Args, Parser, Subcommand};
use mfl_core::{images, office, pdf};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "mfl",
    version,
    about = "MyFileLab core: PDF, image and metadata tools"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// PDF tools
    #[command(subcommand)]
    Pdf(PdfCmd),
    /// Image tools
    #[command(subcommand)]
    Image(ImageCmd),
    /// Office (docx/xlsx/pptx) metadata
    #[command(subcommand)]
    Office(MetaCmd),
}

#[derive(Subcommand)]
enum PdfCmd {
    /// Page count, encryption and metadata
    Info { file: PathBuf },
    /// Merge PDFs in order
    Merge {
        /// Output file
        #[arg(short, long)]
        output: PathBuf,
        /// Input PDFs
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Page range per input, same order as files ("" = all). Give none or one per file.
        #[arg(long = "pages")]
        pages: Vec<String>,
    },
    /// Split into single pages, or into one file per range
    Split {
        file: PathBuf,
        /// Output folder
        #[arg(short = 'd', long = "dir")]
        out_dir: PathBuf,
        /// e.g. "1-3, 5, 7-9" (one file per range). Omit for one file per page.
        #[arg(long)]
        ranges: Option<String>,
    },
    /// Delete pages, e.g. "1, 3, 5-10"
    Delete {
        file: PathBuf,
        #[arg(long)]
        pages: String,
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Read or write document metadata
    #[command(subcommand)]
    Meta(MetaCmd),
}

#[derive(Subcommand)]
enum MetaCmd {
    /// Print metadata
    Get { file: PathBuf },
    /// Change metadata in place: --set title=Hello --set author=   (empty = remove)
    Set {
        file: PathBuf,
        #[arg(long = "set", value_name = "KEY=VALUE", required = true)]
        set: Vec<String>,
    },
}

#[derive(Args)]
struct EnhanceArgs {
    #[arg(long, default_value_t = 1.0)]
    brightness: f32,
    #[arg(long, default_value_t = 1.0)]
    contrast: f32,
    #[arg(long, default_value_t = 1.0)]
    sharpness: f32,
    #[arg(long, default_value_t = 1.0)]
    color: f32,
}

#[derive(Subcommand)]
enum ImageCmd {
    /// Convert images to another format (never overwrites existing files)
    Convert {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        #[arg(short = 'd', long = "dir")]
        out_dir: PathBuf,
        /// jpeg, png, webp, bmp, tiff
        #[arg(long, default_value = "jpeg")]
        format: String,
        /// JPEG quality 1-100 (WebP output is lossless)
        #[arg(long, default_value_t = 90)]
        quality: u8,
    },
    /// Brightness / contrast / sharpness / color, like the Enhance tool
    Enhance {
        file: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
        #[command(flatten)]
        e: EnhanceArgs,
    },
}

fn parse_sets(sets: &[String]) -> Result<BTreeMap<String, String>> {
    sets.iter()
        .map(|s| match s.split_once('=') {
            Some((k, v)) => Ok((k.trim().to_string(), v.trim().to_string())),
            None => bail!("'{s}' must look like key=value"),
        })
        .collect()
}

fn paths(v: &[PathBuf]) -> Vec<String> {
    v.iter().map(|p| p.display().to_string()).collect()
}

fn run(cli: Cli) -> Result<Value> {
    Ok(match cli.cmd {
        Cmd::Pdf(PdfCmd::Info { file }) => json!(pdf::info(&file)?),
        Cmd::Pdf(PdfCmd::Merge {
            output,
            files,
            pages,
        }) => {
            if !pages.is_empty() && pages.len() != files.len() {
                bail!("Give one --pages per file (or none).");
            }
            let inputs: Vec<(PathBuf, String)> = files
                .into_iter()
                .enumerate()
                .map(|(i, f)| (f, pages.get(i).cloned().unwrap_or_default()))
                .collect();
            json!({ "pages": pdf::merge(&inputs, &output)?, "output": output })
        }
        Cmd::Pdf(PdfCmd::Split {
            file,
            out_dir,
            ranges,
        }) => {
            let files = match ranges {
                Some(r) => pdf::split_ranges(&file, &r, &out_dir)?,
                None => pdf::split_pages(&file, &out_dir)?,
            };
            json!({ "files": paths(&files) })
        }
        Cmd::Pdf(PdfCmd::Delete {
            file,
            pages,
            output,
        }) => {
            json!({ "pages": pdf::delete_pages(&file, &pages, &output)?, "output": output })
        }
        Cmd::Pdf(PdfCmd::Meta(MetaCmd::Get { file })) => {
            json!({ "metadata": pdf::read_metadata(&file)? })
        }
        Cmd::Pdf(PdfCmd::Meta(MetaCmd::Set { file, set })) => {
            pdf::write_metadata(&file, &parse_sets(&set)?)?;
            json!({ "metadata": pdf::read_metadata(&file)? })
        }
        Cmd::Office(MetaCmd::Get { file }) => json!({ "metadata": office::read_metadata(&file)? }),
        Cmd::Office(MetaCmd::Set { file, set }) => {
            office::write_metadata(&file, &parse_sets(&set)?)?;
            json!({ "metadata": office::read_metadata(&file)? })
        }
        Cmd::Image(ImageCmd::Convert {
            files,
            out_dir,
            format,
            quality,
        }) => {
            let fmt = images::format_from_name(&format)?;
            let r = images::batch_export(&files, &out_dir, fmt, quality);
            if r.written.is_empty() && !r.failed.is_empty() {
                bail!("All images failed:\n{}", r.failed.join("\n"));
            }
            json!({ "files": paths(&r.written), "failed": r.failed })
        }
        Cmd::Image(ImageCmd::Enhance { file, output, e }) => {
            let e = images::Enhance {
                brightness: e.brightness,
                contrast: e.contrast,
                sharpness: e.sharpness,
                color: e.color,
            };
            images::enhance_file(&file, &output, e)?;
            json!({ "output": output })
        }
    })
}

fn main() {
    let cli = Cli::parse();
    let (out, code) = match run(cli) {
        Ok(Value::Object(mut m)) => {
            m.insert("ok".into(), Value::Bool(true));
            (Value::Object(m), 0)
        }
        Ok(other) => (json!({ "ok": true, "result": other }), 0),
        Err(e) => (json!({ "ok": false, "error": format!("{e:#}") }), 1),
    };
    println!("{out}");
    std::process::exit(code);
}
