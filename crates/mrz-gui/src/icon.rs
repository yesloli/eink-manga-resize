//! Application icon (node 33).
//!
//! The runtime window/taskbar icon is decoded from an embedded 128×128 PNG
//! (generated from the Python Studio `studio.ico`, the product icon the native
//! GUI replaces). The EXE file icon / version resource is embedded by
//! `build.rs` via `assets/app.rc`.

/// 128×128 RGBA PNG of the app icon (`assets/icon_128.png`).
pub const ICON_PNG: &[u8] = include_bytes!("../assets/icon_128.png");

/// Icon used for `ViewportBuilder::with_icon`.
pub fn window_icon() -> eframe::egui::IconData {
    let img = image::load_from_memory_with_format(ICON_PNG, image::ImageFormat::Png)
        .expect("embedded icon PNG must decode");
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    eframe::egui::IconData {
        rgba: rgba.into_raw(),
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_icon_decodes_to_rgba_with_opaque_pixels() {
        let icon = window_icon();
        assert_eq!((icon.width, icon.height), (128, 128));
        assert_eq!(icon.rgba.len(), 128 * 128 * 4);
        // The Studio icon has a rounded purple tile: centre pixel is opaque
        // and visibly blue-ish (not a blank/transparent frame).
        let idx = ((64 * 128) + 64) * 4;
        let (r, g, b, a) = (
            icon.rgba[idx],
            icon.rgba[idx + 1],
            icon.rgba[idx + 2],
            icon.rgba[idx + 3],
        );
        assert_eq!(a, 255, "centre pixel alpha");
        assert!(
            b > r && b > 150,
            "expected blue-ish centre, got {r},{g},{b}"
        );
        // Corner is transparent (rounded corners).
        assert_eq!(icon.rgba[3], 0, "corner pixel alpha");
    }
}
