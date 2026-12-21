//! Image resize / encode backend (node 7), mirroring `MangaResize/resize_core.py`.
//!
//! Two backends, same dispatch as Python `resize_image`:
//! 1. external `ffmpeg` (`resize_with_ffmpeg`): exact same arguments as Python
//!    (`transpose=1/2`, `scale=tw:th:flags=<filter>`, codec options for
//!    PNG/WEBP/GIF/JPEG), so for the same ffmpeg build the output bytes match.
//! 2. native fallback (`resize_with_image`, mirrors `resize_with_pillow`):
//!    decode via the `image` crate, rotate (before resize), Lanczos3 resize,
//!    then PNG (lossless) / WEBP (lossy q=92) / JPEG (`pillow_quality`).
//!
//! `quality` semantics follow Python `Options.quality` (ffmpeg `-q:v` 1..8);
//! the native JPEG path maps it through `PILLOW_QUALITY`.
//!
//! Native JPEG quality uses a recalibrated table (`NATIVE_JPEG_QUALITY`) rather
//! than raw Pillow quality numbers: the `image` crate encoder (baseline 4:2:2)
//! differs from Pillow's (optimize + progressive + 4:2:0). The table is tuned
//! on real light-novel/manga illustrations so each tier matches both the Pillow
//! file size (±4%) and fidelity (PSNR within ~1 dB) at the same nominal tier
//! (2026-12-22 re-calibration; previous noise-only table gave ~0.6x size and
//! ~6 dB lower fidelity on real color illustrations).
//! - WEBP encoder is pure-Rust image-webp lossy (no libwebp C dependency);
//!   sizes differ from libwebp (~1.8x on noise) but remain valid WebP.
//! - GIF/BMP sources follow Pillow's fallback branch: native output is JPEG
//!   (ffmpeg path keeps GIF/whatever `fmt` was passed).

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{
    CompressionType as PngCompression, FilterType as PngFilterType, PngEncoder,
};
use image::imageops::FilterType as ResizeFilter;
use image::{DynamicImage, ExtendedColorType, ImageEncoder, ImageReader, RgbaImage};

use crate::comic::Options;
use crate::image_probe::image_format_file;

/// Python `resize_core.PILLOW_QUALITY`: Options.quality (ffmpeg -q:v 1..8) -> Pillow JPEG quality.
pub const PILLOW_QUALITY: [u8; 8] = [96, 92, 88, 84, 80, 75, 70, 65];
/// Recalibrated JPEG encoder quality for the native `image` backend.
///
/// The `image` crate encoder (baseline 4:2:2, no optimize/progressive) differs
/// from Pillow (optimize + progressive + 4:2:0). These values were measured on
/// 8 real illustration crops (1066–1440 × 985–1920) so that each tier matches
/// Pillow's file size and fidelity at the same nominal tier; see
/// `mrz-quality-compare/tune/tune_eval.py` (2026-12-22).
///   tier  Pillow q   Rust q   mean size ratio   mean dPSNR
///   1     96         94       1.035             +0.57 dB
///   2     92         88       1.030             -0.07 dB
///   3     88         82       0.993             -0.45 dB
///   4     84         78       1.033             -0.26 dB
///   5     80         70       0.993             -0.73 dB
///   6     75         64       1.013             -0.71 dB
///   7     70         55       0.988             -1.01 dB
///   8     65         50       1.023             -0.78 dB
pub const NATIVE_JPEG_QUALITY: [u8; 8] = [94, 88, 82, 78, 70, 64, 55, 50];
/// Fixed WebP quality used by both Python backends (libwebp / Pillow quality=92).
pub const WEBP_QUALITY: u8 = 92;

/// Python `resize_core.pillow_quality`: clamp to 1..8 then look up.
pub fn pillow_quality(q: i64) -> u8 {
    PILLOW_QUALITY[q.clamp(1, 8) as usize - 1]
}

/// Rust native-backend JPEG quality for an `Options.quality` tier (1..8).
pub fn native_jpeg_quality(q: i64) -> u8 {
    NATIVE_JPEG_QUALITY[q.clamp(1, 8) as usize - 1]
}

/// Which backend actually produced the output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendUsed {
    Ffmpeg,
    Native,
}

/// Readable errors; never panics on bad input.
#[derive(Debug)]
pub enum ImageError {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    Decode {
        path: PathBuf,
        source: image::ImageError,
    },
    Encode {
        path: PathBuf,
        message: String,
    },
    Ffmpeg {
        message: String,
    },
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "文件读写失败（{}）：{source}", path.display()),
            Self::Decode { path, source } => {
                write!(f, "图片解码失败（{}）：{source}", path.display())
            }
            Self::Encode { path, message } => {
                write!(f, "图片编码失败（{}）：{message}", path.display())
            }
            Self::Ffmpeg { message } => write!(f, "ffmpeg 处理失败：{message}"),
        }
    }
}

impl std::error::Error for ImageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Decode { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// Decode an image file (first frame for animated formats).
pub fn decode_image(src: &Path) -> Result<DynamicImage, ImageError> {
    let reader = ImageReader::open(src)
        .map_err(|e| ImageError::Io {
            path: src.to_path_buf(),
            source: e,
        })?
        .with_guessed_format()
        .map_err(|e| ImageError::Io {
            path: src.to_path_buf(),
            source: e,
        })?;
    reader.decode().map_err(|e| ImageError::Decode {
        path: src.to_path_buf(),
        source: e,
    })
}

/// Rotation convention (before resize), mirroring Pillow:
/// `rot == 1` -> 90° clockwise (PIL ROTATE_270); `rot == 2` -> 90° counter-clockwise (ROTATE_90);
/// any other value leaves the image unrotated (Python `if/elif`).
pub fn apply_rotation(img: DynamicImage, rot: u8) -> DynamicImage {
    match rot {
        1 => img.rotate90(),
        2 => img.rotate270(),
        _ => img,
    }
}

/// Rotation followed by Lanczos3 resize; exposed for tests and later nodes.
///
/// Uses `fast_image_resize` SIMD convolution (Lanczos3), falling back to the
/// `image` crate resize if the fast path cannot run. Pixel values may differ by
/// tiny rounding from `image::imageops::resize` (both Lanczos3), but target
/// dimensions and all downstream structure/text logic are unchanged.
pub fn rotate_and_resize(img: &DynamicImage, tw: u32, th: u32, rot: u8) -> DynamicImage {
    let rotated = apply_rotation(img.clone(), rot);
    let rgba = rotated.to_rgba8();
    if let Some(resized) = resize_rgba_fast(&rgba, tw, th) {
        return DynamicImage::ImageRgba8(resized);
    }
    let resized: RgbaImage = image::imageops::resize(&rgba, tw, th, ResizeFilter::Lanczos3);
    DynamicImage::ImageRgba8(resized)
}

/// SIMD-accelerated Lanczos3 RGBA resize via `fast_image_resize`.
fn resize_rgba_fast(rgba: &RgbaImage, tw: u32, th: u32) -> Option<RgbaImage> {
    let (sw, sh) = (rgba.width(), rgba.height());
    let src = fast_image_resize::images::ImageRef::new(
        sw,
        sh,
        rgba.as_raw().as_slice(),
        fast_image_resize::PixelType::U8x4,
    )
    .ok()?;
    let mut dst = fast_image_resize::images::Image::new(tw, th, fast_image_resize::PixelType::U8x4);
    let opts = fast_image_resize::ResizeOptions::new().resize_alg(
        fast_image_resize::ResizeAlg::Convolution(fast_image_resize::FilterType::Lanczos3),
    );
    let mut resizer = fast_image_resize::Resizer::new();
    resizer.resize(&src, &mut dst, &opts).ok()?;
    RgbaImage::from_raw(tw, th, dst.into_vec())
}

fn encode_error(dst: &Path, message: impl ToString) -> ImageError {
    ImageError::Encode {
        path: dst.to_path_buf(),
        message: message.to_string(),
    }
}

fn encode_to_file(
    img: &DynamicImage,
    tw: u32,
    th: u32,
    dst: &Path,
    fmt: &str,
    quality: u8,
    has_alpha: bool,
) -> Result<(), ImageError> {
    let mut buf: Vec<u8> = Vec::new();
    if fmt == "PNG" {
        let encoder =
            PngEncoder::new_with_quality(&mut buf, PngCompression::Best, PngFilterType::Adaptive);
        if has_alpha {
            let raw = img
                .as_rgba8()
                .ok_or_else(|| encode_error(dst, "内部图像不是 RGBA"))?;
            encoder
                .write_image(raw.as_raw(), tw, th, ExtendedColorType::Rgba8)
                .map_err(|e| encode_error(dst, e))?;
        } else {
            let rgb = img.to_rgb8();
            encoder
                .write_image(rgb.as_raw(), tw, th, ExtendedColorType::Rgb8)
                .map_err(|e| encode_error(dst, e))?;
        }
    } else if fmt == "WEBP" {
        let mut params = image_webp::EncoderParams::default();
        params.use_lossy = true;
        params.lossy_quality = WEBP_QUALITY;
        let mut encoder = image_webp::WebPEncoder::new(&mut buf);
        encoder.set_params(params);
        if has_alpha {
            let raw = img
                .as_rgba8()
                .ok_or_else(|| encode_error(dst, "内部图像不是 RGBA"))?;
            encoder
                .encode(raw.as_raw(), tw, th, image_webp::ColorType::Rgba8)
                .map_err(|e| encode_error(dst, e))?;
        } else {
            let rgb = img.to_rgb8();
            encoder
                .encode(rgb.as_raw(), tw, th, image_webp::ColorType::Rgb8)
                .map_err(|e| encode_error(dst, e))?;
        }
    } else {
        // JPEG (also the Pillow fallback branch for GIF/BMP sources).
        let rgb = img.to_rgb8();
        let mut encoder = JpegEncoder::new_with_quality(&mut buf, quality.clamp(1, 100));
        encoder
            .encode(rgb.as_raw(), tw, th, ExtendedColorType::Rgb8)
            .map_err(|e| encode_error(dst, e))?;
    }
    fs::write(dst, &buf).map_err(|e| ImageError::Io {
        path: dst.to_path_buf(),
        source: e,
    })
}

/// Mirror of Pillow path (`resize_with_pillow`):
/// decode -> rotate -> Lanczos resize -> encode (PNG lossless / WEBP q92 / JPEG <quality>).
/// `quality` is the actual JPEG encoder quality; callers mirroring Options tiers
/// should pass `native_jpeg_quality(tier)` (see `resize_image`).
pub fn resize_with_image(
    src: &Path,
    dst: &Path,
    tw: u32,
    th: u32,
    fmt: &str,
    quality: u8,
    rot: u8,
) -> Result<(), ImageError> {
    let decoded = decode_image(src)?;
    let has_alpha = decoded.color().has_alpha();
    let resized = rotate_and_resize(&decoded, tw, th, rot);
    encode_to_file(&resized, tw, th, dst, fmt, quality, has_alpha)
}

/// Mirror of `resize_with_ffmpeg` with identical argument order and codec options.
#[allow(clippy::too_many_arguments)]
pub fn resize_with_ffmpeg(
    ffmpeg: &str,
    src: &Path,
    dst: &Path,
    tw: u32,
    th: u32,
    opts: &Options,
    fmt: &str,
    rot: u8,
) -> Result<(), ImageError> {
    let mut filters: Vec<String> = Vec::new();
    if rot == 1 {
        filters.push("transpose=1".to_owned()); // 顺时针 90°
    } else if rot == 2 {
        filters.push("transpose=2".to_owned()); // 逆时针 90°
    }
    filters.push(format!("scale={}:{}:flags={}", tw, th, opts.filter));
    let vf = filters.join(",");

    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-y", "-loglevel", "error", "-i"])
        .arg(src)
        .arg("-vf")
        .arg(&vf)
        .args(["-frames:v", "1", "-map_metadata", "-1"]);
    // In-place EPUB jobs write to a sibling `<name>.mrz_tmp`; ffmpeg cannot infer
    // the container from that suffix, so an explicit muxer (`-f`) is required or
    // ffmpeg fails with "Unable to choose an output format" and the caller falls
    // back to the native encoder. Byte-identical to extension-based output.
    match fmt {
        "PNG" => {
            cmd.args([
                "-c:v",
                "png",
                "-compression_level",
                "6",
                "-f",
                "image2",
                "-update",
                "1",
            ]);
        }
        "WEBP" => {
            cmd.args(["-c:v", "libwebp", "-quality", "92", "-f", "webp"]);
        }
        "GIF" => {
            cmd.args(["-c:v", "gif", "-f", "gif"]);
        }
        _ => {
            // ffmpeg mjpeg defaults to qmin=2 which clamps `-q:v 1` back to qscale 2.
            // For the default tier (quality=2) target fidelity >= Pillow q92: map the
            // top two tiers to q:v 1 with `-qmin 1` (measured PSNR/SSIM above Pillow
            // q92, size ~1.27x); tiers >= 3 are unaffected by `-qmin 1`.
            let q = opts.quality.clamp(1, 8);
            let av_q = if q <= 2 { 1 } else { q };
            cmd.args([
                "-c:v",
                "mjpeg",
                "-q:v",
                &av_q.to_string(),
                "-qmin",
                "1",
                "-pix_fmt",
                "yuvj420p",
                "-huffman",
                "optimal",
                "-f",
                "image2",
                "-update",
                "1",
            ]);
        }
    }
    cmd.arg(dst);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console flash when launched from a GUI app.
        cmd.creation_flags(0x0800_0000);
    }

    let output = cmd.output().map_err(|e| ImageError::Ffmpeg {
        message: format!("无法启动 ffmpeg（{ffmpeg}）：{e}"),
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let trimmed = stderr.trim();
        let message: String = if trimmed.is_empty() {
            format!("ffmpeg 退出码 {:?}", output.status.code())
        } else {
            trimmed.chars().take(300).collect()
        };
        return Err(ImageError::Ffmpeg { message });
    }
    Ok(())
}

/// Python `resize_image`: try ffmpeg when configured; on failure remove partial
/// output and fall back to the native backend. `fmt` is the source image format
/// (`image_format_file`) or `"JPEG"` when unknown.
pub fn resize_image(
    ffmpeg: Option<&str>,
    src: &Path,
    dst: &Path,
    tw: u32,
    th: u32,
    opts: &Options,
    rot: u8,
) -> Result<BackendUsed, ImageError> {
    let detected = image_format_file(src);
    let fmt = if detected.is_empty() {
        "JPEG"
    } else {
        detected
    };
    if let Some(ffmpeg) = ffmpeg {
        if !ffmpeg.is_empty() {
            match resize_with_ffmpeg(ffmpeg, src, dst, tw, th, opts, fmt, rot) {
                Ok(()) => return Ok(BackendUsed::Ffmpeg),
                Err(_) => {
                    let _ = fs::remove_file(dst);
                }
            }
        }
    }
    resize_with_image(
        src,
        dst,
        tw,
        th,
        fmt,
        native_jpeg_quality(i64::from(opts.quality)),
        rot,
    )?;
    Ok(BackendUsed::Native)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn labelled() -> RgbImage {
        // 3x2:  A B C
        //       D E F
        RgbImage::from_fn(3, 2, |x, y| Rgb([(y * 3 + x) as u8, 0, 0]))
    }

    fn values(img: &DynamicImage) -> Vec<(u8, u8, u8)> {
        img.to_rgb8().pixels().map(|p| (p[0], p[1], p[2])).collect()
    }

    #[test]
    fn rotation_matches_pillow_clockwise_counterclockwise() {
        let base = DynamicImage::ImageRgb8(labelled());
        // no rotation / unknown rotation
        assert_eq!(
            values(&apply_rotation(base.clone(), 0)),
            vec![
                (0, 0, 0),
                (1, 0, 0),
                (2, 0, 0),
                (3, 0, 0),
                (4, 0, 0),
                (5, 0, 0)
            ]
        );
        assert_eq!(values(&apply_rotation(base.clone(), 9)), values(&base));
        // rot=1 -> 90° clockwise:  D A / E B / F C
        let cw = apply_rotation(base.clone(), 1);
        assert_eq!(cw.width(), 2);
        assert_eq!(cw.height(), 3);
        assert_eq!(
            values(&cw),
            vec![
                (3, 0, 0),
                (0, 0, 0),
                (4, 0, 0),
                (1, 0, 0),
                (5, 0, 0),
                (2, 0, 0)
            ]
        );
        // rot=2 -> 90° counter-clockwise:  C F / B E / A D
        let ccw = apply_rotation(base, 2);
        assert_eq!(ccw.width(), 2);
        assert_eq!(ccw.height(), 3);
        assert_eq!(
            values(&ccw),
            vec![
                (2, 0, 0),
                (5, 0, 0),
                (1, 0, 0),
                (4, 0, 0),
                (0, 0, 0),
                (3, 0, 0)
            ]
        );
    }

    #[test]
    fn pillow_quality_values_and_clamping() {
        assert_eq!(PILLOW_QUALITY, [96, 92, 88, 84, 80, 75, 70, 65]);
        assert_eq!(pillow_quality(1), 96);
        assert_eq!(pillow_quality(2), 92);
        assert_eq!(pillow_quality(8), 65);
        assert_eq!(pillow_quality(0), 96);
        assert_eq!(pillow_quality(-5), 96);
        assert_eq!(pillow_quality(9), 65);
        assert_eq!(pillow_quality(100), 65);
    }

    #[test]
    fn native_jpeg_quality_tiers_and_clamping() {
        assert_eq!(NATIVE_JPEG_QUALITY, [94, 88, 82, 78, 70, 64, 55, 50]);
        assert_eq!(native_jpeg_quality(1), 94);
        assert_eq!(native_jpeg_quality(2), 88);
        assert_eq!(native_jpeg_quality(8), 50);
        assert_eq!(native_jpeg_quality(0), 94);
        assert_eq!(native_jpeg_quality(9), 50);
        // strictly decreasing as quality tier gets lower
        for i in 1..NATIVE_JPEG_QUALITY.len() {
            assert!(NATIVE_JPEG_QUALITY[i] < NATIVE_JPEG_QUALITY[i - 1]);
        }
    }
}
