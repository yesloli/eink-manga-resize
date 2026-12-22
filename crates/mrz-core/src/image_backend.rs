//! Image resize / encode backend (node 7), native-only since v2.2.
//!
//! The external `ffmpeg` backend was removed (2026-12-22): the built-in
//! encoder now matches Pillow fidelity/size and is faster, so every image is
//! processed in-process without spawning external tools.
//!
//! Pipeline: decode via the `image` crate, rotate (before resize), Lanczos3
//! resize via `fast_image_resize` (SIMD), then PNG (lossless) / WEBP (lossy
//! q=92) / JPEG (`jpeg-encoder`, baseline 4:2:0, libjpeg-style Average chroma
//! subsampling, standard IJG quality tables = `PILLOW_QUALITY`).
//!
//! Native JPEG quality uses the same numbers as Pillow (`PILLOW_QUALITY`):
//! `jpeg-encoder` emits standard IJG quantization tables and 4:2:0 chroma, so
//! every tier matches Pillow q on real illustrations (~within noise of size
//! and PSNR/SSIM); `NATIVE_JPEG_QUALITY` is kept as an alias for callers/tests.
//! - WEBP encoder is pure-Rust image-webp lossy (no libwebp C dependency);
//!   sizes differ from libwebp (~1.8x on noise) but remain valid WebP.
//! - GIF/BMP sources follow Pillow's fallback branch: native output is JPEG.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use image::codecs::png::{
    CompressionType as PngCompression, FilterType as PngFilterType, PngEncoder,
};
use image::imageops::FilterType as ResizeFilter;
use image::{DynamicImage, ExtendedColorType, ImageEncoder, ImageReader, RgbaImage};
use jpeg_encoder::{
    ChromaSubsamplingMethod, ColorType as JpegColorType, Encoder as JpegEncoder, SamplingFactor,
};

use crate::comic::Options;
use crate::image_probe::image_format_file;

/// Python `resize_core.PILLOW_QUALITY`: Options.quality (ffmpeg -q:v 1..8) -> Pillow JPEG quality.
pub const PILLOW_QUALITY: [u8; 8] = [96, 92, 88, 84, 80, 75, 70, 65];
/// JPEG encoder quality for the native backend: identical to Pillow's table.
///
/// `jpeg-encoder` uses the standard IJG quantization tables and 4:2:0 chroma
/// subsampling with libjpeg-style Average downsampling, so q92 matches Pillow
/// q92 on real illustrations (tune refs: PSNR 43.24 / SSIM 0.99130, sizes
/// within ~3% of Pillow's optimize+progressive output; see
/// `mrz-quality-compare` 2026-12-22 v2.2 run).
pub const NATIVE_JPEG_QUALITY: [u8; 8] = PILLOW_QUALITY;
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
        // `jpeg-encoder`: baseline, 4:2:0 with Average chroma (libjpeg h2v2),
        // standard IJG quality tables. Encoding straight from RGBA avoids an
        // extra RGB copy; the encoder ignores alpha (same as Pillow's RGB path).
        let mut encoder = JpegEncoder::new(&mut buf, quality.clamp(1, 100));
        encoder.set_sampling_factor(SamplingFactor::F_2_2);
        encoder.set_chroma_subsampling_method(ChromaSubsamplingMethod::Average);
        match img.as_rgba8() {
            Some(rgba) => encoder
                .encode(rgba.as_raw(), tw as u16, th as u16, JpegColorType::Rgba)
                .map_err(|e| encode_error(dst, e))?,
            None => {
                let rgb = img.to_rgb8();
                encoder
                    .encode(rgb.as_raw(), tw as u16, th as u16, JpegColorType::Rgb)
                    .map_err(|e| encode_error(dst, e))?;
            }
        }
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

/// Native image processing entry point: detect format from the source bytes,
/// map `Options.quality` (1..8) to the Pillow-matching JPEG table, then
/// decode -> rotate -> resize -> encode. Since v2.2 there is no external
/// ffmpeg backend: all images are handled by the built-in encoder.
pub fn resize_image(
    src: &Path,
    dst: &Path,
    tw: u32,
    th: u32,
    opts: &Options,
    rot: u8,
) -> Result<(), ImageError> {
    let detected = image_format_file(src);
    let fmt = if detected.is_empty() {
        "JPEG"
    } else {
        detected
    };
    resize_with_image(
        src,
        dst,
        tw,
        th,
        fmt,
        native_jpeg_quality(i64::from(opts.quality)),
        rot,
    )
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
        assert_eq!(NATIVE_JPEG_QUALITY, PILLOW_QUALITY);
        assert_eq!(NATIVE_JPEG_QUALITY, [96, 92, 88, 84, 80, 75, 70, 65]);
        assert_eq!(native_jpeg_quality(1), 96);
        assert_eq!(native_jpeg_quality(2), 92);
        assert_eq!(native_jpeg_quality(8), 65);
        assert_eq!(native_jpeg_quality(0), 96);
        assert_eq!(native_jpeg_quality(9), 65);
        // strictly decreasing as quality tier gets lower
        for i in 1..NATIVE_JPEG_QUALITY.len() {
            assert!(NATIVE_JPEG_QUALITY[i] < NATIVE_JPEG_QUALITY[i - 1]);
        }
    }
}
