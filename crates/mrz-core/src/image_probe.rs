//! Image header probing (dimensions + format), ported from `resize_core.py` (node 5).
//!
//! Pure byte probes mirror `jpeg_size`, `webp_size`, `img_size_bytes`.
//! `img_size_file` reads the first 64 KiB like Python's `img_size_file`, and if
//! that fails re-probes the whole file (covers JPEG SOF beyond 64 KiB). Python
//! additionally falls back to a full PIL decode; that decode fallback belongs to
//! the image backend in node 7, not this header probe.
//!
//! `image_format_file` returns PIL-style uppercase names (`PNG`, `JPEG`, `GIF`,
//! `WEBP`, `BMP`) for the supported formats, or `""`. It is slightly stricter
//! than a plain magic check so corrupt/truncated files return `""` like PIL on
//! the fixture set (e.g. PNG needs an IHDR chunk; JPEG must expose a SOF marker).

use std::fs::File;
use std::io::Read;
use std::path::Path;

fn be16(d: &[u8], i: usize) -> u32 {
    ((d[i] as u32) << 8) | d[i + 1] as u32
}

fn be32(d: &[u8], i: usize) -> u32 {
    ((d[i] as u32) << 24) | ((d[i + 1] as u32) << 16) | ((d[i + 2] as u32) << 8) | d[i + 3] as u32
}

/// Python `resize_core.jpeg_size`: walk JPEG segments until a SOF marker.
pub fn jpeg_size(d: &[u8]) -> Option<(u32, u32)> {
    let n = d.len();
    let mut i: usize = 2;
    while i + 1 < n {
        if d[i] != 0xFF {
            i += 1;
            continue;
        }
        while i < n && d[i] == 0xFF {
            i += 1;
        }
        if i >= n {
            return None;
        }
        let m = d[i];
        i += 1;
        if m == 0xD8 || m == 0x01 || (0xD0..=0xD7).contains(&m) {
            continue;
        }
        if i + 2 > n {
            return None;
        }
        let seglen = be16(d, i) as usize;
        if seglen < 2 {
            return None;
        }
        if (0xC0..=0xCF).contains(&m) && m != 0xC4 && m != 0xC8 && m != 0xCC {
            if i + 7 > n {
                return None;
            }
            let h = be16(d, i + 3);
            let w = be16(d, i + 5);
            return Some((w, h));
        }
        i += seglen;
    }
    None
}

/// Python `resize_core.webp_size` (VP8X / VP8 / VP8L).
pub fn webp_size(d: &[u8]) -> Option<(u32, u32)> {
    if d.len() < 16 {
        return None;
    }
    if &d[0..4] != b"RIFF" || &d[8..12] != b"WEBP" {
        return None;
    }
    let sub = &d[12..16];
    if sub == b"VP8X" {
        if d.len() < 30 {
            return None;
        }
        let w = (d[24] as u32 | (d[25] as u32) << 8 | (d[26] as u32) << 16) + 1;
        let h = (d[27] as u32 | (d[28] as u32) << 8 | (d[29] as u32) << 16) + 1;
        return Some((w, h));
    }
    if sub == b"VP8 " {
        if d.len() < 27 {
            return None;
        }
        let needle = b"\x9d\x01\x2a";
        let mut found = None;
        for pos in 20..=d.len() - needle.len() {
            if &d[pos..pos + needle.len()] == needle {
                found = Some(pos);
                break;
            }
        }
        let i = found?;
        if i + 7 > d.len() {
            return None;
        }
        let w = ((d[i + 3] as u32) | ((d[i + 4] as u32) << 8)) & 0x3FFF;
        let h = ((d[i + 5] as u32) | ((d[i + 6] as u32) << 8)) & 0x3FFF;
        return Some((w, h));
    }
    if sub == b"VP8L" {
        // Python slices d[21:26] and uses b[0..4]; 25 bytes suffice for the values read.
        if d.len() < 25 {
            return None;
        }
        let bits = d[21] as u32 | (d[22] as u32) << 8 | (d[23] as u32) << 16 | (d[24] as u32) << 24;
        let w = (bits & 0x3FFF) + 1;
        let h = ((bits >> 14) & 0x3FFF) + 1;
        return Some((w, h));
    }
    None
}

/// Python `resize_core.img_size_bytes`.
pub fn img_size_bytes(d: &[u8]) -> Option<(u32, u32)> {
    if d.len() < 26 {
        return None;
    }
    if &d[0..8] == b"\x89PNG\r\n\x1a\n" {
        return Some((be32(d, 16), be32(d, 20)));
    }
    if &d[0..6] == b"GIF87a" || &d[0..6] == b"GIF89a" {
        let w = (d[6] as u32) | ((d[7] as u32) << 8);
        let h = (d[8] as u32) | ((d[9] as u32) << 8);
        return Some((w, h));
    }
    if d[0] == 0xFF && d[1] == 0xD8 {
        return jpeg_size(d);
    }
    if &d[0..4] == b"RIFF" && &d[8..12] == b"WEBP" {
        return webp_size(d);
    }
    if &d[0..2] == b"BM" {
        let w = i32::from_le_bytes([d[18], d[19], d[20], d[21]]);
        let h = i32::from_le_bytes([d[22], d[23], d[24], d[25]]);
        return Some((w.unsigned_abs(), h.unsigned_abs()));
    }
    None
}

/// Python `resize_core.img_size_file` (header-based; no PIL decode fallback here).
pub fn img_size_file(path: &Path) -> Option<(u32, u32)> {
    let mut f = File::open(path).ok()?;
    let mut head = vec![0u8; 65536];
    let n = f.read(&mut head).ok()?;
    if let Some(size) = img_size_bytes(&head[..n]) {
        return Some(size);
    }
    // Rare case: JPEG SOF lies beyond 64 KiB. Re-probe the full file headers.
    let all = std::fs::read(path).ok()?;
    img_size_bytes(&all)
}

/// Format sniffing: PIL-style uppercase name or `""`.
pub fn image_format_bytes(d: &[u8]) -> &'static str {
    if d.len() >= 33 && &d[0..8] == b"\x89PNG\r\n\x1a\n" && &d[12..16] == b"IHDR" {
        return "PNG";
    }
    if d.len() >= 10 && (&d[0..6] == b"GIF87a" || &d[0..6] == b"GIF89a") {
        return "GIF";
    }
    if d.len() >= 2 && d[0] == 0xFF && d[1] == 0xD8 && jpeg_size(d).is_some() {
        return "JPEG";
    }
    if d.len() >= 12 && &d[0..4] == b"RIFF" && &d[8..12] == b"WEBP" && webp_size(d).is_some() {
        return "WEBP";
    }
    if d.len() >= 2 && &d[0..2] == b"BM" {
        return "BMP";
    }
    ""
}

/// Python `resize_core.image_format(path)` counterpart (reads at most 64 KiB).
pub fn image_format_file(path: &Path) -> &'static str {
    let Ok(mut f) = File::open(path) else {
        return "";
    };
    let mut head = vec![0u8; 65536];
    let Ok(n) = f.read(&mut head) else {
        return "";
    };
    image_format_bytes(&head[..n])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_or_junk_inputs_never_panic() {
        assert_eq!(img_size_bytes(&[]), None);
        assert_eq!(img_size_bytes(b"short"), None);
        assert_eq!(img_size_bytes(&[0u8; 64]), None);
        assert_eq!(jpeg_size(&[]), None);
        assert_eq!(jpeg_size(&[0xFF, 0xD8]), None);
        assert_eq!(jpeg_size(&[0xFF, 0xD8, 0xFF, 0xE0, 0xFF]), None);
        assert_eq!(webp_size(&[]), None);
        assert_eq!(webp_size(b"RIFF1234WEBP"), None);
        assert_eq!(image_format_bytes(&[]), "");
        assert_eq!(
            image_format_file(Path::new("definitely-no-such-file.bin")),
            ""
        );
    }

    #[test]
    fn minimal_png_header_parses() {
        let mut d = vec![0u8; 33];
        d[0..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        d[12..16].copy_from_slice(b"IHDR");
        d[16..20].copy_from_slice(&640u32.to_be_bytes());
        d[20..24].copy_from_slice(&480u32.to_be_bytes());
        assert_eq!(img_size_bytes(&d), Some((640, 480)));
        assert_eq!(image_format_bytes(&d), "PNG");
        // truncated PNG without IHDR is not reported as PNG
        assert_eq!(image_format_bytes(b"\x89PNG\r\n\x1a\n"), "");
    }
}
