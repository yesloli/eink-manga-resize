//! Node 7: image backend parity with Python baselines.
//!
//! Baseline: `tools/oracle/baselines/image_backend.json` from
//! `tools/oracle/export_image_backend.py` (quality table, Pillow sizes on a
//! deterministic noise image, exact ffmpeg output hashes on fixture inputs).

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageReader, Rgb, RgbImage};
use mrz_core::comic::Options;
use mrz_core::image_backend::{
    native_jpeg_quality, pillow_quality, resize_image, resize_with_ffmpeg, resize_with_image,
    rotate_and_resize, BackendUsed, PILLOW_QUALITY,
};
use sha2::{Digest, Sha256};

const BASELINE: &str = include_str!("../../../tools/oracle/baselines/image_backend.json");

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("mrz_node7_{}_{}_{}", std::process::id(), tag, n));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn baseline() -> serde_json::Value {
    serde_json::from_str(BASELINE).expect("image backend baseline JSON")
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut s = String::with_capacity(digest.len() * 2);
    for b in digest.iter() {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn noise_image() -> RgbImage {
    RgbImage::from_fn(320, 240, |x, y| {
        Rgb([
            ((x * 37 + y * 73 + x * y * 17) % 256) as u8,
            ((x * 11 + y * 97 + x * y * 29) % 256) as u8,
            ((x * 53 + y * 7 + x * y * 41) % 256) as u8,
        ])
    })
}

fn decode(path: &Path) -> DynamicImage {
    ImageReader::open(path)
        .expect("open image")
        .with_guessed_format()
        .expect("guess format")
        .decode()
        .expect("decode image")
}

#[test]
fn pillow_quality_matches_python_baseline() {
    let doc = baseline();
    assert_eq!(
        PILLOW_QUALITY.iter().map(|q| *q as u64).collect::<Vec<_>>(),
        (1..=8)
            .map(|q| doc["pillow_quality"][q.to_string()].as_u64().unwrap())
            .collect::<Vec<_>>()
    );
    for q in 1..=8i64 {
        assert_eq!(
            pillow_quality(q) as u64,
            doc["pillow_quality"][q.to_string()].as_u64().unwrap(),
            "q={q}"
        );
    }
    for (k, v) in doc["pillow_quality_clamped"].as_object().unwrap() {
        let q: i64 = k.parse().expect("clamped key is int");
        assert_eq!(
            pillow_quality(q) as u64,
            v.as_u64().unwrap(),
            "clamped q={q}"
        );
    }
}

#[test]
fn native_jpeg_quality_tiers_monotonic_and_noise_ratio_sanity() {
    let doc = baseline();
    let td = TempDir::new("jpeg");
    let src = td.path().join("noise.png");
    DynamicImage::ImageRgb8(noise_image())
        .save(&src)
        .expect("save noise png");
    let rw = doc["resize_to"]["w"].as_u64().unwrap() as u32;
    let rh = doc["resize_to"]["h"].as_u64().unwrap() as u32;
    let py = doc["pillow_sizes"]["jpeg_by_quality"].as_object().unwrap();

    let mut rust_sizes = Vec::new();
    let mut table = String::new();
    let mut ratios = Vec::new();
    for q in 1..=8i64 {
        let dst = td.path().join(format!("out_q{q}.jpg"));
        resize_with_image(&src, &dst, rw, rh, "JPEG", native_jpeg_quality(q), 0)
            .unwrap_or_else(|e| panic!("q{q}: {e}"));
        let bytes = fs::read(&dst).unwrap();
        let img = decode(&dst);
        assert_eq!((img.width(), img.height()), (rw, rh), "q{q} dimensions");
        let py_sz = py[&q.to_string()].as_u64().unwrap();
        let ratio = bytes.len() as f64 / py_sz as f64;
        let _ = writeln!(
            table,
            "q{q}: rust={} python={py_sz} ratio={ratio:.3}",
            bytes.len()
        );
        ratios.push(ratio);
        rust_sizes.push(bytes.len() as u64);
    }
    for i in 1..rust_sizes.len() {
        assert!(
            rust_sizes[i] <= rust_sizes[i - 1],
            "JPEG size must not grow when quality tier gets lower:\n{table}"
        );
    }
    // The native JPEG table is calibrated on real illustrations (size ~1.03x,
    // PSNR within ~1 dB of Pillow, see image_backend.rs). Pure random noise is
    // the encoder's worst case for the baseline 4:2:2/no-optimize Rust encoder,
    // so its size ratio is expected around 1.5–1.85x; the band still catches
    // regressions to the old noise-calibrated low-quality table (~0.9–1.0x).
    for (idx, ratio) in ratios.iter().enumerate() {
        assert!(
            *ratio > 1.30 && *ratio < 2.10,
            "q{} noise size ratio {ratio:.3} out of sanity range [1.30, 2.10]\n{table}",
            idx + 1
        );
    }
    // make the measured table visible with `--nocapture`
    eprintln!("native JPEG sizes (480x360 noise, quality tier -> re-calibrated q):\n{table}");
}

#[test]
fn png_output_is_lossless_and_rotation_is_applied_before_resize() {
    let td = TempDir::new("png");
    let src = td.path().join("src.png");
    let img = RgbImage::from_fn(60, 40, |x, y| {
        Rgb([
            ((x * 4) % 256) as u8,
            ((y * 6) % 256) as u8,
            ((x * 3 + y * 5) % 256) as u8,
        ])
    });
    let dyn_src = DynamicImage::ImageRgb8(img);
    dyn_src.save(&src).expect("save source png");

    // rot 0 -> resize 120x80; PNG decode must equal the resized RGBA pixels exactly
    let expected = rotate_and_resize(&dyn_src, 120, 80, 0);
    let dst = td.path().join("out_r0.png");
    resize_with_image(&src, &dst, 120, 80, "PNG", 95, 0).unwrap();
    let got = decode(&dst);
    assert_eq!((got.width(), got.height()), (120, 80));
    assert_eq!(
        got.to_rgba8().as_raw(),
        expected.to_rgba8().as_raw(),
        "PNG encode must be lossless"
    );

    // rot 1 (clockwise) on 60x40 -> 40x60 then resize to 80x120 portrait
    let expected_rot = rotate_and_resize(&dyn_src, 80, 120, 1);
    let dst_rot = td.path().join("out_r1.png");
    resize_with_image(&src, &dst_rot, 80, 120, "PNG", 95, 1).unwrap();
    let got_rot = decode(&dst_rot);
    assert_eq!((got_rot.width(), got_rot.height()), (80, 120));
    assert_eq!(
        got_rot.to_rgba8().as_raw(),
        expected_rot.to_rgba8().as_raw(),
        "rotation must happen before resize"
    );
}

#[test]
fn webp_output_is_valid_and_size_reasonable() {
    let doc = baseline();
    let td = TempDir::new("webp");
    let src = td.path().join("noise.png");
    DynamicImage::ImageRgb8(noise_image())
        .save(&src)
        .expect("save noise png");
    let dst = td.path().join("out.webp");
    resize_with_image(&src, &dst, 480, 360, "WEBP", 95, 0).unwrap();
    let bytes = fs::read(&dst).unwrap();
    assert!(bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP");
    let img = decode(&dst);
    assert_eq!((img.width(), img.height()), (480, 360));
    let py = doc["pillow_sizes"]["webp_q92"].as_u64().unwrap();
    let ratio = bytes.len() as f64 / py as f64;
    eprintln!(
        "webp q92: rust={} python={} ratio={ratio:.3}",
        bytes.len(),
        py
    );
    assert!(
        ratio > 0.2 && ratio < 3.0,
        "webp size {} vs pillow {} ratio {ratio:.3}",
        bytes.len(),
        py
    );
}

/// `ffmpeg` on PATH is an optional external tool (README: 没有 ffmpeg 时自动使用
/// 内置缩放). Tests that need real ffmpeg byte-parity skip when it is absent
/// (e.g. a clean CI runner), matching the real-corpus `#[ignore]` convention.
fn ffmpeg_available() -> bool {
    std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[test]
fn ffmpeg_cases_match_python_output_bytes() {
    if !ffmpeg_available() {
        eprintln!(
            "SKIP: ffmpeg not available in PATH; node 7 ffmpeg byte-parity baseline requires it"
        );
        return;
    }
    let doc = baseline();
    let root = repo_root();
    let td = TempDir::new("ffmpeg");
    for case in doc["ffmpeg_cases"].as_array().expect("ffmpeg_cases array") {
        let name = case["name"].as_str().unwrap();
        let input = root.join(case["input"].as_str().unwrap());
        let tw = case["tw"].as_u64().unwrap() as u32;
        let th = case["th"].as_u64().unwrap() as u32;
        let fmt = case["fmt"].as_str().unwrap();
        let filter = case["filter"].as_str().unwrap();
        let quality = case["quality"].as_i64().unwrap();
        let rot = case["rot"].as_u64().unwrap() as u8;
        let opts = Options::new(filter, quality);
        let out = td.path().join(format!("{name}.{}", fmt.to_lowercase()));
        resize_with_ffmpeg("ffmpeg", &input, &out, tw, th, &opts, fmt, rot)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let bytes = fs::read(&out).unwrap();
        assert_eq!(
            bytes.len() as u64,
            case["size_bytes"].as_u64().unwrap(),
            "{name}: size mismatch"
        );
        assert_eq!(
            sha256_hex(&bytes),
            case["output_sha256"].as_str().unwrap(),
            "{name}: output bytes differ from Python ffmpeg baseline"
        );
    }
}

#[test]
fn resize_image_prefers_ffmpeg_and_falls_back_to_native() {
    if !ffmpeg_available() {
        eprintln!("SKIP: ffmpeg not available in PATH; preferring-ffmpeg dispatch requires it");
        return;
    }
    let root = repo_root();
    let src = root.join("fixtures/images/sample_png_640x480.png");
    let opts = Options::new("spline", 2);
    let td = TempDir::new("dispatch");

    let out_ff = td.path().join("ff.png");
    let used = resize_image(Some("ffmpeg"), &src, &out_ff, 320, 240, &opts, 0).unwrap();
    assert_eq!(used, BackendUsed::Ffmpeg);
    let img = decode(&out_ff);
    assert_eq!((img.width(), img.height()), (320, 240));

    // invalid ffmpeg path -> native fallback, PNG source stays PNG
    let out_native = td.path().join("native.png");
    let used = resize_image(
        Some("Z:/definitely/no-such/ffmpeg.exe"),
        &src,
        &out_native,
        320,
        240,
        &opts,
        0,
    )
    .unwrap();
    assert_eq!(used, BackendUsed::Native);
    let img = decode(&out_native);
    assert_eq!((img.width(), img.height()), (320, 240));

    let out_none = td.path().join("none.png");
    assert_eq!(
        resize_image(None, &src, &out_none, 100, 80, &opts, 0).unwrap(),
        BackendUsed::Native
    );
    assert_eq!(decode(&out_none).width(), 100);
}

/// In-place EPUB jobs write to `<orig>.mrz_tmp`: ffmpeg must still succeed
/// through an explicit `-f` muxer instead of failing and falling back.
#[test]
fn ffmpeg_writes_mrz_tmp_destination_for_all_formats() {
    if !ffmpeg_available() {
        eprintln!("SKIP: ffmpeg not available in PATH; mrz_tmp ffmpeg test requires it");
        return;
    }
    let root = repo_root();
    let src = root.join("fixtures/images/sample_png_640x480.png");
    let opts = Options::new("spline", 2);
    let td = TempDir::new("fftmp");
    for (fmt, ext, want) in [
        ("JPEG", "jpg", image::ImageFormat::Jpeg),
        ("PNG", "png", image::ImageFormat::Png),
        ("WEBP", "webp", image::ImageFormat::WebP),
        ("GIF", "gif", image::ImageFormat::Gif),
    ] {
        let dst = td.path().join(format!("out.{ext}.mrz_tmp"));
        resize_with_ffmpeg("ffmpeg", &src, &dst, 320, 240, &opts, fmt, 0)
            .unwrap_or_else(|e| panic!("{fmt} to .mrz_tmp failed: {e}"));
        let bytes = fs::read(&dst).unwrap();
        assert!(bytes.len() > 100, "{fmt} output too small");
        let img = decode(&dst);
        assert_eq!((img.width(), img.height()), (320, 240), "{fmt} dims");
        assert_eq!(image::guess_format(&bytes).ok(), Some(want), "{fmt} format");
    }
}

#[test]
fn native_gif_input_falls_back_to_jpeg_like_pillow() {
    let root = repo_root();
    let src = root.join("fixtures/images/sample_gif_643x483.gif");
    let td = TempDir::new("gif");
    let dst = td.path().join("out.gif"); // name misleading on purpose: content is JPEG
    resize_with_image(&src, &dst, 160, 120, "GIF", 95, 0).unwrap();
    let bytes = fs::read(&dst).unwrap();
    assert_eq!(
        &bytes[..2],
        &[0xFF, 0xD8],
        "Pillow fallback encodes GIF input as JPEG"
    );
    let img = decode(&dst);
    assert_eq!((img.width(), img.height()), (160, 120));
}
