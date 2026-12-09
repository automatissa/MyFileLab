//! Image operations: load upright, enhance (same maths as Pillow's ImageEnhance),
//! convert / batch export.

use crate::fsutil::{atomic_write, file_name, same_file};
use anyhow::{Context, Result, anyhow, bail};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Rgba, RgbaImage};
use rayon::prelude::*;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Open an image and apply its EXIF rotation, like Pillow's `exif_transpose`.
pub fn load(path: &Path) -> Result<DynamicImage> {
    let name = file_name(path);
    let mut decoder = ImageReader::open(path)
        .with_context(|| format!("Could not open '{name}'"))?
        .with_guessed_format()?
        .into_decoder()
        .map_err(|e| anyhow!("Could not read image '{name}': {e}"))?;
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder)
        .map_err(|e| anyhow!("Could not read image '{name}': {e}"))?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    Ok(img)
}

/// Pillow's exact RGB -> L conversion (ITU-R 601-2, fixed point, rounded).
fn luma(p: &Rgba<u8>) -> u8 {
    ((p[0] as u32 * 19595 + p[1] as u32 * 38470 + p[2] as u32 * 7471 + 0x8000) >> 16) as u8
}

/// out = degenerate + factor * (img - degenerate), on RGB only; alpha untouched.
/// Truncates like Pillow's `Image.blend`, so results match the Python app.
fn blend(img: &RgbaImage, degenerate: &RgbaImage, factor: f32) -> RgbaImage {
    let mut out = img.clone();
    let deg: &[u8] = degenerate.as_raw();
    out.par_chunks_mut(4)
        .zip(deg.par_chunks(4))
        .for_each(|(o, d)| {
            for c in 0..3 {
                let v = d[c] as f32 + factor * (o[c] as f32 - d[c] as f32);
                o[c] = v.clamp(0.0, 255.0) as u8;
            }
        });
    out
}

fn brightness(img: &RgbaImage, f: f32) -> RgbaImage {
    let black = RgbaImage::from_pixel(img.width(), img.height(), Rgba([0, 0, 0, 255]));
    blend(img, &black, f)
}

fn contrast(img: &RgbaImage, f: f32) -> RgbaImage {
    let n = (img.width() as f64 * img.height() as f64).max(1.0);
    let sum: u64 = img
        .as_raw()
        .par_chunks(4)
        .map(|p| luma(&Rgba([p[0], p[1], p[2], 255])) as u64)
        .sum();
    let mean = (sum as f64 / n + 0.5) as u8;
    let gray = RgbaImage::from_pixel(img.width(), img.height(), Rgba([mean, mean, mean, 255]));
    blend(img, &gray, f)
}

fn color(img: &RgbaImage, f: f32) -> RgbaImage {
    let mut gray = img.clone();
    gray.par_chunks_mut(4).for_each(|p| {
        let l = luma(&Rgba([p[0], p[1], p[2], p[3]]));
        p[0] = l;
        p[1] = l;
        p[2] = l;
    });
    blend(img, &gray, f)
}

fn sharpness(img: &RgbaImage, f: f32) -> RgbaImage {
    // Pillow's SMOOTH kernel [[1,1,1],[1,5,1],[1,1,1]] / 13; borders unchanged.
    let (w, h) = img.dimensions();
    let mut smooth = img.clone();
    if w >= 3 && h >= 3 {
        let src = img.as_raw();
        let stride = w as usize * 4;
        smooth
            .par_chunks_mut(stride)
            .enumerate()
            .filter(|(y, _)| *y >= 1 && *y < h as usize - 1)
            .for_each(|(y, row)| {
                for x in 1..w as usize - 1 {
                    let mut acc = [0f32; 3];
                    for dy in 0..3 {
                        for dx in 0..3 {
                            let k = if dx == 1 && dy == 1 { 5.0 } else { 1.0 };
                            let i = (y + dy - 1) * stride + (x + dx - 1) * 4;
                            for c in 0..3 {
                                acc[c] += k * src[i + c] as f32;
                            }
                        }
                    }
                    for c in 0..3 {
                        row[x * 4 + c] = (acc[c] / 13.0).round().clamp(0.0, 255.0) as u8;
                    }
                }
            });
    }
    blend(img, &smooth, f)
}

#[derive(Clone, Copy, Debug)]
pub struct Enhance {
    pub brightness: f32,
    pub contrast: f32,
    pub sharpness: f32,
    pub color: f32,
}

impl Default for Enhance {
    fn default() -> Self {
        Self {
            brightness: 1.0,
            contrast: 1.0,
            sharpness: 1.0,
            color: 1.0,
        }
    }
}

/// Same order as the Python app: brightness, contrast, sharpness, color.
pub fn enhance(img: &DynamicImage, e: Enhance) -> DynamicImage {
    let had_alpha = img.color().has_alpha();
    let mut px = img.to_rgba8();
    if e.brightness != 1.0 {
        px = brightness(&px, e.brightness);
    }
    if e.contrast != 1.0 {
        px = contrast(&px, e.contrast);
    }
    if e.sharpness != 1.0 {
        px = sharpness(&px, e.sharpness);
    }
    if e.color != 1.0 {
        px = color(&px, e.color);
    }
    let out = DynamicImage::ImageRgba8(px);
    if had_alpha {
        out
    } else {
        DynamicImage::ImageRgb8(out.to_rgb8())
    }
}

/// Put a transparent image on a white background (for JPEG/BMP).
pub fn flatten(img: &DynamicImage) -> DynamicImage {
    if !img.color().has_alpha() {
        return DynamicImage::ImageRgb8(img.to_rgb8());
    }
    let rgba = img.to_rgba8();
    let mut out = image::RgbImage::new(rgba.width(), rgba.height());
    for (o, p) in out.pixels_mut().zip(rgba.pixels()) {
        let a = p[3] as f32 / 255.0;
        for c in 0..3 {
            o[c] = (p[c] as f32 * a + 255.0 * (1.0 - a)).round() as u8;
        }
    }
    DynamicImage::ImageRgb8(out)
}

pub fn format_from_name(name: &str) -> Result<ImageFormat> {
    Ok(match name.to_ascii_lowercase().as_str() {
        "jpeg" | "jpg" => ImageFormat::Jpeg,
        "png" => ImageFormat::Png,
        "webp" => ImageFormat::WebP,
        "bmp" => ImageFormat::Bmp,
        "tif" | "tiff" => ImageFormat::Tiff,
        other => bail!("Unsupported image format '{other}'."),
    })
}

fn extension(fmt: ImageFormat) -> &'static str {
    match fmt {
        ImageFormat::Jpeg => "jpg",
        ImageFormat::WebP => "webp",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Tiff => "tif",
        _ => "png",
    }
}

/// Save `img` as `fmt`. JPEG uses `quality` (1-100). WebP is lossless here
/// (the pure-Rust encoder has no lossy mode).
pub fn save(img: &DynamicImage, out: &Path, fmt: ImageFormat, quality: u8) -> Result<()> {
    let img = match fmt {
        ImageFormat::Jpeg | ImageFormat::Bmp => flatten(img),
        _ => img.clone(),
    };
    atomic_write(out, |f| {
        let mut w = std::io::BufWriter::new(f);
        match fmt {
            ImageFormat::Jpeg => {
                let enc = JpegEncoder::new_with_quality(&mut w, quality.clamp(1, 100));
                img.write_with_encoder(enc)?;
            }
            _ => img.write_to(&mut w, fmt)?,
        }
        Ok(())
    })
    .with_context(|| format!("Could not save '{}'", file_name(out)))
}

pub fn enhance_file(src: &Path, out: &Path, e: Enhance) -> Result<()> {
    let ext = out
        .extension()
        .or(src.extension())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "png".into());
    let fmt = format_from_name(&ext).unwrap_or(ImageFormat::Png);
    save(&enhance(&load(src)?, e), out, fmt, 95)
}

pub struct ExportResult {
    pub written: Vec<PathBuf>,
    pub failed: Vec<String>,
}

/// Convert many images in parallel. Never overwrites an existing file or a source.
pub fn batch_export(
    files: &[PathBuf],
    out_dir: &Path,
    fmt: ImageFormat,
    quality: u8,
) -> ExportResult {
    // Pick every output name up front so parallel jobs can't collide.
    let mut taken: HashSet<PathBuf> = HashSet::new();
    let jobs: Vec<(&PathBuf, PathBuf)> = files
        .iter()
        .map(|src| {
            let stem = src.file_stem().unwrap_or_default().to_string_lossy();
            let mut dest = out_dir.join(format!("{stem}.{}", extension(fmt)));
            let mut n = 2;
            while dest.exists() || same_file(src, &dest) || taken.contains(&dest) {
                dest = out_dir.join(format!("{stem} ({n}).{}", extension(fmt)));
                n += 1;
            }
            taken.insert(dest.clone());
            (src, dest)
        })
        .collect();
    let results: Vec<Result<PathBuf, String>> = jobs
        .into_par_iter()
        .map(|(src, dest)| {
            load(src)
                .and_then(|img| save(&img, &dest, fmt, quality))
                .map(|()| dest)
                .map_err(|e| format!("{}: {e:#}", file_name(src)))
        })
        .collect();
    let mut res = ExportResult {
        written: vec![],
        failed: vec![],
    };
    for r in results {
        match r {
            Ok(p) => res.written.push(p),
            Err(e) => res.failed.push(e),
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enhance_keeps_transparency() {
        let img = DynamicImage::ImageRgba8(RgbaImage::from_pixel(4, 4, Rgba([255, 0, 0, 0])));
        let out = enhance(
            &img,
            Enhance {
                brightness: 1.5,
                contrast: 1.2,
                ..Default::default()
            },
        );
        assert!(out.color().has_alpha());
        assert_eq!(out.to_rgba8().get_pixel(0, 0)[3], 0);
    }

    #[test]
    fn flatten_is_white() {
        let img = DynamicImage::ImageRgba8(RgbaImage::from_pixel(2, 2, Rgba([0, 0, 0, 0])));
        assert_eq!(flatten(&img).to_rgb8().get_pixel(0, 0).0, [255, 255, 255]);
    }

    #[test]
    fn brightness_half_is_half() {
        let img = DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            1,
            1,
            image::Rgb([200, 100, 50]),
        ));
        let out = enhance(
            &img,
            Enhance {
                brightness: 0.5,
                ..Default::default()
            },
        );
        assert_eq!(out.to_rgb8().get_pixel(0, 0).0, [100, 50, 25]);
    }

    #[test]
    fn export_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.png");
        let b = dir.path().join("a.jpg");
        RgbaImage::from_pixel(3, 3, Rgba([0, 0, 0, 0]))
            .save(&a)
            .unwrap();
        image::RgbImage::from_pixel(3, 3, image::Rgb([255, 0, 0]))
            .save(&b)
            .unwrap();
        let before = std::fs::read(&b).unwrap();
        let r = batch_export(&[a, b.clone()], dir.path(), ImageFormat::Jpeg, 90);
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        assert_eq!(std::fs::read(&b).unwrap(), before);
        assert_eq!(r.written.len(), 2);
    }

    #[test]
    fn bad_file_is_reported_not_fatal() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("broken.png");
        std::fs::write(&bad, b"not an image").unwrap();
        let r = batch_export(&[bad], dir.path(), ImageFormat::Png, 90);
        assert_eq!(r.failed.len(), 1);
        assert!(r.failed[0].contains("broken.png"));
    }
}
