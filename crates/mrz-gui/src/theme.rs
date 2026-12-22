//! Liquid-Glass style tokens and egui theme installation (node 27).
//!
//! All colors/shadows/radii live in [`Tokens`] so the UI code never hardcodes
//! theme-dependent colors. The backdrop is a small interpolated vertex mesh
//! ("aurora" gradient) painted behind every widget; glass cards are
//! semi-transparent fills with a light stroke and a soft shadow.
//!
//! Light and dark palettes follow the macOS/iOS 2025 "Liquid Glass" direction:
//! translucent white (light) / deep navy (dark) panels, vivid system blue
//! accent, capsule controls, soft layered shadows.

use std::collections::BTreeMap;

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Margin, Painter, Pos2, Rect, Shadow, Stroke,
    TextStyle, Theme, ThemePreference, Visuals,
};

/// Light / dark theme selection (in-memory only; the 24-key Python config has
/// no theme key, so the Rust GUI must not add one to `config.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
}

impl ThemeMode {
    pub fn toggled(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }

    pub fn theme(self) -> Theme {
        match self {
            Self::Light => Theme::Light,
            Self::Dark => Theme::Dark,
        }
    }

    pub fn preference(self) -> ThemePreference {
        ThemePreference::from(self.theme())
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "浅色",
            Self::Dark => "深色",
        }
    }
}

/// All theme-dependent visual values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tokens {
    pub mode: ThemeMode,

    // Text
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub text_on_accent: Color32,

    // Accent / semantic colors (foreground) + soft backgrounds for badges
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_soft: Color32,
    pub success: Color32,
    pub success_soft: Color32,
    pub warning: Color32,
    pub warning_soft: Color32,
    pub danger: Color32,
    pub danger_soft: Color32,
    pub neutral_text: Color32,
    pub neutral_soft: Color32,

    // Glass surfaces
    pub glass: Color32,
    pub glass_strong: Color32,
    pub glass_stroke: Color32,
    pub glass_highlight: Color32,
    pub input_fill: Color32,
    pub input_stroke: Color32,
    pub popup_fill: Color32,
    pub divider: Color32,
    pub selection: Color32,
    pub switch_off: Color32,
    pub switch_on: Color32,
    pub track: Color32,
    pub shadow: Shadow,

    // Backdrop gradient
    pub backdrop_top: Color32,
    pub backdrop_bottom: Color32,
    pub aurora_a: Color32,
    pub aurora_b: Color32,
    pub aurora_c: Color32,

    // Radii (logical px)
    pub card_radius: u8,
    pub tile_radius: u8,
    pub input_radius: u8,
    pub popup_radius: u8,
}

fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb(
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
    )
}

fn rgba(hex: u32, alpha: f32) -> Color32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
        a,
    )
}

impl Tokens {
    pub fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            text_primary: rgb(0x1d1d1f),
            text_secondary: rgb(0x48484a),
            text_muted: rgb(0x86868b),
            text_on_accent: Color32::WHITE,
            accent: rgb(0x007aff),
            accent_hover: rgb(0x1a88ff),
            accent_soft: rgba(0x007aff, 0.11),
            success: rgb(0x248a3d),
            success_soft: rgba(0x34c759, 0.15),
            warning: rgb(0x9a5b00),
            warning_soft: rgba(0xff9f0a, 0.14),
            danger: rgb(0xc9291f),
            danger_soft: rgba(0xff3b30, 0.11),
            neutral_text: rgb(0x6e6e73),
            neutral_soft: rgba(0x767680, 0.12),
            glass: rgba(0xffffff, 0.80),
            glass_strong: rgba(0xffffff, 0.92),
            glass_stroke: rgba(0x3c3c43, 0.10),
            glass_highlight: rgba(0xffffff, 0.95),
            input_fill: rgba(0x767680, 0.085),
            input_stroke: rgba(0x3c3c43, 0.15),
            popup_fill: rgba(0xffffff, 0.97),
            divider: rgba(0x3c3c43, 0.09),
            selection: rgba(0x007aff, 0.13),
            switch_off: rgba(0x787880, 0.24),
            switch_on: rgb(0x34c759),
            track: rgba(0x767680, 0.18),
            shadow: Shadow {
                offset: [0, 8],
                blur: 26,
                spread: 0,
                color: rgba(0x1f2937, 0.10),
            },
            backdrop_top: rgb(0xf1f4fa),
            backdrop_bottom: rgb(0xfafafc),
            aurora_a: rgb(0xd7e5ff),
            aurora_b: rgb(0xeee2ff),
            aurora_c: rgb(0xd9f1f6),
            card_radius: 18,
            tile_radius: 12,
            input_radius: 10,
            popup_radius: 14,
        }
    }

    pub fn dark() -> Self {
        Self {
            mode: ThemeMode::Dark,
            text_primary: rgb(0xf5f5f7),
            text_secondary: rgb(0xc7c7cc),
            text_muted: rgb(0x8e8e93),
            text_on_accent: Color32::WHITE,
            accent: rgb(0x0a84ff),
            accent_hover: rgb(0x409cff),
            accent_soft: rgba(0x0a84ff, 0.20),
            success: rgb(0x30d158),
            success_soft: rgba(0x30d158, 0.16),
            warning: rgb(0xffb340),
            warning_soft: rgba(0xff9f0a, 0.16),
            danger: rgb(0xff6961),
            danger_soft: rgba(0xff453a, 0.16),
            neutral_text: rgb(0xa1a1a6),
            neutral_soft: rgba(0xffffff, 0.11),
            glass: rgba(0x1c1c1e, 0.72),
            glass_strong: rgba(0x1c1c1e, 0.88),
            glass_stroke: rgba(0xffffff, 0.10),
            glass_highlight: rgba(0xffffff, 0.08),
            input_fill: rgba(0xffffff, 0.075),
            input_stroke: rgba(0xffffff, 0.13),
            popup_fill: rgba(0x2c2c2e, 0.97),
            divider: rgba(0xffffff, 0.09),
            selection: rgba(0x0a84ff, 0.26),
            switch_off: rgb(0x39393d),
            switch_on: rgb(0x30d158),
            track: rgba(0xffffff, 0.15),
            shadow: Shadow {
                offset: [0, 10],
                blur: 30,
                spread: 0,
                color: rgba(0x000000, 0.48),
            },
            backdrop_top: rgb(0x0d0f14),
            backdrop_bottom: rgb(0x16161b),
            aurora_a: rgb(0x1b2b52),
            aurora_b: rgb(0x372456),
            aurora_c: rgb(0x113a46),
            card_radius: 18,
            tile_radius: 12,
            input_radius: 10,
            popup_radius: 14,
        }
    }

    pub fn card(&self) -> CornerRadius {
        CornerRadius::same(self.card_radius)
    }

    pub fn tile(&self) -> CornerRadius {
        CornerRadius::same(self.tile_radius)
    }

    pub fn input(&self) -> CornerRadius {
        CornerRadius::same(self.input_radius)
    }

    pub fn popup(&self) -> CornerRadius {
        CornerRadius::same(self.popup_radius)
    }

    pub fn pill() -> CornerRadius {
        CornerRadius::same(255)
    }

    /// Hairline stroke used on glass cards.
    pub fn glass_stroke_width(&self) -> Stroke {
        Stroke::new(1.0, self.glass_stroke)
    }
}

/// Tokens for a theme mode.
pub fn tokens(mode: ThemeMode) -> Tokens {
    match mode {
        ThemeMode::Light => Tokens::light(),
        ThemeMode::Dark => Tokens::dark(),
    }
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let a = a.to_array();
    let b = b.to_array();
    let ch = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(ch(a[0], b[0]), ch(a[1], b[1]), ch(a[2], b[2]))
}

fn gauss(u: f32, v: f32, cu: f32, cv: f32, sigma: f32) -> f32 {
    let du = u - cu;
    let dv = v - cv;
    (-(du * du + dv * dv) / (2.0 * sigma * sigma)).exp()
}

/// Aurora backdrop color at normalized position `(u, v)` in `[0, 1]^2`.
pub fn backdrop_color(t: &Tokens, u: f32, v: f32) -> Color32 {
    let base = mix(
        t.backdrop_top,
        t.backdrop_bottom,
        (u * 0.35 + v * 0.65).clamp(0.0, 1.0),
    );
    let c = mix(base, t.aurora_a, 0.62 * gauss(u, v, 0.10, 0.12, 0.42));
    let c = mix(c, t.aurora_b, 0.58 * gauss(u, v, 0.90, 0.28, 0.38));
    mix(c, t.aurora_c, 0.52 * gauss(u, v, 0.60, 1.02, 0.46))
}

/// Paint the aurora gradient mesh covering `rect`.
pub fn paint_backdrop(painter: &Painter, rect: Rect, t: &Tokens) {
    const COLS: usize = 18;
    const ROWS: usize = 12;
    let mut mesh = egui::Mesh::default();
    for gy in 0..=ROWS {
        for gx in 0..=COLS {
            let u = gx as f32 / COLS as f32;
            let v = gy as f32 / ROWS as f32;
            let pos = Pos2::new(
                rect.min.x + u * rect.width(),
                rect.min.y + v * rect.height(),
            );
            mesh.colored_vertex(pos, backdrop_color(t, u, v));
        }
    }
    let stride = (COLS + 1) as u32;
    for gy in 0..ROWS {
        for gx in 0..COLS {
            let i = gy as u32 * stride + gx as u32;
            mesh.add_triangle(i, i + 1, i + stride);
            mesh.add_triangle(i + 1, i + stride + 1, i + stride);
        }
    }
    painter.add(mesh);
}

fn widget_visuals(
    bg_fill: Color32,
    weak_bg_fill: Color32,
    bg_stroke: Stroke,
    fg: Color32,
    radius: u8,
) -> egui::style::WidgetVisuals {
    egui::style::WidgetVisuals {
        bg_fill,
        weak_bg_fill,
        bg_stroke,
        corner_radius: CornerRadius::same(radius),
        fg_stroke: Stroke::new(1.0, fg),
        expansion: 0.0,
    }
}

/// `Visuals` for built-in egui widgets (TextEdit / DragValue / menus / popups)
/// tuned to the glass palette. Most visible surfaces are custom-painted.
fn visuals_for(t: &Tokens) -> Visuals {
    let mut v = match t.mode {
        ThemeMode::Light => Visuals::light(),
        ThemeMode::Dark => Visuals::dark(),
    };
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = t.popup_fill;
    v.window_stroke = Stroke::new(1.0, t.glass_stroke);
    v.window_corner_radius = CornerRadius::same(t.popup_radius);
    v.menu_corner_radius = CornerRadius::same(t.input_radius);
    v.window_shadow = t.shadow;
    v.popup_shadow = t.shadow;
    v.extreme_bg_color = match t.mode {
        ThemeMode::Light => rgb(0xf2f4fa),
        ThemeMode::Dark => rgb(0x171a28),
    };
    v.faint_bg_color = t.accent_soft;
    v.hyperlink_color = t.accent;
    v.selection = egui::style::Selection {
        bg_fill: t.selection,
        stroke: Stroke::new(1.0, t.accent),
    };
    v.override_text_color = None;
    let r = t.input_radius;
    v.widgets.noninteractive = widget_visuals(
        Color32::TRANSPARENT,
        Color32::TRANSPARENT,
        Stroke::NONE,
        t.text_secondary,
        10,
    );
    v.widgets.inactive = widget_visuals(
        t.input_fill,
        t.input_fill,
        Stroke::new(1.0, t.input_stroke),
        t.text_primary,
        r,
    );
    v.widgets.hovered = widget_visuals(
        t.accent_soft,
        t.accent_soft,
        Stroke::new(1.0, t.accent),
        t.text_primary,
        r,
    );
    v.widgets.active = widget_visuals(
        t.accent_soft,
        t.accent_soft,
        Stroke::new(1.0, t.accent),
        t.text_primary,
        r,
    );
    v.widgets.open = widget_visuals(
        t.input_fill,
        t.input_fill,
        Stroke::new(1.0, t.accent),
        t.text_primary,
        r,
    );
    v
}

/// Install the full style set + both theme palettes on `ctx` and select
/// `mode`. Switching themes later is just `ctx.set_theme(mode.preference())`
/// (both styles are already configured).
pub fn apply_theme(ctx: &egui::Context, mode: ThemeMode) {
    ctx.set_theme(mode.preference());

    let light = Tokens::light();
    let dark = Tokens::dark();

    ctx.all_styles_mut(|style| {
        let mut ts = BTreeMap::new();
        let prop = FontFamily::Proportional;
        ts.insert(TextStyle::Heading, FontId::new(21.0, prop.clone()));
        ts.insert(TextStyle::Body, FontId::new(13.5, prop.clone()));
        ts.insert(TextStyle::Button, FontId::new(13.0, prop.clone()));
        ts.insert(TextStyle::Small, FontId::new(11.0, prop.clone()));
        ts.insert(
            TextStyle::Monospace,
            FontId::new(11.5, FontFamily::Monospace),
        );
        ts.insert(
            TextStyle::Name("mrz_brand".into()),
            FontId::new(22.0, prop.clone()),
        );
        ts.insert(
            TextStyle::Name("mrz_title".into()),
            FontId::new(15.0, prop.clone()),
        );
        ts.insert(
            TextStyle::Name("mrz_section".into()),
            FontId::new(14.0, prop.clone()),
        );
        ts.insert(
            TextStyle::Name("mrz_tiny".into()),
            FontId::new(10.5, prop.clone()),
        );
        ts.insert(TextStyle::Name("mrz_stat".into()), FontId::new(24.0, prop));
        style.text_styles = ts;
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 7.0);
        style.spacing.interact_size = egui::vec2(36.0, 30.0);
        style.spacing.window_margin = Margin::same(12);
        style.spacing.menu_margin = Margin::same(6);
        style.animation_time = 0.10;
    });

    ctx.set_visuals_of(Theme::Light, visuals_for(&light));
    ctx.set_visuals_of(Theme::Dark, visuals_for(&dark));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_and_dark_tokens_are_distinct_and_complete() {
        let l = Tokens::light();
        let d = Tokens::dark();
        assert_eq!(l.mode, ThemeMode::Light);
        assert_eq!(d.mode, ThemeMode::Dark);
        assert_ne!(l.text_primary, d.text_primary);
        assert_ne!(l.glass, d.glass);
        assert_ne!(l.backdrop_top, d.backdrop_top);
        assert_ne!(l.shadow.color, d.shadow.color);
        assert_eq!(l.card_radius, d.card_radius);
        assert_eq!(Tokens::pill(), CornerRadius::same(255));
        // Accent stays the vivid system blue in both modes.
        assert_eq!(l.accent, rgb(0x007aff));
        assert_eq!(d.accent, rgb(0x0a84ff));
    }

    #[test]
    fn backdrop_gradient_is_continuous_and_theme_specific() {
        let l = Tokens::light();
        let d = Tokens::dark();
        let c00 = backdrop_color(&l, 0.0, 0.0);
        let c10 = backdrop_color(&l, 1.0, 0.0);
        assert_ne!(c00, c10);
        // Small step in uv gives a small color change (no hard bands).
        let near = backdrop_color(&l, 0.5, 0.5);
        let near2 = backdrop_color(&l, 0.51, 0.5);
        let diff = (i32::from(near.r()) - i32::from(near2.r())).abs()
            + (i32::from(near.g()) - i32::from(near2.g())).abs();
        assert!(diff <= 6, "uv step changed color by {diff}");
        // Light backdrop is bright, dark backdrop is dim.
        assert!(c00.r() > 200 && c00.g() > 200);
        let d00 = backdrop_color(&d, 0.0, 0.0);
        assert!(d00.r() < 80 && d00.g() < 80);
    }

    #[test]
    fn apply_theme_installs_styles_for_both_modes_and_switches() {
        let ctx = egui::Context::default();
        apply_theme(&ctx, ThemeMode::Light);
        assert_eq!(ctx.theme(), Theme::Light);
        let light_style = ctx.style_of(Theme::Light);
        assert_eq!(light_style.visuals.panel_fill, Color32::TRANSPARENT);
        assert_eq!(light_style.visuals.window_fill, Tokens::light().popup_fill);
        let dark_style = ctx.style_of(Theme::Dark);
        assert_eq!(dark_style.visuals.window_fill, Tokens::dark().popup_fill);
        assert_eq!(
            light_style.text_styles.get(&TextStyle::Body),
            Some(&FontId::new(13.5, FontFamily::Proportional))
        );

        ctx.set_theme(ThemeMode::Dark.preference());
        assert_eq!(ctx.theme(), Theme::Dark);
        ctx.set_theme(ThemeMode::Light.preference());
        assert_eq!(ctx.theme(), Theme::Light);
    }
}
