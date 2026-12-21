//! CJK font installation and fallback (node 27).
//!
//! Node 2 decision: do not bundle fonts. The eframe app relies on its default
//! OS font fallback provider (`system_fonts` feature → fontique/DirectWrite).
//! If Chinese glyphs are still missing (headless contexts or unusual Windows
//! installations), we explicitly load the first available system font from
//! `%WINDIR%\Fonts\` in the order `msyh.ttc` → `Deng.ttf` → `simhei.ttf` and
//! put it first in the Proportional family (and append to Monospace).

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId};

/// Sample covering the exact UI glyph set (Chinese labels, middle dot, digits).
pub const CJK_SAMPLE: &str = "墨水屏阅读器点对点适配·文件库需处理已点对点轻小说";

/// Result of [`install`], shown in the selftest and stored on the app.
#[derive(Debug, Clone, PartialEq)]
pub struct FontInstall {
    /// True when this call registered the system font provider itself.
    pub system_provider: bool,
    /// Path of the explicit fallback font that was loaded (None = OS fallback worked).
    pub fallback: Option<String>,
    /// True when [`CJK_SAMPLE`] has glyphs in the Proportional family.
    pub cjk_ok: bool,
    /// Rendered width of [`CJK_SAMPLE`] at 16 px (points), for baseline records.
    pub sample_width: f32,
}

/// First available system CJK font candidates (Windows).
pub fn fallback_candidates() -> Vec<PathBuf> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_owned());
    let dir = PathBuf::from(windir).join("Fonts");
    ["msyh.ttc", "Deng.ttf", "simhei.ttf"]
        .iter()
        .map(|name| dir.join(name))
        .collect()
}

/// Probe whether Chinese text renders through the current fonts.
pub fn probe_cjk(ctx: &egui::Context) -> (bool, f32) {
    ctx.fonts_mut(|fonts| {
        let id = FontId::new(16.0, FontFamily::Proportional);
        let ok = fonts.has_glyphs(&id, CJK_SAMPLE);
        let galley = fonts.layout_no_wrap(CJK_SAMPLE.to_owned(), id, Color32::BLACK);
        (ok, galley.size().x)
    })
}

/// Install fonts on `ctx` and report whether Chinese glyphs are available.
///
/// `add_system_provider` should be `true` for standalone headless contexts;
/// the eframe app passes `false` because eframe already registered the
/// provider before calling our creator closure.
pub fn install(ctx: &egui::Context, add_system_provider: bool) -> FontInstall {
    if add_system_provider {
        ctx.add_font_provider(Arc::new(
            egui_system_font_provider::SystemFontProvider::new(),
        ));
    }

    let (ok, width) = probe_cjk(ctx);
    if ok {
        return FontInstall {
            system_provider: add_system_provider,
            fallback: None,
            cjk_ok: true,
            sample_width: width,
        };
    }

    for path in fallback_candidates() {
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let mut defs = FontDefinitions::default();
        let name = "mrz-cjk-fallback".to_owned();
        defs.font_data
            .insert(name.clone(), Arc::new(FontData::from_owned(bytes)));
        defs.families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, name.clone());
        defs.families
            .entry(FontFamily::Monospace)
            .or_default()
            .push(name);
        ctx.set_fonts(defs);
        // `set_fonts` schedules the new definitions for the next pass. Our
        // probe above already laid out text in this pass, so run one empty
        // pass to apply the pending fonts before measuring again. Headless
        // callers have no GPU uploader, so discard the texture deltas.
        let mut pass = ctx.run_ui(egui::RawInput::default(), |_| {});
        pass.textures_delta.clear();
        let (ok, width) = probe_cjk(ctx);
        if ok {
            return FontInstall {
                system_provider: add_system_provider,
                fallback: Some(path.display().to_string()),
                cjk_ok: true,
                sample_width: width,
            };
        }
    }

    // Nothing worked: report honestly (caller decides how to surface it).
    let (ok, width) = probe_cjk(ctx);
    FontInstall {
        system_provider: add_system_provider,
        fallback: None,
        cjk_ok: ok,
        sample_width: width,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_provider_renders_chinese_headlessly() {
        let ctx = egui::Context::default();
        let report = install(&ctx, true);
        assert!(
            report.cjk_ok,
            "CJK glyphs missing with system provider: {report:?}"
        );
        assert!(
            report.sample_width > 100.0,
            "sample width too small: {report:?}"
        );
    }

    #[test]
    fn explicit_windows_fallback_works_without_provider() {
        let ctx = egui::Context::default();
        let report = install(&ctx, false);
        // Without the provider egui's bundled fonts have no CJK glyphs, so the
        // explicit %WINDIR%\Fonts fallback must have kicked in on Windows.
        assert!(
            report.cjk_ok,
            "no CJK glyphs even after fallback: {report:?}"
        );
        assert!(
            report.fallback.is_some(),
            "expected explicit fallback font path, got {report:?}"
        );
        let path = report.fallback.unwrap();
        assert!(
            path.to_lowercase().contains("\\fonts\\"),
            "unexpected fallback path: {path}"
        );
        let (ok, width) = probe_cjk(&ctx);
        assert!(ok && width > 100.0);
    }
}
