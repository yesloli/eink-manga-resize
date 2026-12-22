//! Custom-painted "Liquid Glass" widgets and the per-frame hit map (node 28).
//!
//! Most surfaces are drawn directly with `egui::Painter` for pixel-level
//! control of the design language; every interactive region is registered in
//! [`HitMap`] so headless tests can simulate pointer input at recorded rects
//! and assert layout bounds without a window.

use std::collections::BTreeMap;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Painter, Pos2, Rect,
    Response, Sense, Stroke, StrokeKind, Ui, Vec2,
};

use crate::theme::Tokens;
use crate::view::Tone;

/// One interactive region recorded during a frame.
#[derive(Debug, Clone, PartialEq)]
pub struct HitEntry {
    pub rect: Rect,
    pub label: String,
    pub tooltip: Option<String>,
    pub enabled: bool,
}

/// Per-frame map of interactive regions keyed by stable ids (`mode.comic`,
/// `btn.add_files`, `row.0`, `dd.brand`, `target.mode.auto`, …).
#[derive(Debug, Default, Clone)]
pub struct HitMap {
    entries: BTreeMap<String, HitEntry>,
}

impl HitMap {
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn record(
        &mut self,
        id: impl Into<String>,
        rect: Rect,
        label: impl Into<String>,
        tooltip: Option<&str>,
        enabled: bool,
    ) {
        self.entries.insert(
            id.into(),
            HitEntry {
                rect,
                label: label.into(),
                tooltip: tooltip.map(str::to_owned),
                enabled,
            },
        );
    }

    pub fn get(&self, id: &str) -> Option<&HitEntry> {
        self.entries.get(id)
    }

    pub fn rect(&self, id: &str) -> Option<Rect> {
        self.entries.get(id).map(|e| e.rect)
    }

    pub fn contains(&self, id: &str) -> bool {
        self.entries.contains_key(id)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn ids(&self) -> Vec<&str> {
        self.entries.keys().map(String::as_str).collect()
    }

    /// Iterate `(id, entry)` in id order (used by the automation dump hook).
    pub fn iter(&self) -> impl Iterator<Item = (&str, &HitEntry)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v))
    }
}

pub fn font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

/// Semibold family (Segoe UI Bold + Microsoft YaHei Bold when present on Windows;
/// falls back to the default proportional family if unavailable).
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(std::sync::Arc::from("bold")))
}

pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

/// Width of `text` at `size` px (points).
pub fn text_width(ctx: &egui::Context, text: &str, size: f32) -> f32 {
    ctx.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(text.to_owned(), font(size), Color32::BLACK)
            .size()
            .x
    })
}

/// Truncate `text` with an ellipsis so it fits into `max_w`.
pub fn fit_text(ctx: &egui::Context, text: &str, size: f32, max_w: f32) -> String {
    if max_w <= 0.0 {
        return String::new();
    }
    if text_width(ctx, text, size) <= max_w {
        return text.to_owned();
    }
    let ell = "…";
    if text_width(ctx, ell, size) > max_w {
        return ell.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let mut cand: String = chars[..mid].iter().collect();
        cand.push('…');
        if text_width(ctx, &cand, size) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut out: String = chars[..lo].iter().collect();
    out.push('…');
    out
}

/// Register an interaction region and attach hover cursor/tooltip.
pub fn hit(
    ui: &Ui,
    id: &str,
    rect: Rect,
    hits: &mut HitMap,
    label: &str,
    tooltip: Option<&str>,
    enabled: bool,
) -> Response {
    let resp = ui.interact(rect, egui::Id::unique(("mrz-gui", id)), Sense::click());
    let resp = resp.on_hover_cursor(if enabled {
        CursorIcon::PointingHand
    } else {
        CursorIcon::Default
    });
    let resp = if let Some(tip) = tooltip {
        resp.on_hover_text(tip)
    } else {
        resp
    };
    hits.record(id, rect, label, tooltip, enabled);
    resp
}

pub fn tone_fg(t: &Tokens, tone: Tone) -> Color32 {
    match tone {
        Tone::Accent => t.accent,
        Tone::Success => t.success,
        Tone::Warning => t.warning,
        Tone::Danger => t.danger,
        Tone::Info => t.accent,
        Tone::Neutral => t.text_secondary,
        Tone::Muted => t.text_muted,
    }
}

pub fn tone_bg(t: &Tokens, tone: Tone) -> Color32 {
    match tone {
        Tone::Accent | Tone::Info => t.accent_soft,
        Tone::Success => t.success_soft,
        Tone::Warning => t.warning_soft,
        Tone::Danger => t.danger_soft,
        Tone::Neutral | Tone::Muted => t.neutral_soft,
    }
}

/// Glass card: soft shadow + translucent fill + hairline stroke.
pub fn glass_card(painter: &Painter, rect: Rect, t: &Tokens, strong: bool) {
    painter.add(t.shadow.as_shape(rect, t.card()));
    let fill = if strong { t.glass_strong } else { t.glass };
    painter.rect_filled(rect, t.card(), fill);
    painter.rect_stroke(
        rect,
        t.card(),
        Stroke::new(1.0, t.glass_stroke),
        StrokeKind::Inside,
    );
}

/// Small glass tile (nested surfaces like the device box or inputs).
pub fn glass_tile(painter: &Painter, rect: Rect, t: &Tokens, fill: Color32, radius: CornerRadius) {
    painter.rect_filled(rect, radius, fill);
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, t.input_stroke),
        StrokeKind::Inside,
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillKind {
    Primary,
    Ghost,
    Quiet,
    Danger,
}

pub struct PillSpec<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub kind: PillKind,
    pub enabled: bool,
    pub tooltip: Option<&'a str>,
}

/// Capsule button. Returns true when clicked while enabled.
pub fn pill_button(
    ui: &Ui,
    painter: &Painter,
    t: &Tokens,
    hits: &mut HitMap,
    rect: Rect,
    spec: PillSpec<'_>,
) -> bool {
    let resp = hit(
        ui,
        spec.id,
        rect,
        hits,
        spec.label,
        spec.tooltip,
        spec.enabled,
    );
    let hovered = resp.hovered() && spec.enabled;
    // Smooth hover transition (0.12 s) so pale glass buttons visibly react.
    let hov =
        ui.ctx()
            .animate_bool_with_time(egui::Id::unique(("pill.hover", spec.id)), hovered, 0.12);
    let radius = Tokens::pill();
    let (bg, fg, stroke) = match spec.kind {
        PillKind::Primary => {
            // Apple filled button: solid accent, subtle drop shadow, hover lighten.
            let bg = if !spec.enabled {
                with_alpha(t.accent, 0.42)
            } else {
                mix_color(t.accent, t.accent_hover, hov)
            };
            if spec.enabled {
                painter.add(
                    egui::Shadow {
                        offset: [0, 2],
                        blur: 8,
                        spread: 0,
                        color: with_alpha(
                            Color32::BLACK,
                            if t.mode == crate::theme::ThemeMode::Dark {
                                0.35
                            } else {
                                0.16
                            },
                        ),
                    }
                    .as_shape(rect, radius),
                );
            }
            (bg, t.text_on_accent, Stroke::NONE)
        }
        PillKind::Ghost => {
            // Apple grey secondary button: visible neutral fill at rest, accent tint on hover.
            let bg = if !spec.enabled {
                with_alpha(t.text_primary, 0.03)
            } else {
                mix_color(t.neutral_soft, with_alpha(t.accent, 0.16), hov)
            };
            let fg = if spec.enabled {
                t.text_primary
            } else {
                t.text_muted
            };
            let stroke = Stroke::new(1.0, with_alpha(t.accent, 0.55 * hov));
            (bg, fg, stroke)
        }
        PillKind::Quiet => {
            let bg = if spec.enabled {
                mix_color(Color32::TRANSPARENT, t.neutral_soft, hov)
            } else {
                Color32::TRANSPARENT
            };
            let fg = if spec.enabled {
                t.text_secondary
            } else {
                t.text_muted
            };
            (bg, fg, Stroke::NONE)
        }
        PillKind::Danger => {
            let bg = if spec.enabled {
                mix_color(with_alpha(t.danger, 0.08), t.danger_soft, hov)
            } else {
                Color32::TRANSPARENT
            };
            (
                bg,
                if spec.enabled { t.danger } else { t.text_muted },
                Stroke::NONE,
            )
        }
    };
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, radius, bg);
    }
    if stroke != Stroke::NONE {
        painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);
    }
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        spec.label,
        bold(13.0),
        fg,
    );
    resp.clicked() && spec.enabled
}

fn with_alpha(c: Color32, alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (alpha.clamp(0.0, 1.0) * 255.0) as u8)
}

/// Linear interpolation of two colours (straight-alpha channels).
pub fn mix_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let ca = a.to_srgba_unmultiplied();
    let cb = b.to_srgba_unmultiplied();
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(
        m(ca[0], cb[0]),
        m(ca[1], cb[1]),
        m(ca[2], cb[2]),
        m(ca[3], cb[3]),
    )
}

/// Multiply the alpha of a colour (used for fade/slide animations).
pub fn fade_color(c: Color32, factor: f32) -> Color32 {
    let ca = c.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(
        ca[0],
        ca[1],
        ca[2],
        ((ca[3] as f32) * factor.clamp(0.0, 1.0)).round() as u8,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegTone {
    /// Floating glass thumb (top bar mode switch / inspector mini segments).
    Glass,
    /// Neutral capsule track with accent-soft active pill.
    Subtle,
}

/// Segmented control. `options` are `(id_key, label)`. Returns clicked index.
#[allow(clippy::too_many_arguments)]
pub fn segmented(
    ui: &Ui,
    painter: &Painter,
    t: &Tokens,
    hits: &mut HitMap,
    id_prefix: &str,
    rect: Rect,
    options: &[(&str, &str)],
    active: usize,
    enabled: bool,
    tone: SegTone,
) -> Option<usize> {
    let pill = Tokens::pill();
    let (track_fill, track_stroke) = match tone {
        SegTone::Glass => (
            t.neutral_soft,
            Stroke::new(1.0, with_alpha(t.text_primary, 0.06)),
        ),
        SegTone::Subtle => (
            t.neutral_soft,
            Stroke::new(1.0, with_alpha(t.text_primary, 0.06)),
        ),
    };
    painter.rect_filled(rect, pill, track_fill);
    painter.rect_stroke(rect, pill, track_stroke, StrokeKind::Inside);
    let n = options.len().max(1);
    let seg_w = (rect.width() - 4.0) / n as f32;
    // Animated solid-accent thumb: slides between segments (0.16 s) and uses a
    // saturated fill + white text so the active choice (漫画 / 轻小说, 型号库 /
    // 手动, 顺/逆时针) is unmistakable against the pale glass track.
    let anim = ui.ctx().animate_value_with_time(
        egui::Id::unique((id_prefix, "seg.thumb")),
        active as f32,
        0.16,
    );
    let anim = anim.clamp(0.0, (n - 1) as f32);
    let thumb = Rect::from_min_size(
        Pos2::new(rect.min.x + 2.0 + seg_w * anim, rect.min.y + 2.0),
        Vec2::new(seg_w, rect.height() - 4.0),
    );
    painter.add(
        egui::Shadow {
            offset: [0, 2],
            blur: 6,
            spread: 0,
            color: with_alpha(
                Color32::BLACK,
                if t.mode == crate::theme::ThemeMode::Dark {
                    0.35
                } else {
                    0.16
                },
            ),
        }
        .as_shape(thumb, pill),
    );
    painter.rect_filled(
        thumb,
        pill,
        if enabled {
            t.accent
        } else {
            with_alpha(t.accent, 0.42)
        },
    );
    painter.rect_stroke(
        thumb,
        pill,
        Stroke::new(1.0, with_alpha(Color32::WHITE, 0.24)),
        StrokeKind::Inside,
    );

    let mut clicked = None;
    for (i, (key, label)) in options.iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(rect.min.x + 2.0 + seg_w * i as f32, rect.min.y + 2.0),
            Vec2::new(seg_w, rect.height() - 4.0),
        );
        let id = format!("{id_prefix}.{key}");
        let resp = hit(ui, &id, r, hits, label, None, enabled);
        if i != active && resp.hovered() && enabled {
            painter.rect_filled(r, pill, with_alpha(t.accent, 0.10));
        }
        let fg = if !enabled {
            t.text_muted
        } else if i == active {
            t.text_on_accent
        } else {
            t.text_primary
        };
        let fid = if i == active { bold(12.5) } else { font(12.5) };
        painter.text(r.center(), Align2::CENTER_CENTER, *label, fid, fg);
        if resp.clicked() && enabled {
            clicked = Some(i);
        }
    }
    clicked
}

/// Toggle switch. Draws inside `rect` (track ~40×24, centered vertically) and
/// returns true when clicked (caller flips the value).
#[allow(clippy::too_many_arguments)]
pub fn switch(
    ui: &Ui,
    painter: &Painter,
    t: &Tokens,
    hits: &mut HitMap,
    id: &str,
    track_rect: Rect,
    on: bool,
    enabled: bool,
    tooltip: Option<&str>,
) -> bool {
    let radius = CornerRadius::same((track_rect.height() * 0.5) as u8);
    let resp = hit(
        ui,
        id,
        track_rect.expand(4.0),
        hits,
        if on { "开" } else { "关" },
        tooltip,
        enabled,
    );
    // Animated slide + colour crossfade (0.16 s).
    let p = ui
        .ctx()
        .animate_bool_with_time(egui::Id::unique(("switch", id)), on, 0.16);
    let bg = if !enabled {
        with_alpha(t.switch_off, 0.5)
    } else {
        mix_color(t.switch_off, t.switch_on, p)
    };
    painter.rect_filled(track_rect, radius, bg);
    let r = track_rect.height() * 0.5 - 3.0;
    let x_off = track_rect.min.x + track_rect.height() * 0.5;
    let x_on = track_rect.max.x - track_rect.height() * 0.5;
    let cx = x_off + (x_on - x_off) * p.clamp(0.0, 1.0);
    let knob = Pos2::new(cx, track_rect.center().y);
    painter.add(
        egui::Shadow {
            offset: [0, 1],
            blur: 4,
            spread: 0,
            color: with_alpha(Color32::BLACK, 0.28),
        }
        .as_shape(
            Rect::from_center_size(knob, Vec2::splat(r * 2.0)),
            CornerRadius::same(r as u8),
        ),
    );
    painter.circle_filled(knob, r, Color32::WHITE);
    resp.clicked() && enabled
}

/// Small capsule badge with an optional leading dot. Height 22, caller
/// provides the rect (`badge_width` gives a fitting width).
pub fn badge(painter: &Painter, rect: Rect, t: &Tokens, text: &str, tone: Tone, dot: bool) {
    let pill = Tokens::pill();
    painter.rect_filled(rect, pill, tone_bg(t, tone));
    let fg = tone_fg(t, tone);
    let dot_r = 2.8;
    let text_size = 11.0;
    if dot {
        let tx = rect.min.x + if text.is_empty() { 11.0 } else { 12.0 };
        painter.circle_filled(Pos2::new(tx - 8.0, rect.center().y), dot_r, fg);
    }
    if !text.is_empty() {
        painter.text(
            Pos2::new(
                rect.center().x + if dot { 4.0 } else { 0.0 },
                rect.center().y,
            ),
            Align2::CENTER_CENTER,
            text,
            font(text_size),
            fg,
        );
    }
}

/// Width needed for [`badge`] with the given text.
pub fn badge_width(ctx: &egui::Context, text: &str, dot: bool) -> f32 {
    let tw = text_width(ctx, text, 11.0);
    let left = if dot { 18.0 } else { 11.0 };
    (left + tw + 11.0).max(44.0)
}

/// Horizontal slider (`value` in `min..=max`). Returns the new value when the
/// user clicks or drags. `rect` is the interaction strip (height 24+).
#[allow(clippy::too_many_arguments)]
pub fn slider(
    ui: &Ui,
    painter: &Painter,
    t: &Tokens,
    hits: &mut HitMap,
    id: &str,
    rect: Rect,
    value: i64,
    min: i64,
    max: i64,
    enabled: bool,
    tooltip: Option<&str>,
) -> Option<i64> {
    // A slider must sense drags as well as clicks (click-only widgets never
    // report `Response::dragged()`).
    let resp = ui
        .interact(
            rect,
            egui::Id::unique(("mrz-gui", id)),
            Sense::click_and_drag(),
        )
        .on_hover_cursor(if enabled {
            CursorIcon::PointingHand
        } else {
            CursorIcon::Default
        });
    let resp = if let Some(tip) = tooltip {
        resp.on_hover_text(tip)
    } else {
        resp
    };
    hits.record(id, rect, format!("{value}"), tooltip, enabled);
    let min = min.min(max);
    let span = (max - min).max(1) as f32;
    let frac = ((value - min) as f32 / span).clamp(0.0, 1.0);
    let track_y = rect.center().y;
    let track = Rect::from_min_max(
        Pos2::new(rect.min.x + 7.0, track_y - 2.0),
        Pos2::new(rect.max.x - 7.0, track_y + 2.0),
    );
    painter.rect_filled(track, Tokens::pill(), t.track);
    let fill_w = track.width() * frac;
    if fill_w > 0.0 {
        let fill = Rect::from_min_size(track.min, Vec2::new(fill_w.max(4.0), track.height()));
        painter.rect_filled(fill, Tokens::pill(), t.accent);
    }
    // Apple-style knob: white disc with soft shadow, grows slightly on hover/drag.
    let active = enabled && (resp.hovered() || resp.dragged());
    let grow = ui
        .ctx()
        .animate_bool_with_time(egui::Id::unique(("slider.grow", id)), active, 0.12);
    let knob_x = track.min.x + fill_w;
    let knob = Pos2::new(knob_x, track_y);
    let kr = 8.0 + 1.2 * grow;
    painter.add(
        egui::Shadow {
            offset: [0, 1],
            blur: 5,
            spread: 0,
            color: with_alpha(Color32::BLACK, 0.28),
        }
        .as_shape(
            Rect::from_center_size(knob, Vec2::splat(kr * 2.0)),
            Tokens::pill(),
        ),
    );
    painter.circle_filled(knob, kr, Color32::WHITE);
    painter.circle_stroke(knob, kr, Stroke::new(1.0, with_alpha(t.text_primary, 0.12)));
    if enabled && (resp.clicked() || resp.dragged()) {
        if let Some(pos) = ui.ctx().pointer_interact_pos() {
            let ratio = ((pos.x - track.min.x) / track.width().max(1.0)).clamp(0.0, 1.0);
            let raw = (min as f32 + ratio * span).round() as i64;
            return Some(raw.clamp(min, max));
        }
    }
    None
}

/// Dropdown trigger visual (open/close is drawn as a floating glass popup by
/// `ui.rs`). Returns the trigger response.
#[allow(clippy::too_many_arguments)]
pub fn dropdown_trigger(
    ui: &Ui,
    painter: &Painter,
    t: &Tokens,
    hits: &mut HitMap,
    id: &str,
    rect: Rect,
    text: &str,
    tooltip: Option<&str>,
    enabled: bool,
    open: bool,
) -> Response {
    let resp = hit(ui, id, rect, hits, text, tooltip, enabled);
    let border = if open {
        Stroke::new(1.2, t.accent)
    } else if resp.hovered() && enabled {
        Stroke::new(1.0, t.accent)
    } else {
        Stroke::new(1.0, t.input_stroke)
    };
    let fill = if resp.hovered() && enabled {
        t.accent_soft
    } else {
        t.input_fill
    };
    painter.rect_filled(rect, t.input(), fill);
    painter.rect_stroke(rect, t.input(), border, StrokeKind::Inside);
    let ctx = ui.ctx();
    let label = fit_text(ctx, text, 12.0, rect.width() - 36.0);
    painter.text(
        Pos2::new(rect.min.x + 12.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font(12.0),
        if enabled {
            t.text_primary
        } else {
            t.text_muted
        },
    );
    // Chevron (points down when closed, up when open).
    let cx = rect.max.x - 14.0;
    let cy = rect.center().y;
    let stroke = Stroke::new(1.5, t.text_secondary);
    if open {
        painter.line_segment(
            [Pos2::new(cx - 4.0, cy + 2.0), Pos2::new(cx, cy - 2.0)],
            stroke,
        );
        painter.line_segment(
            [Pos2::new(cx, cy - 2.0), Pos2::new(cx + 4.0, cy + 2.0)],
            stroke,
        );
    } else {
        painter.line_segment(
            [Pos2::new(cx - 4.0, cy - 2.0), Pos2::new(cx, cy + 2.0)],
            stroke,
        );
        painter.line_segment(
            [Pos2::new(cx, cy + 2.0), Pos2::new(cx + 4.0, cy - 2.0)],
            stroke,
        );
    }
    resp
}

/// Simple painted icons (sun / moon / folder / plus / trash / chevron / check /
/// alert / book) — no dependency on emoji fonts.
pub fn draw_icon(painter: &Painter, icon: Icon, center: Pos2, size: f32, color: Color32) {
    let s = size;
    let stroke = Stroke::new((s * 0.11).max(1.3), color);
    match icon {
        Icon::Plus => {
            painter.line_segment(
                [
                    center + Vec2::new(-s * 0.32, 0.0),
                    center + Vec2::new(s * 0.32, 0.0),
                ],
                Stroke::new((s * 0.14).max(1.6), color),
            );
            painter.line_segment(
                [
                    center + Vec2::new(0.0, -s * 0.32),
                    center + Vec2::new(0.0, s * 0.32),
                ],
                Stroke::new((s * 0.14).max(1.6), color),
            );
        }
        Icon::Sun => {
            painter.circle_stroke(center, s * 0.20, stroke);
            for i in 0..8 {
                let a = std::f32::consts::TAU * i as f32 / 8.0;
                let d = Vec2::new(a.cos(), a.sin());
                painter.line_segment([center + d * (s * 0.32), center + d * (s * 0.44)], stroke);
            }
        }
        Icon::Moon => {
            // Crescent outline: outer arc (left) + inner arc (right), stroked.
            let r = s * 0.34;
            let c = center + Vec2::new(-s * 0.04, 0.0);
            let mut pts: Vec<Pos2> = Vec::new();
            for i in 0..=14 {
                let a = (55.0_f32 + (305.0 - 55.0) * i as f32 / 14.0).to_radians();
                pts.push(c + Vec2::new(a.cos() * r, a.sin() * r));
            }
            let cc = c + Vec2::new(s * 0.20, -s * 0.02);
            for i in 0..=14 {
                let a = (125.0_f32 + (235.0 - 125.0) * i as f32 / 14.0).to_radians();
                pts.push(cc + Vec2::new(a.cos() * r * 0.80, a.sin() * r * 0.80));
            }
            for w in pts.windows(2) {
                painter.line_segment([w[0], w[1]], stroke);
            }
        }
        Icon::Folder => {
            let w = s * 0.86;
            let h = s * 0.60;
            let r = Rect::from_center_size(center + Vec2::new(0.0, s * 0.04), Vec2::new(w, h));
            painter.rect_stroke(
                r,
                CornerRadius::same((s * 0.14) as u8),
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment(
                [
                    center + Vec2::new(-w * 0.42, -h * 0.5 + s * 0.02),
                    center + Vec2::new(-w * 0.12, -h * 0.5 - s * 0.12),
                ],
                stroke,
            );
        }
        Icon::Trash => {
            let w = s * 0.56;
            let h = s * 0.68;
            painter.line_segment(
                [
                    center + Vec2::new(-w * 0.7, -h * 0.42),
                    center + Vec2::new(w * 0.7, -h * 0.42),
                ],
                stroke,
            );
            let body =
                Rect::from_center_size(center + Vec2::new(0.0, s * 0.06), Vec2::new(w, h * 0.8));
            painter.rect_stroke(body, CornerRadius::same(2), stroke, StrokeKind::Inside);
            painter.line_segment(
                [
                    center + Vec2::new(-w * 0.2, -h * 0.7),
                    center + Vec2::new(w * 0.2, -h * 0.7),
                ],
                stroke,
            );
        }
        Icon::Check => {
            painter.line_segment(
                [
                    center + Vec2::new(-s * 0.30, 0.0),
                    center + Vec2::new(-s * 0.08, s * 0.22),
                ],
                Stroke::new((s * 0.16).max(1.6), color),
            );
            painter.line_segment(
                [
                    center + Vec2::new(-s * 0.08, s * 0.22),
                    center + Vec2::new(s * 0.32, -s * 0.24),
                ],
                Stroke::new((s * 0.16).max(1.6), color),
            );
        }
        Icon::Alert => {
            let p1 = center + Vec2::new(0.0, -s * 0.36);
            let p2 = center + Vec2::new(s * 0.38, s * 0.30);
            let p3 = center + Vec2::new(-s * 0.38, s * 0.30);
            painter.line_segment([p1, p2], stroke);
            painter.line_segment([p2, p3], stroke);
            painter.line_segment([p3, p1], stroke);
            painter.line_segment(
                [
                    center + Vec2::new(0.0, -s * 0.12),
                    center + Vec2::new(0.0, s * 0.08),
                ],
                stroke,
            );
            painter.circle_filled(center + Vec2::new(0.0, s * 0.20), s * 0.05, color);
        }
        Icon::Book => {
            let w = s * 0.62;
            let h = s * 0.82;
            let r = Rect::from_center_size(center, Vec2::new(w, h));
            painter.rect_stroke(
                r,
                CornerRadius::same((s * 0.12) as u8),
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment(
                [
                    center + Vec2::new(-w * 0.24, -h * 0.16),
                    center + Vec2::new(w * 0.24, -h * 0.16),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    center + Vec2::new(-w * 0.24, h * 0.04),
                    center + Vec2::new(w * 0.14, h * 0.04),
                ],
                stroke,
            );
        }
        Icon::ChevronDown => {
            painter.line_segment(
                [
                    center + Vec2::new(-s * 0.28, -s * 0.12),
                    center + Vec2::new(0.0, s * 0.16),
                ],
                Stroke::new((s * 0.14).max(1.4), color),
            );
            painter.line_segment(
                [
                    center + Vec2::new(0.0, s * 0.16),
                    center + Vec2::new(s * 0.28, -s * 0.12),
                ],
                Stroke::new((s * 0.14).max(1.4), color),
            );
        }
        Icon::ChevronUp => {
            painter.line_segment(
                [
                    center + Vec2::new(-s * 0.28, s * 0.12),
                    center + Vec2::new(0.0, -s * 0.16),
                ],
                Stroke::new((s * 0.14).max(1.4), color),
            );
            painter.line_segment(
                [
                    center + Vec2::new(0.0, -s * 0.16),
                    center + Vec2::new(s * 0.28, s * 0.12),
                ],
                Stroke::new((s * 0.14).max(1.4), color),
            );
        }
        Icon::X => {
            let d = s * 0.26;
            painter.line_segment(
                [center + Vec2::new(-d, -d), center + Vec2::new(d, d)],
                Stroke::new((s * 0.13).max(1.4), color),
            );
            painter.line_segment(
                [center + Vec2::new(d, -d), center + Vec2::new(-d, d)],
                Stroke::new((s * 0.13).max(1.4), color),
            );
        }
        Icon::CircleTarget => {
            painter.circle_stroke(center, s * 0.34, stroke);
            painter.circle_filled(center, s * 0.10, color);
            for i in 0..4 {
                let a = std::f32::consts::FRAC_PI_2 * i as f32;
                let d = Vec2::new(a.cos(), a.sin());
                painter.line_segment([center + d * (s * 0.40), center + d * (s * 0.54)], stroke);
            }
        }
        Icon::Rotate => {
            let r = s * 0.34;
            let mut prev: Option<Pos2> = None;
            for i in 0..=16 {
                let a = (-40.0_f32 + 290.0 * i as f32 / 16.0).to_radians();
                let pt = center + Vec2::new(a.cos() * r, a.sin() * r);
                if let Some(p0) = prev {
                    painter.line_segment([p0, pt], stroke);
                }
                prev = Some(pt);
            }
            // arrow head at the end of the arc (upper right)
            let end = prev.unwrap_or(center);
            painter.line_segment([end, end + Vec2::new(-s * 0.02, -s * 0.24)], stroke);
            painter.line_segment([end, end + Vec2::new(-s * 0.22, -s * 0.02)], stroke);
        }
        Icon::Sliders => {
            for (i, knob_x) in [-0.22_f32, 0.16, -0.04].iter().enumerate() {
                let y = center.y + (i as f32 - 1.0) * s * 0.28;
                painter.line_segment(
                    [
                        Pos2::new(center.x - s * 0.40, y),
                        Pos2::new(center.x + s * 0.40, y),
                    ],
                    Stroke::new((s * 0.09).max(1.2), color),
                );
                painter.circle_filled(Pos2::new(center.x + knob_x * s, y), s * 0.11, color);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Plus,
    Sun,
    Moon,
    Folder,
    Trash,
    Check,
    Alert,
    Book,
    ChevronDown,
    ChevronUp,
    X,
    CircleTarget,
    Rotate,
    Sliders,
}

/// Small circular icon button with glass background.
#[allow(clippy::too_many_arguments)]
pub fn circle_icon_button(
    ui: &Ui,
    painter: &Painter,
    t: &Tokens,
    hits: &mut HitMap,
    id: &str,
    rect: Rect,
    icon: Icon,
    tooltip: Option<&str>,
    enabled: bool,
) -> bool {
    let resp = hit(ui, id, rect, hits, "按钮", tooltip, enabled);
    let hovered = resp.hovered() && enabled;
    painter.rect_filled(
        rect,
        Tokens::pill(),
        if hovered {
            t.accent_soft
        } else {
            t.glass_strong
        },
    );
    painter.rect_stroke(
        rect,
        Tokens::pill(),
        if hovered {
            Stroke::new(1.0, t.accent)
        } else {
            Stroke::new(1.0, t.input_stroke)
        },
        StrokeKind::Inside,
    );
    draw_icon(
        painter,
        icon,
        rect.center(),
        18.0,
        if enabled {
            t.text_secondary
        } else {
            t.text_muted
        },
    );
    resp.clicked() && enabled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_map_records_and_reports_entries() {
        let mut hits = HitMap::default();
        let rect = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(100.0, 40.0));
        hits.record("btn", rect, "测试按钮", Some("提示"), true);
        assert_eq!(hits.len(), 1);
        assert!(hits.contains("btn"));
        assert!(!hits.contains("nope"));
        let e = hits.get("btn").unwrap();
        assert_eq!(e.rect, rect);
        assert_eq!(e.tooltip.as_deref(), Some("提示"));
        assert!(e.enabled);
        assert_eq!(hits.ids(), vec!["btn"]);
        hits.clear();
        assert!(hits.is_empty());
    }

    #[test]
    fn fit_text_truncates_with_ellipsis() {
        let ctx = egui::Context::default();
        let long = "这是一个非常非常长的书名用来测试省略号截断逻辑";
        let out = fit_text(&ctx, long, 12.0, 60.0);
        assert!(out.ends_with('…'), "{out}");
        assert!(text_width(&ctx, &out, 12.0) <= 60.0 + 0.01, "{out}");
        assert!(out.chars().count() < long.chars().count());
        assert_eq!(fit_text(&ctx, "短", 12.0, 200.0), "短");
        assert_eq!(fit_text(&ctx, "abc", 12.0, 0.0), "");
    }
}
