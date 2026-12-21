//! `mrz-gui` — native egui/eframe GUI for 墨水屏阅读器点对点适配.
//!
//! Nodes:
//! - 27: framework wiring, Liquid-Glass theme tokens, CJK font fallback and
//!   the headless selftest.
//! - 28+: layout, custom widgets, file list and inspector panels.
//!
//! Everything except the final eframe window loop is headless-testable: create
//! a context with [`new_headless_context`] and run [`GuiApp::run_frame`].

pub mod app;
pub mod dialogs;
pub mod fonts;
pub mod icon;
pub mod instance;
pub mod launch;
pub mod selftest;
pub mod taskbar;
pub mod theme;
pub mod tray;
pub mod ui;
pub mod view;
pub mod widgets;
pub mod window_chrome;

pub use app::GuiApp;
pub use fonts::FontInstall;
pub use theme::{ThemeMode, Tokens};
pub use ui::{LayoutReport, MIN_H, MIN_W, WIN_H, WIN_W};

/// Headless context wired the same way as the real app (fonts + theme).
pub fn new_headless_context(
    mode: ThemeMode,
    add_system_provider: bool,
) -> (eframe::egui::Context, FontInstall) {
    let ctx = eframe::egui::Context::default();
    let report = fonts::install(&ctx, add_system_provider);
    theme::apply_theme(&ctx, mode);
    (ctx, report)
}

/// Minimal `RawInput` for a headless frame of the given logical size.
pub fn headless_input(width: f32, height: f32) -> eframe::egui::RawInput {
    eframe::egui::RawInput {
        screen_rect: Some(eframe::egui::Rect::from_min_size(
            eframe::egui::Pos2::ZERO,
            eframe::egui::vec2(width, height),
        )),
        ..Default::default()
    }
}
