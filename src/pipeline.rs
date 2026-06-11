use std::fs;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageReader};
use rayon::prelude::*;
use walkdir::WalkDir;

use crate::naming::{plan_outputs, NamingOpts};

#[derive(Clone, Copy, PartialEq)]
pub enum OutFormat {
    Keep,
    Jpeg,
    Png,
    WebP,
}

#[derive(Clone)]
pub struct Settings {
    pub src: PathBuf,
    pub dst: PathBuf,
    pub recursive: bool,
    pub collapse: bool,
    pub rename_word: Option<String>,
    pub max_w: Option<u32>,
    pub max_h: Option<u32>,
    pub format: OutFormat,
    pub jpeg_quality: u8,
    pub webp_quality: u8,
}

pub struct Stats {
    pub in_dims: (u32, u32),
    pub out_dims: (u32, u32),
    pub in_bytes: u64,
    pub out_bytes: u64,
}

pub struct FileReport {
    pub src: PathBuf,
    pub out: PathBuf,
    pub result: Result<Stats, String>,
}

pub enum Msg {
    Total(usize),
    Done(FileReport),
    Finished { elapsed: std::time::Duration },
}

const EXTS: &[&str] = &["jpg", "jpeg", "png", "webp", "bmp", "tif", "tiff"];

pub fn scan(root: &Path, recursive: bool) -> Vec<PathBuf> {
    let max_depth = if recursive { usize::MAX } else { 1 };
    WalkDir::new(root)
        .max_depth(max_depth)
        .sort_by_file_name()
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .filter(|p| {
            p.extension()
                .map(|e| EXTS.contains(&e.to_string_lossy().to_lowercase().as_str()))
                .unwrap_or(false)
        })
        .collect()
}

pub fn run(settings: Settings, tx: Sender<Msg>, cancel: Arc<AtomicBool>) {
    let files = scan(&settings.src, settings.recursive);
    let out_ext = match settings.format {
        OutFormat::Keep => None,
        OutFormat::Jpeg => Some("jpg"),
        OutFormat::Png => Some("png"),
        OutFormat::WebP => Some("webp"),
    };
    let outs = plan_outputs(
        &files,
        &settings.src,
        &settings.dst,
        &NamingOpts {
            rename_word: settings.rename_word.as_deref(),
            collapse: settings.collapse,
            out_ext,
        },
    );

    let _ = tx.send(Msg::Total(files.len()));
    let started = std::time::Instant::now();

    files.par_iter().zip(outs.par_iter()).for_each(|(src, dst)| {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let result = process_one(src, dst, &settings);
        let _ = tx.send(Msg::Done(FileReport {
            src: src.clone(),
            out: dst.clone(),
            result,
        }));
    });

    let _ = tx.send(Msg::Finished {
        elapsed: started.elapsed(),
    });
}

fn process_one(src: &Path, dst: &Path, s: &Settings) -> Result<Stats, String> {
    let err = |e: &dyn std::fmt::Display| format!("{e}");

    let reader = ImageReader::open(src)
        .map_err(|e| err(&e))?
        .with_guessed_format()
        .map_err(|e| err(&e))?;
    let mut decoder = reader.into_decoder().map_err(|e| err(&e))?;
    let orientation = decoder.orientation().ok();
    let icc = decoder.icc_profile().ok().flatten();
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| err(&e))?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    let in_dims = (img.width(), img.height());

    if let Some((nw, nh)) = target_dims(img.width(), img.height(), s.max_w, s.max_h) {
        let mut resized = DynamicImage::new(nw, nh, img.color());
        let mut resizer = fast_image_resize::Resizer::new();
        resizer
            .resize(
                &img,
                &mut resized,
                &fast_image_resize::ResizeOptions::new().resize_alg(
                    fast_image_resize::ResizeAlg::Convolution(
                        fast_image_resize::FilterType::Lanczos3,
                    ),
                ),
            )
            .map_err(|e| err(&e))?;
        img = resized;
    }

    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| err(&e))?;
    }
    let out_dims = (img.width(), img.height());
    encode(img, dst, s, icc)?;
    Ok(Stats {
        in_dims,
        out_dims,
        in_bytes: fs::metadata(src).map(|m| m.len()).unwrap_or(0),
        out_bytes: fs::metadata(dst).map(|m| m.len()).unwrap_or(0),
    })
}

/// Fit (w, h) inside the optional max box, aspect preserved. None = no resize
/// needed (never upscales).
fn target_dims(w: u32, h: u32, max_w: Option<u32>, max_h: Option<u32>) -> Option<(u32, u32)> {
    let sw = max_w.map(|m| m as f64 / w as f64).unwrap_or(1.0);
    let sh = max_h.map(|m| m as f64 / h as f64).unwrap_or(1.0);
    let s = sw.min(sh);
    if s >= 1.0 {
        return None;
    }
    Some((
        ((w as f64 * s).round() as u32).max(1),
        ((h as f64 * s).round() as u32).max(1),
    ))
}

fn encode(img: DynamicImage, dst: &Path, s: &Settings, icc: Option<Vec<u8>>) -> Result<(), String> {
    let err = |e: &dyn std::fmt::Display| format!("{e}");
    let ext = dst
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "jpg" | "jpeg" => {
            let img = flatten_alpha(img);
            let file = fs::File::create(dst).map_err(|e| err(&e))?;
            let mut enc = JpegEncoder::new_with_quality(BufWriter::new(file), s.jpeg_quality);
            if let Some(icc) = icc {
                let _ = enc.set_icc_profile(icc);
            }
            img.write_with_encoder(enc).map_err(|e| err(&e))
        }
        "png" => {
            let file = fs::File::create(dst).map_err(|e| err(&e))?;
            let mut enc = PngEncoder::new(BufWriter::new(file));
            if let Some(icc) = icc {
                let _ = enc.set_icc_profile(icc);
            }
            img.write_with_encoder(enc).map_err(|e| err(&e))
        }
        "webp" => {
            let img = match img {
                DynamicImage::ImageRgb8(_) | DynamicImage::ImageRgba8(_) => img,
                other => DynamicImage::ImageRgba8(other.to_rgba8()),
            };
            let enc = webp::Encoder::from_image(&img).map_err(|e| err(&e))?;
            let mem = enc.encode(s.webp_quality as f32);
            fs::write(dst, &*mem).map_err(|e| err(&e))
        }
        _ => img.save(dst).map_err(|e| err(&e)),
    }
}

/// JPEG can't hold alpha — composite onto white.
fn flatten_alpha(img: DynamicImage) -> DynamicImage {
    if !img.color().has_alpha() {
        return img;
    }
    let rgba = img.to_rgba8();
    let mut rgb = image::RgbImage::new(rgba.width(), rgba.height());
    for (src, dst) in rgba.pixels().zip(rgb.pixels_mut()) {
        let a = src[3] as u32;
        for c in 0..3 {
            dst[c] = ((src[c] as u32 * a + 255 * (255 - a)) / 255) as u8;
        }
    }
    DynamicImage::ImageRgb8(rgb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn end_to_end() {
        let root = std::env::temp_dir().join(format!("rir_test_{}", std::process::id()));
        let src = root.join("in");
        let dst = root.join("out");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(src.join("sub")).unwrap();

        // big jpg (should shrink), small png (should NOT upscale), nested rgba png (alpha->jpg)
        DynamicImage::new_rgb8(4000, 2000).save(src.join("big.jpg")).unwrap();
        DynamicImage::new_rgb8(100, 50).save(src.join("small.png")).unwrap();
        DynamicImage::new_rgba8(2500, 2500).save(src.join("sub/nested.png")).unwrap();

        let settings = Settings {
            src: src.clone(),
            dst: dst.clone(),
            recursive: true,
            collapse: true,
            rename_word: Some("sail".into()),
            max_w: Some(1920),
            max_h: None,
            format: OutFormat::Jpeg,
            jpeg_quality: 85,
            webp_quality: 85,
        };
        let (tx, rx) = channel();
        run(settings, tx, Arc::new(AtomicBool::new(false)));

        let msgs: Vec<_> = rx.iter().collect();
        let errs: Vec<_> = msgs.iter().filter_map(|m| match m {
            Msg::Done(FileReport { src, result: Err(e), .. }) => {
                Some(format!("{}: {e}", src.display()))
            }
            _ => None,
        }).collect();
        assert!(errs.is_empty(), "failures: {errs:?}");
        // stats carried through: big.jpg shrank in dimensions
        let shrunk = msgs.iter().any(|m| matches!(m,
            Msg::Done(FileReport { result: Ok(st), .. })
                if st.in_dims == (4000, 2000) && st.out_dims == (1920, 960) && st.out_bytes > 0
        ));
        assert!(shrunk, "expected big.jpg stats 4000x2000 -> 1920x960");

        // sorted order: big.jpg, small.png, sub/nested.png
        let i1 = image::open(dst.join("sail_001.jpg")).unwrap();
        assert_eq!((i1.width(), i1.height()), (1920, 960), "downscale to max_w");
        let i2 = image::open(dst.join("sail_002.jpg")).unwrap();
        assert_eq!((i2.width(), i2.height()), (100, 50), "never upscale");
        let i3 = image::open(dst.join("sail_003.jpg")).unwrap();
        assert_eq!((i3.width(), i3.height()), (1920, 1920), "alpha png converted + resized");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn target_dims_fit_and_never_upscale() {
        assert_eq!(target_dims(4000, 2000, Some(1920), None), Some((1920, 960)));
        assert_eq!(target_dims(100, 50, Some(1920), None), None);
        assert_eq!(target_dims(1920, 1080, Some(1920), Some(1080)), None);
        assert_eq!(target_dims(4000, 4000, Some(1920), Some(1080)), Some((1080, 1080)));
        assert_eq!(target_dims(2000, 1000, None, None), None);
        // extreme aspect: height must clamp to 1, never 0
        assert_eq!(target_dims(10000, 2, Some(100), None), Some((100, 1)));
    }

    #[test]
    fn flatten_alpha_composites_onto_white() {
        let mut rgba = image::RgbaImage::new(3, 1);
        rgba.put_pixel(0, 0, image::Rgba([255, 0, 0, 255])); // opaque red
        rgba.put_pixel(1, 0, image::Rgba([255, 0, 0, 0])); // fully transparent
        rgba.put_pixel(2, 0, image::Rgba([0, 0, 0, 128])); // half black
        let rgb = flatten_alpha(DynamicImage::ImageRgba8(rgba)).to_rgb8();
        assert_eq!(rgb.get_pixel(0, 0).0, [255, 0, 0]);
        assert_eq!(rgb.get_pixel(1, 0).0, [255, 255, 255]);
        assert_eq!(rgb.get_pixel(2, 0).0, [127, 127, 127]);
    }

    #[test]
    fn unicode_filenames_roundtrip_on_disk() {
        let root = std::env::temp_dir().join(format!("rir_uni_{}", std::process::id()));
        let src = root.join("in");
        let dst = root.join("out");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&src).unwrap();
        DynamicImage::new_rgb8(64, 64).save(src.join("påté 日本 photo.jpg")).unwrap();

        let settings = Settings {
            src: src.clone(),
            dst: dst.clone(),
            recursive: false,
            collapse: true,
            rename_word: None,
            max_w: None,
            max_h: None,
            format: OutFormat::Keep,
            jpeg_quality: 85,
            webp_quality: 85,
        };
        let (tx, _rx) = channel();
        run(settings, tx, Arc::new(AtomicBool::new(false)));

        assert!(dst.join("påté 日本 photo.jpg").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_respects_recursive_flag_and_extensions() {
        let root = std::env::temp_dir().join(format!("rir_scan_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("a.jpg"), b"x").unwrap();
        fs::write(root.join("notes.txt"), b"x").unwrap();
        fs::write(root.join("sub/b.PNG"), b"x").unwrap();

        assert_eq!(scan(&root, false).len(), 1, "non-recursive: top level only");
        let all = scan(&root, true);
        assert_eq!(all.len(), 2, "recursive finds nested, skips .txt");
        // sorted: a.jpg before sub/b.PNG
        assert!(all[0].ends_with("a.jpg"));

        let _ = fs::remove_dir_all(&root);
    }
}
