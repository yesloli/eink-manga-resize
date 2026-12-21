//! Node 27: GUI skeleton, theme tokens, font fallback and headless selftest.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use mrz_core::env_tools::ToolEnv;
use mrz_gui::app::GuiApp;
use mrz_gui::selftest;
use mrz_gui::theme::{ThemeMode, Tokens};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("mrz_gui_n27_{}_{}_{}", std::process::id(), tag, n));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn empty_tools() -> ToolEnv {
    ToolEnv {
        ffmpeg: String::new(),
        calibre: String::new(),
        pdf: false,
        pdfium: None,
    }
}

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_mrz-gui")
}

#[test]
fn headless_frames_render_in_light_and_dark_without_a_window() {
    let td = TempDir::new("frames");
    let cfg = td.path().join("config.json");
    let (ctx, font_report) = mrz_gui::new_headless_context(ThemeMode::Light, true);
    assert!(font_report.cjk_ok, "{font_report:?}");

    let mut app = GuiApp::new_headless(cfg.clone(), empty_tools());
    let attached = app.attach(&ctx, true);
    assert!(attached.cjk_ok);
    assert_eq!(app.theme, ThemeMode::Light);

    // Light frame
    let light = app.run_frame(&ctx, mrz_gui::headless_input(1284.0, 944.0));
    assert!(light.shapes.len() >= 5, "shapes={}", light.shapes.len());
    assert_eq!(ctx.theme(), eframe::egui::Theme::Light);

    // Switch to dark and render again (real theme switch path).
    app.set_theme(&ctx, ThemeMode::Dark);
    assert_eq!(ctx.theme(), eframe::egui::Theme::Dark);
    let dark = app.run_frame(&ctx, mrz_gui::headless_input(1284.0, 944.0));
    assert!(dark.shapes.len() >= 5, "shapes={}", dark.shapes.len());
    assert_eq!(ctx.theme(), eframe::egui::Theme::Dark);

    // No config was written by rendering; the app starts from defaults.
    assert!(
        !cfg.exists(),
        "headless rendering must not create config.json"
    );
    assert_eq!(app.config_state.config.mode, "auto");
    assert_eq!(app.config_state.config.module, "comic");
    // The backdrop mesh + texts are present as shapes.
    assert!(light
        .shapes
        .iter()
        .any(|s| matches!(s.shape, eframe::egui::Shape::Mesh(_))));
}

#[test]
fn old_config_loads_and_shows_normalized_brand() {
    let td = TempDir::new("oldcfg");
    let cfg_path = td.path().join("config.json");
    // Minimal old-style config: removed brand "Amazon Kindle" + stale model.
    fs::write(
        &cfg_path,
        r#"{"brand":"Amazon Kindle","model":"Kindle Paperwhite 5","mode":"auto","width":1072,"height":1448,"theme_unknown":1}"#,
    )
    .unwrap();
    let mut app = GuiApp::new_headless(cfg_path.clone(), empty_tools());
    // load_config normalises the removed brand to the preferred default.
    assert_ne!(app.config_state.config.brand, "Amazon Kindle");
    assert!(app
        .catalog
        .devices(&app.config_state.config.brand)
        .map(|d| d.iter().any(|x| x.model == app.config_state.config.model))
        .unwrap_or(false));
    let ctx = eframe::egui::Context::default();
    let report = app.attach(&ctx, true);
    assert!(report.cjk_ok);
    let _ = app.run_frame(&ctx, mrz_gui::headless_input(1284.0, 944.0));
    // Theme tokens used by the shell reflect the default light mode.
    assert_eq!(app.tokens().mode, ThemeMode::Light);
    assert_eq!(Tokens::light().accent, app.tokens().accent);
}

#[test]
fn selftest_library_passes_and_reports_checks() {
    let out = selftest::run();
    assert!(out.ok, "selftest failed:\n{}", out.text);
    assert_eq!(out.failed, 0);
    assert!(out.passed >= 6, "{}", out.text);
    assert!(
        out.text.contains("mrz-gui 原生界面自检") || out.text.contains("原生界面自检（无窗口）")
    );
    assert!(out.text.contains("[PASS] fonts.cjk"), "{}", out.text);
    assert!(out.text.contains("[PASS] frame.light"), "{}", out.text);
    assert!(out.text.contains("[PASS] frame.dark"), "{}", out.text);
    assert!(out.text.contains("result: "), "{}", out.text);
    assert!(selftest::token_summary().contains("light accent"));
}

#[test]
fn cli_flags_work_without_opening_a_window() {
    let td = TempDir::new("cli");
    let out = Command::new(bin())
        .arg("--selftest")
        .current_dir(td.path())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "stdout={stdout} stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("[PASS] fonts.cjk"), "{stdout}");
    assert!(stdout.contains("result: 6 passed, 0 failed"), "{stdout}");

    let out = Command::new(bin()).arg("--version").output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("mrz-gui "));

    let out = Command::new(bin()).arg("--help").output().unwrap();
    assert!(out.status.success());
    let help = String::from_utf8_lossy(&out.stdout);
    assert!(help.contains("--selftest"), "{help}");
    assert!(help.contains("USAGE"), "{help}");

    let out = Command::new(bin()).arg("--nope").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}
