//! Main window layout for nodes 28–30: top bar, overview cards, file table,
//! log panel, single-page inspector and status footer, all painted manually on
//! the Liquid Glass backdrop so the layout can be measured headlessly.
//!
//! Every interactive region is registered in `app.hits` (see `widgets.rs`).

use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, Pos2, Rect, Sense, Stroke, StrokeKind, Ui,
    UiBuilder, Vec2,
};
use serde_json::{json, Value};

use crate::app::{GuiApp, Modal, ModalButton, ModalKind, SizeField, ToolKind};
use crate::theme::{self, ThemeMode, Tokens};
use crate::view::{self, Tone};
use crate::widgets::{self, Icon, PillKind, PillSpec, SegTone};

/// Reference logical window size (node 2 decision).
pub const WIN_W: f32 = 1284.0;
pub const WIN_H: f32 = 944.0;
/// Minimum logical window size.
pub const MIN_W: f32 = 1040.0;
pub const MIN_H: f32 = 700.0;

const PAD_X: f32 = 16.0;
const TOP_Y: f32 = 12.0;
const TOP_H: f32 = 56.0;
const GAP: f32 = 10.0;
const FOOTER_H: f32 = 44.0;
const INSP_W: f32 = 356.0;
const COL_GAP: f32 = 14.0;
const ROW_H: f32 = 52.0;
const TABLE_HEAD_H: f32 = 26.0;
const STATS_H: f32 = 72.0;
const LOG_EXPANDED_H: f32 = 150.0;
const LOG_COLLAPSED_H: f32 = 44.0;
const CARD_GAP: f32 = 10.0;
const TARGET_AUTO_H: f32 = 216.0;
const TARGET_MANUAL_H: f32 = 192.0;
const ROTATE_H: f32 = 92.0;
const RENDER_H: f32 = 154.0;
const OUTPUT_H: f32 = 246.0;
/// Additional output-card height when `out_mode == "custom"` (dir row).
const OUT_CUSTOM_ROW_H: f32 = 58.0;
/// Additional output-card height when `out_mode == "inplace"` (warning callout).
const INPLACE_WARN_H: f32 = 30.0;
/// Novel target card base height (screen W/H, column input + slider, ratio
/// band, calibration buttons, summary line).
const NOVEL_TARGET_H: f32 = 277.0;
/// Extra height of the `版心宽不能大于屏幕宽。` warning row.
const NOVEL_WARN_H: f32 = 18.0;
const MODAL_W: f32 = 480.0;

fn round2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

/// Serializable rectangle (`x, y, w, h` logical points).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub fn of(r: Rect) -> Self {
        Self {
            x: r.min.x,
            y: r.min.y,
            w: r.width(),
            h: r.height(),
        }
    }
    pub fn to_rect(self) -> Rect {
        Rect::from_min_size(Pos2::new(self.x, self.y), Vec2::new(self.w, self.h))
    }
    pub fn right(self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }
    pub fn to_json(self) -> Value {
        json!({"x": round2(self.x), "y": round2(self.y), "w": round2(self.w), "h": round2(self.h)})
    }
}

/// Layout metrics captured during one frame (node 28 acceptance evidence).
#[derive(Debug, Clone, Default)]
pub struct LayoutReport {
    pub screen: RectF,
    pub topbar: RectF,
    pub stats: Option<RectF>,
    pub stat_cards: Vec<RectF>,
    pub list: RectF,
    pub table_head: Option<RectF>,
    pub table_body: Option<RectF>,
    /// Column headers of the file table for the active module (node 29).
    pub table_headers: Vec<String>,
    /// Indices of currently selected rows (node 29).
    pub selected_rows: Vec<usize>,
    pub file_viewport_h: f32,
    pub file_content_h: f32,
    pub row_count: usize,
    pub row_height: f32,
    pub empty: bool,
    pub log: RectF,
    pub log_body: RectF,
    pub log_content_h: f32,
    pub log_expanded: bool,
    pub inspector: RectF,
    pub inspector_cards: Vec<(String, RectF)>,
    pub inspector_content_h: f32,
    pub inspector_viewport_h: f32,
    pub footer: RectF,
    /// Open dropdown popover rect (node 30), if any.
    pub popup: Option<RectF>,
    /// Progress bar rect while busy (node 32), if any.
    pub footer_progress: Option<RectF>,
    /// Modal card rect while a modal is open (node 31/32).
    pub modal: Option<RectF>,
    /// Toast pill rects currently shown (node 32).
    pub toasts: Vec<RectF>,
    pub hit_count: usize,
    pub min_size: bool,
}

impl LayoutReport {
    pub fn to_json(&self) -> Value {
        let cards: Vec<Value> = self
            .inspector_cards
            .iter()
            .map(|(name, r)| json!({"name": name, "rect": r.to_json()}))
            .collect();
        json!({
            "window": {"w": round2(self.screen.w), "h": round2(self.screen.h), "min_size": self.min_size},
            "topbar": self.topbar.to_json(),
            "stats": self.stats.map(|r| r.to_json()),
            "stat_cards": self.stat_cards.iter().map(|r| r.to_json()).collect::<Vec<_>>(),
            "list": self.list.to_json(),
            "table_head": self.table_head.map(|r| r.to_json()),
            "table_body": self.table_body.map(|r| r.to_json()),
            "table_headers": self.table_headers,
            "selected_rows": self.selected_rows,
            "file_table": {
                "rows": self.row_count,
                "row_height": round2(self.row_height),
                "viewport_h": round2(self.file_viewport_h),
                "content_h": round2(self.file_content_h),
                "overflow": round2(self.file_content_h) > round2(self.file_viewport_h),
                "empty_state": self.empty,
            },
            "log": {
                "card": self.log.to_json(),
                "body": self.log_body.to_json(),
                "content_h": round2(self.log_content_h),
                "expanded": self.log_expanded,
            },
            "inspector": {
                "rect": self.inspector.to_json(),
                "cards": cards,
                "viewport_h": round2(self.inspector_viewport_h),
                "content_h": round2(self.inspector_content_h),
                "overflow": round2(self.inspector_content_h) > round2(self.inspector_viewport_h) + 0.5,
            },
            "footer": self.footer.to_json(),
            "popup": self.popup.map(|r| r.to_json()),
            "footer_progress": self.footer_progress.map(|r| r.to_json()),
            "modal": self.modal.map(|r| r.to_json()),
            "toasts": self.toasts.iter().map(|r| r.to_json()).collect::<Vec<_>>(),
            "hit_count": self.hit_count,
        })
    }
}

fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a.clamp(0.0, 1.0) * 255.0) as u8)
}

/// Paint the whole frame for `app` into `ui` and record hits + layout metrics.
pub fn show(app: &mut GuiApp, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let t = app.tokens();
    let screen = ui.max_rect();
    let root_painter = ui.painter().clone();
    theme::paint_backdrop(&root_painter, screen, &t);
    app.hits.clear();

    let mut report = LayoutReport {
        screen: RectF::of(screen),
        row_height: ROW_H,
        min_size: screen.width() < WIN_W - 1.0 || screen.height() < WIN_H - 1.0,
        ..Default::default()
    };

    let topbar = Rect::from_min_size(
        Pos2::new(screen.min.x + PAD_X, screen.min.y + TOP_Y),
        Vec2::new((screen.width() - PAD_X * 2.0).max(10.0), TOP_H),
    );
    let footer = Rect::from_min_size(
        Pos2::new(screen.min.x + PAD_X, screen.max.y - TOP_Y - FOOTER_H),
        Vec2::new((screen.width() - PAD_X * 2.0).max(10.0), FOOTER_H),
    );
    let main_top = topbar.max.y + GAP;
    let main_bottom = (footer.min.y - GAP).max(main_top + 80.0);
    let insp_w = if screen.width() < 1120.0 {
        330.0
    } else {
        INSP_W
    };
    let insp = Rect::from_min_max(
        Pos2::new(screen.max.x - PAD_X - insp_w, main_top),
        Pos2::new(screen.max.x - PAD_X, main_bottom),
    );
    let work_right = (insp.min.x - COL_GAP).max(screen.min.x + PAD_X + 120.0);
    let work = Rect::from_min_max(
        Pos2::new(screen.min.x + PAD_X, main_top),
        Pos2::new(work_right, main_bottom),
    );
    report.topbar = RectF::of(topbar);
    report.inspector = RectF::of(insp);
    report.footer = RectF::of(footer);

    draw_topbar(app, ui, &root_painter, &t, topbar);

    let has_files = !app.files.is_empty();
    let stats_rect = if has_files {
        Some(Rect::from_min_size(
            work.min,
            Vec2::new(work.width(), STATS_H),
        ))
    } else {
        None
    };
    let log_h = if app.log_expanded {
        LOG_EXPANDED_H
    } else {
        LOG_COLLAPSED_H
    };
    let log_rect = Rect::from_min_max(
        Pos2::new(work.min.x, work.max.y - log_h),
        Pos2::new(work.max.x, work.max.y),
    );
    let list_top = work.min.y + if has_files { STATS_H + GAP } else { 0.0 };
    let list_rect = Rect::from_min_max(
        Pos2::new(work.min.x, list_top),
        Pos2::new(work.max.x, (log_rect.min.y - GAP).max(list_top + 80.0)),
    );
    report.stats = stats_rect.map(RectF::of);
    report.log = RectF::of(log_rect);
    report.list = RectF::of(list_rect);

    if let Some(sr) = stats_rect {
        draw_stats(app, &root_painter, &t, sr, &mut report);
    }
    draw_file_list(app, ui, &root_painter, &t, list_rect, &mut report);
    draw_log(app, ui, &t, log_rect, &mut report);
    draw_inspector(app, ui, &t, insp, &mut report);
    draw_footer(app, ui, &root_painter, &t, footer, &mut report);

    if app.drag_hover {
        root_painter.rect_stroke(
            screen.shrink(4.0),
            CornerRadius::same(18),
            Stroke::new(2.0, t.accent),
            StrokeKind::Inside,
        );
        let pill = Rect::from_center_size(
            Pos2::new(screen.center().x, screen.min.y + 100.0),
            Vec2::new(280.0, 40.0),
        );
        root_painter.add(t.shadow.as_shape(pill, Tokens::pill()));
        root_painter.rect_filled(pill, Tokens::pill(), t.accent);
        root_painter.text(
            pill.center(),
            Align2::CENTER_CENTER,
            "松开以添加文件或文件夹",
            widgets::font(13.0),
            t.text_on_accent,
        );
    }

    let popup_rect = draw_dropdown_popovers(app, &ctx, &t);
    let modal_rect = draw_modal(app, &ctx, screen, &t);
    let toast_rects = draw_toasts(app, &ctx, screen, footer, &t);

    dump_hitmap(app, screen, popup_rect, modal_rect);
    report.popup = popup_rect.map(RectF::of);
    report.modal = modal_rect.map(RectF::of);
    report.toasts = toast_rects.iter().map(|r| RectF::of(*r)).collect();
    report.hit_count = app.hits.len();
    app.layout = Some(report);
}

/// QA / automation hook (visible-window smoke tests): when `MRZ_GUI_HITMAP_DUMP`
/// is set to a `.json` path, write the per-frame hit map plus an app-state
/// snapshot whenever it changes, so an external driver can click at exact
/// window coordinates and assert state without OCR. Unset in normal runs.
fn dump_hitmap(app: &GuiApp, screen: Rect, popup: Option<Rect>, modal_rect: Option<Rect>) {
    use std::sync::Mutex;

    static LAST: Mutex<String> = Mutex::new(String::new());
    let Some(path) = std::env::var_os("MRZ_GUI_HITMAP_DUMP") else {
        return;
    };
    if path.is_empty() {
        return;
    }
    let hit_json =
        |r: Rect| serde_json::json!({"x": r.min.x, "y": r.min.y, "w": r.width(), "h": r.height()});
    let hits: Vec<serde_json::Value> = app
        .hits
        .iter()
        .map(|(id, e)| {
            serde_json::json!({
                "id": id,
                "x": e.rect.min.x,
                "y": e.rect.min.y,
                "w": e.rect.width(),
                "h": e.rect.height(),
                "label": e.label,
                "tooltip": e.tooltip,
                "enabled": e.enabled,
            })
        })
        .collect();
    let logs: Vec<serde_json::Value> = app
        .logs
        .iter()
        .rev()
        .take(40)
        .rev()
        .map(|l| serde_json::json!({"time": l.time, "level": l.level, "msg": l.msg}))
        .collect();
    let fm = app.footer_model();
    let modal = app.modal.as_ref().map(|m| {
        let kind = match m.kind {
            ModalKind::Info => "info",
            ModalKind::ConfirmClear => "confirm_clear",
            ModalKind::ConfirmInplace => "confirm_inplace",
            ModalKind::Calibre { .. } => "calibre",
            ModalKind::Env => "env",
        };
        serde_json::json!({
            "title": m.title,
            "kind": kind,
            "body": m.body,
            "actions": m.actions.iter().map(|a| serde_json::json!({
                "label": a.label, "value": a.value,
                "kind": match a.kind { ModalButton::Primary => "primary", ModalButton::Ghost => "ghost", ModalButton::Danger => "danger" },
            })).collect::<Vec<_>>(),
            "env_rows": m.env_rows.iter().map(|r| serde_json::json!({
                "name": r.name, "ok": r.ok, "path": r.path,
            })).collect::<Vec<_>>(),
        })
    });
    let doc = serde_json::json!({
        "screen": {"x": screen.min.x, "y": screen.min.y, "w": screen.width(), "h": screen.height()},
        "popup": popup.map(hit_json),
        "modal_rect": modal_rect.map(hit_json),
        "theme": match app.theme {
            crate::theme::ThemeMode::Light => "light",
            crate::theme::ThemeMode::Dark => "dark",
        },
        "module": app.config_state.config.module,
        "config": app.config_state.config,
        "files": app.files,
        "infos": app.infos,
        "selected": app.selected,
        "scanning": app.scanning,
        "busy": app.busy,
        "phase": app.phase,
        "stopping": app.stopping,
        "last_apply": app.last_apply,
        "progress": app.progress.map(|(i, n)| [i, n]),
        "sub_progress": app.sub_progress.map(|(a, b)| [a, b]),
        "open_dropdown": app.open_dropdown,
        "size_edit": app.size_edit.as_ref().map(|(f, b)| [f.dump_name(), b.as_str()]),
        "out_edit": app.out_edit,
        "drag_hover": app.drag_hover,
        "last_done": app.last_done.as_ref().map(|d| serde_json::json!({
            "done": d.done, "skipped": d.skipped, "failed": d.failed,
            "stopped": d.stopped, "open_dir": d.open_dir,
        })),
        "footer": {
            "text": fm.text,
            "frac": fm.frac,
            "sub_text": fm.sub_text,
            "busy": fm.busy,
            "running": fm.running,
        },
        "calib_result": app.calib_result.as_ref().map(|c| serde_json::json!({
            "head": c.head, "warn": c.warn, "reason": c.reason,
        })),
        "novel_rescan_pending": app.novel_rescan_deadline.is_some(),
        "modal": modal,
        "toasts": app.toasts.iter().map(|t| serde_json::json!({"message": t.message, "level": t.level})).collect::<Vec<_>>(),
        "logs": logs,
        "hits": hits,
    });
    let Ok(text) = serde_json::to_string(&doc) else {
        return;
    };
    let mut last = match LAST.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    if *last == text {
        return;
    }
    let path = std::path::PathBuf::from(path);
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, &text).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
    *last = text;
}

// ---------------------------------------------------------------------------
// Top bar
// ---------------------------------------------------------------------------

fn draw_topbar(app: &mut GuiApp, ui: &Ui, painter: &egui::Painter, t: &Tokens, topbar: Rect) {
    let ctx = ui.ctx().clone();
    let pill = CornerRadius::same(28);
    painter.add(t.shadow.as_shape(topbar, pill));
    painter.rect_filled(topbar, pill, t.glass_strong);
    painter.rect_stroke(
        topbar,
        pill,
        Stroke::new(1.0, t.glass_stroke),
        StrokeKind::Inside,
    );

    let cy = topbar.center().y;
    let btn_h = 36.0;

    // ---- right cluster (anchored to the right edge) ----
    let mut x = topbar.max.x - 10.0;
    let add_rect = Rect::from_min_size(
        Pos2::new(x - 112.0, cy - btn_h / 2.0),
        Vec2::new(112.0, btn_h),
    );
    x = add_rect.min.x - 8.0;
    let folder_rect = Rect::from_min_size(Pos2::new(x - 108.0, cy - 17.0), Vec2::new(108.0, 34.0));
    x = folder_rect.min.x - 8.0;
    let selected_count = app.selected_count();
    let remove_rect = if selected_count > 0 && !app.files.is_empty() {
        let r = Rect::from_min_size(Pos2::new(x - 112.0, cy - 17.0), Vec2::new(112.0, 34.0));
        x = r.min.x - 8.0;
        Some(r)
    } else {
        None
    };
    let clear_rect = if !app.files.is_empty() {
        let r = Rect::from_min_size(Pos2::new(x - 62.0, cy - 17.0), Vec2::new(62.0, 34.0));
        x = r.min.x - 8.0;
        Some(r)
    } else {
        None
    };
    let theme_rect = Rect::from_center_size(Pos2::new(x - 18.0, cy), Vec2::new(36.0, 36.0));
    x = theme_rect.min.x - 8.0;
    // Centre mode switch + env pill. The pill collapses to dots when the
    // right cluster is crowded; if even that would touch the centred switch
    // (e.g. 移除所选 + 清空 at the minimum window width), the pill docks to the
    // right cluster and the switch slides left of it.
    let full_env_w = 172.0;
    let compact_env_w = 46.0;
    let centered_seg =
        Rect::from_center_size(Pos2::new(topbar.center().x, cy), Vec2::new(176.0, 40.0));
    let (seg_rect, env_rect, compact_env) =
        if topbar.width() >= 1150.0 && x - full_env_w >= centered_seg.max.x + 8.0 {
            (
                centered_seg,
                Some(Rect::from_min_size(
                    Pos2::new(x - full_env_w, cy - 16.0),
                    Vec2::new(full_env_w, 32.0),
                )),
                false,
            )
        } else if x - compact_env_w >= centered_seg.max.x + 8.0 {
            (
                centered_seg,
                Some(Rect::from_min_size(
                    Pos2::new(x - compact_env_w, cy - 16.0),
                    Vec2::new(compact_env_w, 32.0),
                )),
                true,
            )
        } else if x - 230.0 >= topbar.min.x + 250.0 {
            let env_r = Rect::from_min_size(
                Pos2::new(x - compact_env_w, cy - 16.0),
                Vec2::new(compact_env_w, 32.0),
            );
            let seg_r = Rect::from_min_max(
                Pos2::new(env_r.min.x - 8.0 - 176.0, cy - 20.0),
                Pos2::new(env_r.min.x - 8.0, cy + 20.0),
            );
            (seg_r, Some(env_r), true)
        } else {
            (centered_seg, None, true)
        };

    // ---- left brand block ----
    let mark = Rect::from_min_size(
        Pos2::new(topbar.min.x + 12.0, cy - 18.0),
        Vec2::new(36.0, 36.0),
    );
    painter.add(t.shadow.as_shape(mark, CornerRadius::same(12)));
    painter.rect_filled(mark, CornerRadius::same(12), t.accent);
    widgets::draw_icon(painter, Icon::Book, mark.center(), 20.0, Color32::WHITE);

    let title_x = mark.max.x + 10.0;
    painter.text(
        Pos2::new(title_x, cy - 9.0),
        Align2::LEFT_CENTER,
        "文件库",
        widgets::bold(20.0),
        t.text_primary,
    );
    let title_w = widgets::text_width(&ctx, "文件库", 20.0);
    let ver_text = format!("v{}", mrz_core::APP_VERSION);
    let ver_w = widgets::text_width(&ctx, &ver_text, 10.0) + 14.0;
    let ver_rect = Rect::from_min_size(
        Pos2::new(title_x + title_w + 8.0, cy - 17.0),
        Vec2::new(ver_w, 18.0),
    );
    painter.rect_filled(ver_rect, Tokens::pill(), t.accent_soft);
    painter.text(
        ver_rect.center(),
        Align2::CENTER_CENTER,
        &ver_text,
        widgets::font(10.0),
        t.accent,
    );

    // ---- subtitle (truncated to the space between brand block and mode switch) ----
    let stats = view::compute_stats(
        &app.files,
        &app.infos,
        &app.config_state.config.module,
        app.tool_env.calibre.is_empty(),
    );
    let subtitle = view::toolbar_subtitle(
        &stats,
        !app.files.is_empty(),
        &app.config_state.config.module,
    );
    let sub_max = (seg_rect.min.x - 12.0 - title_x).max(60.0);
    let sub_fit = widgets::fit_text(&ctx, &subtitle, 11.5, sub_max);
    let sub_resp = ui.interact(
        Rect::from_min_size(Pos2::new(title_x, cy + 4.0), Vec2::new(sub_max, 18.0)),
        egui::Id::unique(("mrz-gui", "tb.subtitle")),
        Sense::hover(),
    );
    let sub_resp = sub_resp.on_hover_text(subtitle.as_str());
    let _ = sub_resp;
    painter.text(
        Pos2::new(title_x, cy + 12.0),
        Align2::LEFT_CENTER,
        sub_fit,
        widgets::font(11.5),
        t.text_secondary,
    );

    // ---- buttons ----
    if let Some(rr) = remove_rect {
        let label = format!("移除所选 ({selected_count})");
        let clicked_remove = widgets::pill_button(
            ui,
            painter,
            t,
            &mut app.hits,
            rr,
            PillSpec {
                id: "btn.remove_selected",
                label: &label,
                kind: PillKind::Danger,
                enabled: true,
                tooltip: Some("移除选中的文件（只清出列表，不删除磁盘文件；Delete 键等效）"),
            },
        );
        if clicked_remove {
            app.remove_selected();
        }
    }
    let clicked_add = widgets::pill_button(
        ui,
        painter,
        t,
        &mut app.hits,
        add_rect,
        PillSpec {
            id: "btn.add_files",
            label: "＋ 添加文件",
            kind: PillKind::Primary,
            enabled: true,
            tooltip: Some("添加电子书文件（Ctrl+O）"),
        },
    );
    if clicked_add {
        app.on_add_files();
    }
    let clicked_folder = widgets::pill_button(
        ui,
        painter,
        t,
        &mut app.hits,
        folder_rect,
        PillSpec {
            id: "btn.add_folder",
            label: "添加文件夹",
            kind: PillKind::Ghost,
            enabled: true,
            tooltip: Some("添加文件夹（Ctrl+Shift+O；含子目录由输出面板的开关控制）"),
        },
    );
    if clicked_folder {
        app.on_add_folder();
    }
    if let Some(cr) = clear_rect {
        let clicked_clear = widgets::pill_button(
            ui,
            painter,
            t,
            &mut app.hits,
            cr,
            PillSpec {
                id: "btn.clear",
                label: "清空",
                kind: PillKind::Danger,
                enabled: true,
                tooltip: Some("清空列表（不删除磁盘文件）"),
            },
        );
        if clicked_clear {
            app.clear_all();
        }
    }

    let theme_icon = match app.theme {
        ThemeMode::Light => Icon::Moon,
        ThemeMode::Dark => Icon::Sun,
    };
    if widgets::circle_icon_button(
        ui,
        painter,
        t,
        &mut app.hits,
        "btn.theme",
        theme_rect,
        theme_icon,
        Some("切换浅色 / 深色"),
        true,
    ) {
        app.toggle_theme(&ctx);
    }

    // Environment pill (hidden entirely only if even the compact dots would
    // collide with the centre mode switch).
    if let Some(env_rect) = env_rect {
        let env_resp = widgets::hit(
            ui,
            "btn.env",
            env_rect,
            &mut app.hits,
            "外部工具",
            Some("外部工具：Calibre / PDFium（点击查看状态与重新检测）"),
            true,
        );
        let env_bg = if env_resp.hovered() {
            t.accent_soft
        } else {
            t.input_fill
        };
        if env_resp.clicked() {
            app.open_env_modal();
        }
        widgets::glass_tile(painter, env_rect, t, env_bg, Tokens::pill());
        let ok_cal = !app.tool_env.calibre.is_empty();
        let ok_pdf = app.tool_env.pdf;
        if compact_env {
            for (i, ok) in [ok_cal, ok_pdf].into_iter().enumerate() {
                painter.circle_filled(
                    Pos2::new(env_rect.center().x - 10.0 + i as f32 * 10.0, cy),
                    3.0,
                    if ok { t.success } else { t.warning },
                );
            }
        } else {
            for (i, ok) in [ok_cal, ok_pdf].into_iter().enumerate() {
                painter.circle_filled(
                    Pos2::new(env_rect.min.x + 14.0 + i as f32 * 8.0, cy),
                    3.0,
                    if ok { t.success } else { t.warning },
                );
            }
            let env_text = widgets::fit_text(&ctx, "Calibre · PDF", 11.5, env_rect.width() - 50.0);
            painter.text(
                Pos2::new(env_rect.min.x + 42.0, cy),
                Align2::LEFT_CENTER,
                env_text,
                widgets::font(11.5),
                t.text_secondary,
            );
        }
    }

    // Mode switch (functional: switches module and triggers a rescan).
    let active = if app.config_state.config.module == "novel" {
        1
    } else {
        0
    };
    if let Some(idx) = widgets::segmented(
        ui,
        painter,
        t,
        &mut app.hits,
        "mode",
        seg_rect,
        &[("comic", "漫画"), ("novel", "轻小说")],
        active,
        true,
        SegTone::Glass,
    ) {
        let module = if idx == 1 { "novel" } else { "comic" };
        app.set_module(module);
    }
}

// ---------------------------------------------------------------------------
// Overview cards
// ---------------------------------------------------------------------------

fn draw_stats(
    app: &GuiApp,
    painter: &egui::Painter,
    t: &Tokens,
    area: Rect,
    report: &mut LayoutReport,
) {
    let module = app.config_state.config.module.as_str();
    let st = view::compute_stats(
        &app.files,
        &app.infos,
        module,
        app.tool_env.calibre.is_empty(),
    );
    let gap = 10.0;
    let w = (area.width() - gap * 2.0) / 3.0;
    let cards: [(Icon, Tone, String, &str); 3] = [
        (Icon::Book, Tone::Accent, st.total.to_string(), "本书总计"),
        (Icon::Alert, Tone::Warning, st.need.to_string(), "本需处理"),
        (
            Icon::Check,
            Tone::Success,
            st.ok.to_string(),
            if module == "novel" {
                "本已适配"
            } else {
                "本已点对点"
            },
        ),
    ];
    for (i, (icon, tone, num, label)) in cards.iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(area.min.x + i as f32 * (w + gap), area.min.y),
            Vec2::new(w, area.height()),
        );
        widgets::glass_card(painter, r, t, false);
        let ico_c = Pos2::new(r.min.x + 34.0, r.center().y);
        painter.circle_filled(ico_c, 17.0, widgets::tone_bg(t, *tone));
        widgets::draw_icon(painter, *icon, ico_c, 17.0, widgets::tone_fg(t, *tone));
        painter.text(
            Pos2::new(r.min.x + 62.0, r.center().y - 9.0),
            Align2::LEFT_CENTER,
            num,
            widgets::bold(23.0),
            t.text_primary,
        );
        painter.text(
            Pos2::new(r.min.x + 62.0, r.center().y + 13.0),
            Align2::LEFT_CENTER,
            *label,
            widgets::font(11.5),
            t.text_secondary,
        );
        report.stat_cards.push(RectF::of(r));
    }
}

// ---------------------------------------------------------------------------
// File table / empty state
// ---------------------------------------------------------------------------

struct Col {
    key: &'static str,
    x: f32,
    w: f32,
}

struct TableCols {
    file_x: f32,
    file_w: f32,
    cols: Vec<Col>,
    status_x: f32,
    status_w: f32,
    remove_x: f32,
    inner_l: f32,
    inner_r: f32,
}

fn table_cols(list: Rect, module: &str) -> TableCols {
    let inner_l = list.min.x + 16.0;
    let inner_r = list.max.x - 16.0;
    let w_remove = 24.0;
    let w_status = if module == "novel" { 110.0 } else { 92.0 };
    let gap = 8.0;
    let remove_x = inner_r - w_remove;
    let status_x = remove_x - 6.0 - w_status;
    // Right-to-left widths per key (must match `cells` order reversed).
    let specs: &[(&'static str, f32)] = if module == "novel" {
        &[
            ("未识别", 58.0),
            ("混排页", 58.0),
            ("插图页", 58.0),
            ("体积", 66.0),
            ("格式", 56.0),
        ]
    } else {
        &[
            ("高度", 86.0),
            ("图片", 58.0),
            ("体积", 66.0),
            ("格式", 56.0),
        ]
    };
    let mut right = status_x - gap;
    let mut placed: Vec<Col> = Vec::new();
    for (key, w) in specs {
        let x = right - w;
        placed.push(Col { key, x, w: *w });
        right = x - gap;
    }
    let file_x = inner_l;
    let file_w = (right + gap - 6.0 - file_x).max(80.0);
    // Logical order: 格式, 体积, 图片/插图页, 高度/混排页, 未识别
    placed.reverse();
    TableCols {
        file_x,
        file_w,
        cols: placed,
        status_x,
        status_w: w_status,
        remove_x,
        inner_l,
        inner_r,
    }
}

fn draw_file_list(
    app: &mut GuiApp,
    ui: &mut Ui,
    painter: &egui::Painter,
    t: &Tokens,
    list: Rect,
    report: &mut LayoutReport,
) {
    let ctx = ui.ctx().clone();
    widgets::glass_card(painter, list, t, false);

    if app.files.is_empty() {
        report.empty = true;
        report.row_count = 0;
        draw_empty_state(app, ui, painter, t, list);
        return;
    }

    let module = app.config_state.config.module.clone();
    let cols = table_cols(list, &module);
    let head_rect = Rect::from_min_size(
        Pos2::new(cols.inner_l, list.min.y + 10.0),
        Vec2::new(cols.inner_r - cols.inner_l, TABLE_HEAD_H),
    );
    report.table_head = Some(RectF::of(head_rect));

    // Headers
    let head_y = head_rect.center().y;
    painter.text(
        Pos2::new(cols.file_x, head_y),
        Align2::LEFT_CENTER,
        "文件",
        widgets::font(11.0),
        t.text_muted,
    );
    for col in &cols.cols {
        painter.text(
            Pos2::new(col.x + 4.0, head_y),
            Align2::LEFT_CENTER,
            col.key,
            widgets::font(11.0),
            t.text_muted,
        );
    }
    painter.text(
        Pos2::new(cols.status_x + 4.0, head_y),
        Align2::LEFT_CENTER,
        "状态",
        widgets::font(11.0),
        t.text_muted,
    );
    painter.line_segment(
        [
            Pos2::new(cols.inner_l, head_rect.max.y + 2.0),
            Pos2::new(cols.inner_r, head_rect.max.y + 2.0),
        ],
        Stroke::new(1.0, t.divider),
    );

    let body_rect = Rect::from_min_max(
        Pos2::new(cols.inner_l, head_rect.max.y + 6.0),
        Pos2::new(cols.inner_r, list.max.y - 10.0),
    );
    report.table_body = Some(RectF::of(body_rect));
    report.file_viewport_h = body_rect.height();
    report.table_headers = view::column_headers(&module)
        .into_iter()
        .map(str::to_owned)
        .collect();
    report.selected_rows = app
        .files
        .iter()
        .enumerate()
        .filter(|(_, p)| app.selected.contains(*p))
        .map(|(i, _)| i)
        .collect();

    let no_cal = app.tool_env.calibre.is_empty();
    let scanning = app.scanning;
    let rows: Vec<(String, view::RowModel, bool)> = app
        .files
        .iter()
        .map(|p| {
            (
                p.clone(),
                view::row_model(p, app.infos.get(p), &module, no_cal, scanning),
                app.selected.contains(p),
            )
        })
        .collect();
    let rows_h = rows.len() as f32 * ROW_H;
    report.file_content_h = rows_h;
    report.row_count = rows.len();

    enum RowAction {
        Click {
            path: String,
            ctrl: bool,
            shift: bool,
        },
        RemoveOne(String),
    }
    let mods = ui.ctx().input(|i| i.modifiers);
    let ctrl_held = mods.ctrl || mods.command;
    let shift_held = mods.shift;
    let mut actions: Vec<RowAction> = Vec::new();
    let hits = &mut app.hits;
    ui.scope_builder(UiBuilder::new().max_rect(body_rect), |ui| {
        egui::ScrollArea::vertical()
            .id_salt("mrz_file_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let (content, _) = ui.allocate_exact_size(
                    Vec2::new(body_rect.width().max(10.0), rows_h.max(1.0)),
                    Sense::hover(),
                );
                let origin = content.min;
                let p = ui.painter().clone();
                for (i, (path, row, selected)) in rows.iter().enumerate() {
                    let y = origin.y + i as f32 * ROW_H;
                    let row_rect = Rect::from_min_size(
                        Pos2::new(cols.inner_l - 8.0, y),
                        Vec2::new(cols.inner_r - cols.inner_l + 16.0, ROW_H),
                    );
                    let resp = ui
                        .interact(
                            row_rect,
                            egui::Id::unique(("mrz-gui", format!("row.{i}"))),
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(path.as_str());
                    hits.record(
                        format!("row.{i}"),
                        row_rect,
                        row.name.as_str(),
                        Some(path.as_str()),
                        true,
                    );
                    if resp.clicked() {
                        actions.push(RowAction::Click {
                            path: path.clone(),
                            ctrl: ctrl_held,
                            shift: shift_held,
                        });
                    }
                    if *selected {
                        p.rect_filled(row_rect, CornerRadius::same(12), t.selection);
                        p.rect_stroke(
                            row_rect,
                            CornerRadius::same(12),
                            Stroke::new(1.0, alpha(t.accent, 0.45)),
                            StrokeKind::Inside,
                        );
                    } else if resp.hovered() {
                        p.rect_filled(
                            row_rect,
                            CornerRadius::same(12),
                            alpha(t.text_primary, 0.04),
                        );
                    }

                    // badge
                    let badge = Rect::from_min_size(
                        Pos2::new(cols.inner_l, y + (ROW_H - 34.0) / 2.0),
                        Vec2::new(34.0, 34.0),
                    );
                    p.rect_filled(
                        badge,
                        CornerRadius::same(9),
                        widgets::tone_bg(t, row.fmt.tone),
                    );
                    let badge_text = widgets::fit_text(&ctx, &row.fmt.badge, 8.5, 30.0);
                    p.text(
                        badge.center(),
                        Align2::CENTER_CENTER,
                        badge_text,
                        widgets::font(8.5),
                        widgets::tone_fg(t, row.fmt.tone),
                    );

                    // name + dir
                    let nx = cols.inner_l + 44.0;
                    let name_w = cols.file_w - 48.0;
                    let name = widgets::fit_text(&ctx, &row.name, 13.0, name_w);
                    p.text(
                        Pos2::new(nx, y + ROW_H / 2.0 - 8.0),
                        Align2::LEFT_CENTER,
                        name,
                        widgets::font(13.0),
                        t.text_primary,
                    );
                    let dir = widgets::fit_text(&ctx, &row.dir, 10.5, name_w);
                    p.text(
                        Pos2::new(nx, y + ROW_H / 2.0 + 10.0),
                        Align2::LEFT_CENTER,
                        dir,
                        widgets::font(10.5),
                        t.text_muted,
                    );

                    // data cells
                    for (ci, col) in cols.cols.iter().enumerate() {
                        let cell = row.cells.get(ci).map(String::as_str).unwrap_or("—");
                        if col.key == "高度" && row.height_range.is_some() {
                            p.text(
                                Pos2::new(col.x + 4.0, y + ROW_H / 2.0 - 8.0),
                                Align2::LEFT_CENTER,
                                cell,
                                widgets::font(12.5),
                                t.text_primary,
                            );
                            p.text(
                                Pos2::new(col.x + 4.0, y + ROW_H / 2.0 + 9.0),
                                Align2::LEFT_CENTER,
                                row.height_range.as_deref().unwrap_or(""),
                                widgets::font(10.0),
                                t.text_muted,
                            );
                        } else {
                            let color = if cell == "—" {
                                t.text_muted
                            } else {
                                t.text_primary
                            };
                            let shown = widgets::fit_text(&ctx, cell, 12.5, col.w - 6.0);
                            p.text(
                                Pos2::new(col.x + 4.0, y + ROW_H / 2.0),
                                Align2::LEFT_CENTER,
                                shown,
                                widgets::font(12.5),
                                color,
                            );
                        }
                    }

                    // status badge
                    let bw = widgets::badge_width(&ctx, &row.status.text, row.status.dot)
                        .min(cols.status_w - 4.0);
                    let brect = Rect::from_min_size(
                        Pos2::new(cols.status_x + 2.0, y + (ROW_H - 22.0) / 2.0),
                        Vec2::new(bw, 22.0),
                    );
                    widgets::badge(
                        &p,
                        brect,
                        t,
                        &row.status.text,
                        row.status.tone,
                        row.status.dot,
                    );

                    // remove button (wired in node 29)
                    let rm = Rect::from_center_size(
                        Pos2::new(cols.remove_x + 12.0, y + ROW_H / 2.0),
                        Vec2::new(24.0, 24.0),
                    );
                    let rm_resp = ui
                        .interact(
                            rm,
                            egui::Id::unique(("mrz-gui", format!("row.{i}.remove"))),
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("从列表移除");
                    hits.record(
                        format!("row.{i}.remove"),
                        rm,
                        "移除",
                        Some("从列表移除"),
                        true,
                    );
                    if rm_resp.clicked() {
                        actions.push(RowAction::RemoveOne(path.clone()));
                    }
                    let rm_color = if rm_resp.hovered() {
                        t.danger
                    } else {
                        t.text_muted
                    };
                    widgets::draw_icon(&p, Icon::X, rm.center(), 13.0, rm_color);

                    if i + 1 < rows.len() {
                        p.line_segment(
                            [
                                Pos2::new(cols.inner_l, y + ROW_H),
                                Pos2::new(cols.inner_r, y + ROW_H),
                            ],
                            Stroke::new(1.0, t.divider),
                        );
                    }
                }
            });
    });
    for action in actions {
        match action {
            RowAction::Click { path, ctrl, shift } => app.click_row(&path, ctrl, shift),
            RowAction::RemoveOne(path) => {
                app.remove_files(std::slice::from_ref(&path));
            }
        }
    }
}

fn draw_empty_state(app: &mut GuiApp, ui: &Ui, painter: &egui::Painter, t: &Tokens, list: Rect) {
    let cx = list.center().x;
    let top = list.min.y + (list.height() * 0.5 - 190.0).max(18.0);

    // Simple book illustration.
    let ill = Rect::from_min_size(Pos2::new(cx - 54.0, top), Vec2::new(108.0, 122.0));
    painter.add(t.shadow.as_shape(ill, CornerRadius::same(16)));
    painter.rect_filled(ill, CornerRadius::same(16), t.glass_strong);
    painter.rect_stroke(
        ill,
        CornerRadius::same(16),
        Stroke::new(1.2, t.input_stroke),
        StrokeKind::Inside,
    );
    let pic = Rect::from_min_size(
        Pos2::new(ill.min.x + 12.0, ill.min.y + 12.0),
        Vec2::new(42.0, 54.0),
    );
    painter.rect_filled(pic, CornerRadius::same(6), t.accent_soft);
    painter.rect_stroke(
        pic,
        CornerRadius::same(6),
        Stroke::new(1.0, alpha(t.accent, 0.45)),
        StrokeKind::Inside,
    );
    painter.circle_filled(
        Pos2::new(pic.center().x + 8.0, pic.min.y + 16.0),
        5.0,
        alpha(t.accent, 0.45),
    );
    // little mountain
    painter.line_segment(
        [
            Pos2::new(pic.min.x + 6.0, pic.max.y - 8.0),
            Pos2::new(pic.center().x, pic.center().y + 4.0),
        ],
        Stroke::new(1.6, alpha(t.accent, 0.55)),
    );
    painter.line_segment(
        [
            Pos2::new(pic.center().x, pic.center().y + 4.0),
            Pos2::new(pic.max.x - 6.0, pic.max.y - 8.0),
        ],
        Stroke::new(1.6, alpha(t.accent, 0.55)),
    );
    for (i, w) in [42.0_f32, 34.0, 24.0].iter().enumerate() {
        let line = Rect::from_min_size(
            Pos2::new(ill.min.x + 12.0, ill.min.y + 78.0 + i as f32 * 12.0),
            Vec2::new(*w, 4.0),
        );
        painter.rect_filled(line, CornerRadius::same(2), t.neutral_soft);
    }
    let check_c = Pos2::new(ill.max.x - 6.0, ill.min.y + 6.0);
    painter.circle_filled(check_c, 15.0, t.accent);
    widgets::draw_icon(painter, Icon::Check, check_c, 16.0, Color32::WHITE);

    // Texts.
    painter.text(
        Pos2::new(cx, ill.max.y + 34.0),
        Align2::CENTER_CENTER,
        "从书库开始，给每一页找对像素",
        widgets::bold(19.0),
        t.text_primary,
    );
    for (i, line) in [
        "添加漫画或轻小说，先扫描判断哪些书需要重采样，再一键按你的设备分辨率出片——",
        "阅读器不再自己缩放，字和线条也就不会再糊。",
    ]
    .iter()
    .enumerate()
    {
        painter.text(
            Pos2::new(cx, ill.max.y + 64.0 + i as f32 * 19.0),
            Align2::CENTER_CENTER,
            *line,
            widgets::font(12.0),
            t.text_secondary,
        );
    }

    // Hero actions (wired in node 29).
    let by = ill.max.y + 118.0;
    let b1 = Rect::from_center_size(Pos2::new(cx - 60.0, by), Vec2::new(112.0, 38.0));
    let b2 = Rect::from_center_size(Pos2::new(cx + 60.0, by), Vec2::new(112.0, 38.0));
    let clicked_hero_files = widgets::pill_button(
        ui,
        painter,
        t,
        &mut app.hits,
        b1,
        PillSpec {
            id: "empty.add_files",
            label: "＋ 添加文件",
            kind: PillKind::Primary,
            enabled: true,
            tooltip: Some("添加电子书文件"),
        },
    );
    if clicked_hero_files {
        app.on_add_files();
    }
    let clicked_hero_folder = widgets::pill_button(
        ui,
        painter,
        t,
        &mut app.hits,
        b2,
        PillSpec {
            id: "empty.add_folder",
            label: "添加文件夹",
            kind: PillKind::Ghost,
            enabled: true,
            tooltip: Some("添加文件夹"),
        },
    );
    if clicked_hero_folder {
        app.on_add_folder();
    }

    // Format chips.
    let cy = by + 42.0;
    let chips = ["EPUB", "ZIP / CBZ", "PDF", "MOBI / AZW3"];
    let widths: Vec<f32> = chips
        .iter()
        .map(|c| widgets::text_width(ui.ctx(), c, 10.5) + 18.0)
        .collect();
    let total: f32 = widths.iter().sum::<f32>() + 8.0 * (chips.len() as f32 - 1.0);
    let mut x = cx - total / 2.0;
    for (c, w) in chips.iter().zip(widths.iter()) {
        let r = Rect::from_min_size(Pos2::new(x, cy - 11.0), Vec2::new(*w, 22.0));
        widgets::glass_tile(painter, r, t, Color32::TRANSPARENT, Tokens::pill());
        painter.text(
            r.center(),
            Align2::CENTER_CENTER,
            *c,
            widgets::font(10.5),
            t.text_secondary,
        );
        x += w + 8.0;
    }
    painter.text(
        Pos2::new(cx, cy + 30.0),
        Align2::CENTER_CENTER,
        "也可以把文件或文件夹直接拖进窗口",
        widgets::font(11.0),
        t.text_muted,
    );
}

// ---------------------------------------------------------------------------
// Log panel
// ---------------------------------------------------------------------------

fn log_level_color(t: &Tokens, level: &str) -> Color32 {
    match level {
        "ok" => t.success,
        "warn" => t.warning,
        "err" => t.danger,
        "muted" => t.text_muted,
        _ => t.text_secondary,
    }
}

fn draw_log(app: &mut GuiApp, ui: &mut Ui, t: &Tokens, rect: Rect, report: &mut LayoutReport) {
    let ctx = ui.ctx().clone();
    let painter = ui.painter().clone();
    widgets::glass_card(&painter, rect, t, false);
    report.log_expanded = app.log_expanded;

    let header_cy = rect.min.y + 20.0;
    let live = if app.scanning { t.accent } else { t.success };
    painter.circle_filled(Pos2::new(rect.min.x + 18.0, header_cy), 3.0, live);
    painter.text(
        Pos2::new(rect.min.x + 28.0, header_cy),
        Align2::LEFT_CENTER,
        "运行日志",
        widgets::font(13.0),
        t.text_primary,
    );
    let title_w = widgets::text_width(&ctx, "运行日志", 13.0);
    painter.text(
        Pos2::new(rect.min.x + 34.0 + title_w, header_cy),
        Align2::LEFT_CENTER,
        format!("({})", app.logs.len()),
        widgets::font(10.5),
        t.text_muted,
    );

    let toggle = Rect::from_center_size(
        Pos2::new(rect.max.x - 22.0, header_cy),
        Vec2::new(26.0, 26.0),
    );
    let resp = widgets::hit(
        ui,
        "btn.log_toggle",
        toggle,
        &mut app.hits,
        "折叠 / 展开日志",
        Some("折叠 / 展开日志"),
        true,
    );
    if resp.clicked() {
        app.log_expanded = !app.log_expanded;
    }
    widgets::draw_icon(
        &painter,
        if app.log_expanded {
            Icon::ChevronUp
        } else {
            Icon::ChevronDown
        },
        toggle.center(),
        14.0,
        t.text_secondary,
    );

    let body = Rect::from_min_max(
        Pos2::new(rect.min.x + 14.0, rect.min.y + 38.0),
        Pos2::new(rect.max.x - 14.0, rect.max.y - 8.0),
    );
    report.log_body = RectF::of(body);
    if !app.log_expanded {
        report.log_content_h = 0.0;
        return;
    }

    let line_h = 17.0;
    let n = app.logs.len().max(1) as f32;
    report.log_content_h = n * line_h;
    let logs = app.logs.clone();
    let width = body.width();
    ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
        egui::ScrollArea::vertical()
            .id_salt("mrz_log_scroll")
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                let (content, _) = ui.allocate_exact_size(
                    Vec2::new(width.max(10.0), (n * line_h).max(1.0)),
                    Sense::hover(),
                );
                let origin = content.min;
                let p = ui.painter().clone();
                if logs.is_empty() {
                    p.text(
                        Pos2::new(origin.x, origin.y + line_h / 2.0),
                        Align2::LEFT_CENTER,
                        "运行日志会显示在这里。",
                        widgets::font(11.0),
                        t.text_muted,
                    );
                    return;
                }
                for (i, entry) in logs.iter().enumerate() {
                    let y = origin.y + i as f32 * line_h + line_h / 2.0;
                    p.text(
                        Pos2::new(origin.x, y),
                        Align2::LEFT_CENTER,
                        &entry.time,
                        widgets::font(10.5),
                        t.text_muted,
                    );
                    let msg_max = (width - 60.0).max(20.0);
                    let msg = widgets::fit_text(&ctx, &entry.msg, 11.5, msg_max);
                    p.text(
                        Pos2::new(origin.x + 58.0, y),
                        Align2::LEFT_CENTER,
                        msg,
                        widgets::font(11.5),
                        log_level_color(t, &entry.level),
                    );
                }
            });
    });
}

// ---------------------------------------------------------------------------
// Inspector (right single-page panel)
// ---------------------------------------------------------------------------

fn device_view_of(app: &GuiApp) -> view::DeviceView {
    view::device_view(app.device())
}

fn target_card_height(app: &GuiApp) -> f32 {
    if app.config_state.config.mode == "manual" {
        TARGET_MANUAL_H
    } else {
        let dv = device_view_of(app);
        let note = if dv.note.is_some() { 16.0 } else { 0.0 };
        let uncertain = if dv.uncertain { 20.0 } else { 0.0 };
        TARGET_AUTO_H + note + uncertain
    }
}

fn draw_inspector(
    app: &mut GuiApp,
    ui: &mut Ui,
    t: &Tokens,
    insp: Rect,
    report: &mut LayoutReport,
) {
    report.inspector_viewport_h = insp.height();
    let ctx = ui.ctx().clone();
    let module = app.config_state.config.module.clone();
    let mut cards: Vec<(String, RectF)> = Vec::new();
    let mut content_h = 0.0;
    ui.scope_builder(UiBuilder::new().max_rect(insp), |ui| {
        egui::ScrollArea::vertical()
            .id_salt("mrz_insp_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let width = insp.width().max(100.0);
                let x = insp.min.x;
                let mut y = insp.min.y;
                let target_h = if module == "novel" {
                    novel_card_height(app, &ctx, width)
                } else {
                    target_card_height(app)
                };
                let r = Rect::from_min_size(Pos2::new(x, y), Vec2::new(width, target_h));
                if module == "novel" {
                    draw_novel_target_card(app, ui, t, r);
                } else {
                    draw_target_card(app, ui, t, r);
                }
                cards.push(("target".to_owned(), RectF::of(r)));
                y += target_h + CARD_GAP;

                let r = Rect::from_min_size(Pos2::new(x, y), Vec2::new(width, ROTATE_H));
                draw_rotate_card(app, ui, t, r);
                cards.push(("rotate".to_owned(), RectF::of(r)));
                y += ROTATE_H + CARD_GAP;

                // Studio hides the 渲染 card in novel mode (filter/quality are comic-only).
                if module != "novel" {
                    let r = Rect::from_min_size(Pos2::new(x, y), Vec2::new(width, RENDER_H));
                    draw_render_card(app, ui, t, r);
                    cards.push(("render".to_owned(), RectF::of(r)));
                    y += RENDER_H + CARD_GAP;
                }

                let out_h = output_card_height(app);
                let r = Rect::from_min_size(Pos2::new(x, y), Vec2::new(width, out_h));
                draw_output_card(app, ui, t, r);
                cards.push(("output".to_owned(), RectF::of(r)));
                y += out_h;

                content_h = y - insp.min.y;
                // Reserve the content height so the scroll area measures it.
                let _ = ui.allocate_exact_size(Vec2::new(width, 0.0), Sense::hover());
            });
    });
    report.inspector_cards = cards;
    report.inspector_content_h = content_h;
}

/// Greedy CJK-friendly text wrap using real font measurements.
fn wrap_text(ctx: &egui::Context, text: &str, size: f32, max_w: f32) -> Vec<String> {
    let max_w = max_w.max(20.0);
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut cur = String::new();
        let mut cur_w = 0.0f32;
        for ch in para.chars() {
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            let ch_w = widgets::text_width(ctx, s, size);
            if cur_w + ch_w > max_w && !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
                cur_w = 0.0;
            }
            cur.push(ch);
            cur_w += ch_w;
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// Numeric input box with inline editing (comic manual width/height, novel W/H/col).
#[allow(clippy::too_many_arguments)]
fn draw_num_input(
    app: &mut GuiApp,
    ui: &Ui,
    painter: &egui::Painter,
    ctx: &egui::Context,
    t: &Tokens,
    field: SizeField,
    r: Rect,
    value: i64,
) {
    let resp = widgets::hit(
        ui,
        field.hit_id(),
        r,
        &mut app.hits,
        "数值（点击编辑，Enter 确认）",
        None,
        true,
    );
    if resp.clicked() {
        app.begin_size_edit(field);
    }
    let editing = matches!(&app.size_edit, Some((f, _)) if *f == field);
    let border = if editing {
        Stroke::new(1.4, t.accent)
    } else if resp.hovered() {
        Stroke::new(1.0, t.accent)
    } else {
        Stroke::new(1.0, t.input_stroke)
    };
    painter.rect_filled(r, t.input(), t.input_fill);
    painter.rect_stroke(r, t.input(), border, StrokeKind::Inside);
    let shown = match &app.size_edit {
        Some((f, buf)) if *f == field => buf.clone(),
        _ => value.to_string(),
    };
    let tx = r.min.x + 12.0;
    painter.text(
        Pos2::new(tx, r.center().y),
        Align2::LEFT_CENTER,
        &shown,
        widgets::font(13.0),
        t.text_primary,
    );
    if editing {
        let caret_x = tx + widgets::text_width(ctx, &shown, 13.0) + 1.5;
        painter.line_segment(
            [
                Pos2::new(caret_x, r.center().y - 8.0),
                Pos2::new(caret_x, r.center().y + 8.0),
            ],
            Stroke::new(1.5, t.accent),
        );
    }
    painter.text(
        Pos2::new(r.max.x - 10.0, r.center().y),
        Align2::RIGHT_CENTER,
        "px",
        widgets::font(10.5),
        t.text_muted,
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CalibLineKind {
    Head,
    Normal,
    Warn,
}

fn calib_lines(
    app: &GuiApp,
    ctx: &egui::Context,
    max_w: f32,
) -> Option<Vec<(String, CalibLineKind)>> {
    let cr = app.calib_result.as_ref()?;
    let mut out: Vec<(String, CalibLineKind)> = Vec::new();
    for l in wrap_text(ctx, &cr.head, 11.5, max_w) {
        out.push((l, CalibLineKind::Head));
    }
    if let Some(r) = &cr.reason {
        for l in wrap_text(ctx, r, 11.5, max_w) {
            out.push((l, CalibLineKind::Normal));
        }
    }
    if let Some(w) = &cr.warn {
        for l in wrap_text(ctx, &format!("注意：{w}"), 11.5, max_w) {
            out.push((l, CalibLineKind::Warn));
        }
    }
    Some(out)
}

fn calib_box_height(lines: &[(String, CalibLineKind)]) -> f32 {
    12.0 + lines.len() as f32 * 16.0
}

fn novel_card_height(app: &GuiApp, ctx: &egui::Context, card_w: f32) -> f32 {
    let cfg = &app.config_state.config;
    let nv = view::novel_view(cfg.nv_w, cfg.nv_h, cfg.nv_col, cfg.nv_rot_on, cfg.nv_rot);
    let inner_w = card_w - 28.0;
    let mut h = NOVEL_TARGET_H;
    if nv.warn {
        h += NOVEL_WARN_H;
    }
    if let Some(lines) = calib_lines(app, ctx, (inner_w - 20.0).max(20.0)) {
        h += calib_box_height(&lines) + 8.0;
    }
    h
}

/// Novel inspector card (Studio `cardTargetNovel`: 屏幕与版心).
fn draw_novel_target_card(app: &mut GuiApp, ui: &Ui, t: &Tokens, rect: Rect) {
    let ctx = ui.ctx().clone();
    let painter = ui.painter().clone();
    widgets::glass_card(&painter, rect, t, false);
    section_header(&painter, t, rect, Icon::Book, Tone::Accent, "屏幕与版心");

    let cfg_w = app.config_state.config.nv_w;
    let cfg_h = app.config_state.config.nv_h;
    let cfg_col = app.config_state.config.nv_col;
    let nv = view::novel_view(
        cfg_w,
        cfg_h,
        cfg_col,
        app.config_state.config.nv_rot_on,
        app.config_state.config.nv_rot,
    );
    let inner_l = rect.min.x + 14.0;
    let inner_w = rect.width() - 28.0;
    let mut y = rect.min.y + 42.0;

    // Row 1: 屏幕宽 × 屏幕高
    let half = (inner_w - 10.0) * 0.5;
    field_label(&painter, t, inner_l, y + 4.0, "屏幕宽");
    field_label(&painter, t, inner_l + half + 10.0, y + 4.0, "屏幕高");
    y += 14.0;
    let w_rect = Rect::from_min_size(Pos2::new(inner_l, y), Vec2::new(half, 34.0));
    let h_rect = Rect::from_min_size(Pos2::new(inner_l + half + 10.0, y), Vec2::new(half, 34.0));
    draw_num_input(
        app,
        ui,
        &painter,
        &ctx,
        t,
        SizeField::NvWidth,
        w_rect,
        cfg_w,
    );
    draw_num_input(
        app,
        ui,
        &painter,
        &ctx,
        t,
        SizeField::NvHeight,
        h_rect,
        cfg_h,
    );
    y += 34.0 + 10.0;

    // Row 2: 版心宽 label + chip, then number input + slider
    painter.text(
        Pos2::new(inner_l, y + 9.0),
        Align2::LEFT_CENTER,
        "版心宽",
        widgets::font(11.0),
        t.text_muted,
    );
    let chip_w = widgets::text_width(&ctx, &nv.col_px, 10.5) + 20.0;
    let chip = Rect::from_min_size(
        Pos2::new(inner_l + inner_w - chip_w, y),
        Vec2::new(chip_w, 18.0),
    );
    painter.rect_filled(
        chip,
        CornerRadius::same(9),
        if nv.warn {
            t.warning_soft
        } else {
            t.accent_soft
        },
    );
    painter.text(
        chip.center(),
        Align2::CENTER_CENTER,
        &nv.col_px,
        widgets::font(10.5),
        if nv.warn { t.warning } else { t.accent },
    );
    y += 20.0;
    let col_in = Rect::from_min_size(Pos2::new(inner_l, y), Vec2::new(92.0, 34.0));
    draw_num_input(
        app,
        ui,
        &painter,
        &ctx,
        t,
        SizeField::NvCol,
        col_in,
        cfg_col,
    );
    let max_col = cfg_w.max(200);
    let slider_rect = Rect::from_min_size(
        Pos2::new(col_in.max.x + 8.0, y),
        Vec2::new((inner_w - 100.0).max(40.0), 34.0),
    );
    let slider_val = cfg_col.clamp(200, max_col);
    if let Some(new_col) = widgets::slider(
        ui,
        &painter,
        t,
        &mut app.hits,
        "nv.slider",
        slider_rect,
        slider_val,
        200,
        max_col,
        true,
        Some("拖动调整版心宽（200..屏幕宽）"),
    ) {
        app.set_novel_col_slider(new_col);
    }
    y += 34.0 + 8.0;

    // Row 3: proportional column band (Studio `screen-mock` / `col-band`)
    let track = Rect::from_min_size(Pos2::new(inner_l, y), Vec2::new(inner_w, 24.0));
    widgets::glass_tile(&painter, track, t, t.input_fill, t.tile());
    let band_w = (nv.ratio * track.width()).clamp(4.0, track.width());
    let band = Rect::from_center_size(track.center(), Vec2::new(band_w, 16.0));
    let band_tone = if nv.warn { t.danger } else { t.accent };
    painter.rect_filled(band, t.tile(), alpha(band_tone, 0.18));
    painter.rect_stroke(
        band,
        t.tile(),
        Stroke::new(1.0, alpha(band_tone, 0.55)),
        StrokeKind::Inside,
    );
    let band_label = format!("版心 {cfg_col} px");
    if widgets::text_width(&ctx, &band_label, 10.5) + 12.0 <= band.width() {
        painter.text(
            band.center(),
            Align2::CENTER_CENTER,
            &band_label,
            widgets::font(10.5),
            band_tone,
        );
    }
    y += 24.0 + 6.0;

    // Row 4: ratio text
    painter.text(
        Pos2::new(inner_l, y + 8.0),
        Align2::LEFT_CENTER,
        widgets::fit_text(&ctx, &nv.ratio_text, 11.5, inner_w),
        widgets::font(11.5),
        t.text_secondary,
    );
    y += 18.0;

    // Row 5: warning (only when col > w)
    if nv.warn {
        widgets::draw_icon(
            &painter,
            Icon::Alert,
            Pos2::new(inner_l + 8.0, y + 9.0),
            13.0,
            t.danger,
        );
        painter.text(
            Pos2::new(inner_l + 20.0, y + 9.0),
            Align2::LEFT_CENTER,
            "版心宽不能大于屏幕宽。",
            widgets::font(11.5),
            t.danger,
        );
        y += NOVEL_WARN_H;
    }

    // Row 6: calibration buttons
    let btn_gap = 8.0;
    let bw = (inner_w - btn_gap) * 0.5;
    let gen_rect = Rect::from_min_size(Pos2::new(inner_l, y), Vec2::new(bw, 30.0));
    let shot_rect = Rect::from_min_size(Pos2::new(inner_l + bw + btn_gap, y), Vec2::new(bw, 30.0));
    if widgets::pill_button(
        ui,
        &painter,
        t,
        &mut app.hits,
        gen_rect,
        PillSpec {
            id: "btn.gen_test",
            label: "生成标定测试页",
            kind: PillKind::Ghost,
            enabled: true,
            tooltip: Some("生成《屏幕标定测试.epub》，传到阅读器全屏打开后截图识别屏幕与版心"),
        },
    ) {
        app.on_gen_test_page();
    }
    if widgets::pill_button(
        ui,
        &painter,
        t,
        &mut app.hits,
        shot_rect,
        PillSpec {
            id: "btn.pick_shot",
            label: "从截图识别",
            kind: PillKind::Ghost,
            enabled: true,
            tooltip: Some("选择阅读器全屏显示标定测试页后的截图，自动识别屏幕宽高与版心"),
        },
    ) {
        app.on_pick_shot();
    }
    y += 30.0 + 8.0;

    // Row 7: calibration result box (persists until module switch / recognition)
    if let Some(lines) = calib_lines(app, &ctx, (inner_w - 20.0).max(20.0)) {
        let h = calib_box_height(&lines);
        let box_rect = Rect::from_min_size(Pos2::new(inner_l, y), Vec2::new(inner_w, h));
        let has_warn = lines.iter().any(|(_, k)| *k == CalibLineKind::Warn);
        let tone = if has_warn {
            Tone::Warning
        } else {
            Tone::Accent
        };
        let fg = widgets::tone_fg(t, tone);
        painter.rect_filled(box_rect, t.tile(), alpha(fg, 0.12));
        painter.rect_stroke(
            box_rect,
            t.tile(),
            Stroke::new(1.0, alpha(fg, 0.45)),
            StrokeKind::Inside,
        );
        let mut ly = box_rect.min.y + 14.0;
        for (line, kind) in &lines {
            let color = match kind {
                CalibLineKind::Head => t.text_primary,
                CalibLineKind::Normal => t.text_secondary,
                CalibLineKind::Warn => t.danger,
            };
            painter.text(
                Pos2::new(box_rect.min.x + 10.0, ly),
                Align2::LEFT_CENTER,
                line,
                widgets::font(11.5),
                color,
            );
            ly += 16.0;
        }
        y += h + 8.0;
    }

    // Row 8: summary line + suffix chip
    let suf_w = widgets::text_width(&ctx, &nv.suffix, 10.5) + 16.0;
    painter.text(
        Pos2::new(inner_l, y + 10.0),
        Align2::LEFT_CENTER,
        widgets::fit_text(&ctx, &nv.summary, 11.5, (inner_w - suf_w - 12.0).max(20.0)),
        widgets::font(11.5),
        t.text_secondary,
    );
    let chip = Rect::from_min_size(
        Pos2::new(inner_l + inner_w - suf_w, y + 1.0),
        Vec2::new(suf_w, 20.0),
    );
    painter.rect_filled(chip, CornerRadius::same(6), t.accent_soft);
    painter.text(
        chip.center(),
        Align2::CENTER_CENTER,
        &nv.suffix,
        widgets::mono(10.5),
        t.accent,
    );
}

fn section_header(
    painter: &egui::Painter,
    t: &Tokens,
    rect: Rect,
    icon: Icon,
    tone: Tone,
    title: &str,
) -> f32 {
    let cy = rect.min.y + 24.0;
    let ic = Pos2::new(rect.min.x + 28.0, cy);
    painter.circle_filled(ic, 13.0, widgets::tone_bg(t, tone));
    widgets::draw_icon(painter, icon, ic, 14.0, widgets::tone_fg(t, tone));
    painter.text(
        Pos2::new(rect.min.x + 48.0, cy),
        Align2::LEFT_CENTER,
        title,
        widgets::bold(14.0),
        t.text_primary,
    );
    cy
}

fn field_label(painter: &egui::Painter, t: &Tokens, x: f32, y: f32, text: &str) {
    painter.text(
        Pos2::new(x, y),
        Align2::LEFT_CENTER,
        text,
        widgets::font(11.0),
        t.text_muted,
    );
}

fn draw_target_card(app: &mut GuiApp, ui: &Ui, t: &Tokens, rect: Rect) {
    let ctx = ui.ctx().clone();
    let painter = ui.painter().clone();
    widgets::glass_card(&painter, rect, t, false);
    section_header(
        &painter,
        t,
        rect,
        Icon::CircleTarget,
        Tone::Accent,
        "目标设备",
    );

    // mini segmented 型号库 / 手动
    let seg = Rect::from_min_size(
        Pos2::new(rect.max.x - 14.0 - 118.0, rect.min.y + 12.0),
        Vec2::new(118.0, 26.0),
    );
    let active = if app.config_state.config.mode == "manual" {
        1
    } else {
        0
    };
    if let Some(idx) = widgets::segmented(
        ui,
        &painter,
        t,
        &mut app.hits,
        "target.mode",
        seg,
        &[("auto", "型号库"), ("manual", "手动")],
        active,
        true,
        SegTone::Subtle,
    ) {
        app.set_mode(if idx == 1 { "manual" } else { "auto" });
    }

    let inner_l = rect.min.x + 14.0;
    let inner_r = rect.max.x - 14.0;
    let inner_w = inner_r - inner_l;
    let mut y = rect.min.y + 42.0;

    if active == 0 {
        field_label(&painter, t, inner_l, y + 4.0, "品牌 / 型号");
        y += 14.0;
        let b_rect = Rect::from_min_size(
            Pos2::new(inner_l, y),
            Vec2::new((inner_w - 8.0) * 0.5, 34.0),
        );
        let m_rect = Rect::from_min_size(
            Pos2::new(inner_l + (inner_w - 8.0) * 0.5 + 8.0, y),
            Vec2::new((inner_w - 8.0) * 0.5, 34.0),
        );
        let brand = app.config_state.config.brand.clone();
        let model = app.config_state.config.model.clone();
        let brand_resp = widgets::dropdown_trigger(
            ui,
            &painter,
            t,
            &mut app.hits,
            "dd.brand",
            b_rect,
            &brand,
            Some(brand.as_str()),
            true,
            app.open_dropdown.as_deref() == Some("dd.brand"),
        );
        if brand_resp.clicked() {
            app.toggle_dropdown("dd.brand");
        }
        let model_resp = widgets::dropdown_trigger(
            ui,
            &painter,
            t,
            &mut app.hits,
            "dd.model",
            m_rect,
            &model,
            Some(model.as_str()),
            true,
            app.open_dropdown.as_deref() == Some("dd.model"),
        );
        if model_resp.clicked() {
            app.toggle_dropdown("dd.model");
        }
        y += 34.0 + 10.0;

        // device box
        let dv = device_view_of(app);
        let note = dv.note.clone();
        let uncertain = dv.uncertain;
        let box_h =
            74.0 + if note.is_some() { 16.0 } else { 0.0 } + if uncertain { 20.0 } else { 0.0 };
        let dev_box = Rect::from_min_size(Pos2::new(inner_l, y), Vec2::new(inner_w, box_h));
        widgets::glass_tile(&painter, dev_box, t, t.input_fill, t.tile());
        // mini screen illustration
        let screen = Rect::from_min_size(
            Pos2::new(dev_box.min.x + 12.0, dev_box.min.y + 12.0),
            Vec2::new(46.0, 44.0),
        );
        painter.rect_filled(screen, CornerRadius::same(5), t.glass_strong);
        painter.rect_stroke(
            screen,
            CornerRadius::same(5),
            Stroke::new(1.0, t.input_stroke),
            StrokeKind::Inside,
        );
        for i in 0..3 {
            let lr = Rect::from_min_size(
                Pos2::new(screen.min.x + 7.0, screen.min.y + 9.0 + i as f32 * 9.0),
                Vec2::new(if i == 2 { 18.0 } else { 32.0 }, 4.0),
            );
            painter.rect_filled(lr, CornerRadius::same(2), alpha(t.text_primary, 0.28));
        }
        let tx = screen.max.x + 12.0;
        let res_text = dv.resolution.clone();
        painter.text(
            Pos2::new(tx, dev_box.min.y + 26.0),
            Align2::LEFT_CENTER,
            &res_text,
            widgets::bold(20.0),
            t.text_primary,
        );
        let meta = dv.meta.clone();
        painter.text(
            Pos2::new(tx, dev_box.min.y + 46.0),
            Align2::LEFT_CENTER,
            widgets::fit_text(
                &ctx,
                &meta,
                11.5,
                dev_box.width() - (tx - dev_box.min.x) - 10.0,
            ),
            widgets::font(11.5),
            t.text_secondary,
        );
        let mut ny = dev_box.min.y + 62.0;
        if let Some(n) = &note {
            painter.text(
                Pos2::new(dev_box.min.x + 12.0, ny + 4.0),
                Align2::LEFT_CENTER,
                widgets::fit_text(&ctx, n, 10.5, dev_box.width() - 24.0),
                widgets::font(10.5),
                t.text_muted,
            );
            ny += 16.0;
        }
        if uncertain {
            widgets::draw_icon(
                &painter,
                Icon::Alert,
                Pos2::new(dev_box.min.x + 20.0, ny + 10.0),
                13.0,
                t.warning,
            );
            painter.text(
                Pos2::new(dev_box.min.x + 32.0, ny + 10.0),
                Align2::LEFT_CENTER,
                "该型号参数待核，建议以设备实测为准",
                widgets::font(10.5),
                t.warning,
            );
        }
        y += box_h + 8.0;
    } else {
        field_label(&painter, t, inner_l, y + 4.0, "按常见机型快速填写");
        y += 14.0;
        let preset_rect = Rect::from_min_size(Pos2::new(inner_l, y), Vec2::new(inner_w, 34.0));
        let preset_resp = widgets::dropdown_trigger(
            ui,
            &painter,
            t,
            &mut app.hits,
            "dd.preset",
            preset_rect,
            "选择预设…",
            Some("按常见机型快速填写宽高"),
            true,
            app.open_dropdown.as_deref() == Some("dd.preset"),
        );
        if preset_resp.clicked() {
            app.toggle_dropdown("dd.preset");
        }
        y += 34.0 + 10.0;

        let half = (inner_w - 24.0) * 0.5;
        field_label(&painter, t, inner_l, y + 4.0, "宽");
        field_label(&painter, t, inner_l + half + 24.0, y + 4.0, "高");
        y += 14.0;
        let w_rect = Rect::from_min_size(Pos2::new(inner_l, y), Vec2::new(half, 34.0));
        let h_rect =
            Rect::from_min_size(Pos2::new(inner_l + half + 24.0, y), Vec2::new(half, 34.0));
        let edit_state = app.size_edit.clone();
        let cfg_w = app.config_state.config.width;
        let cfg_h = app.config_state.config.height;
        for (id, field, r, value) in [
            ("input.width", SizeField::Width, w_rect, cfg_w),
            ("input.height", SizeField::Height, h_rect, cfg_h),
        ] {
            let resp = widgets::hit(
                ui,
                id,
                r,
                &mut app.hits,
                "数值（点击编辑，Enter 确认）",
                None,
                true,
            );
            if resp.clicked() {
                app.begin_size_edit(field);
            }
            let editing = matches!(&edit_state, Some((f, _)) if *f == field);
            let border = if editing {
                Stroke::new(1.4, t.accent)
            } else if resp.hovered() {
                Stroke::new(1.0, t.accent)
            } else {
                Stroke::new(1.0, t.input_stroke)
            };
            painter.rect_filled(r, t.input(), t.input_fill);
            painter.rect_stroke(r, t.input(), border, StrokeKind::Inside);
            let shown = match &edit_state {
                Some((f, buf)) if *f == field => buf.clone(),
                _ => value.to_string(),
            };
            let tx = r.min.x + 12.0;
            painter.text(
                Pos2::new(tx, r.center().y),
                Align2::LEFT_CENTER,
                &shown,
                widgets::font(13.0),
                t.text_primary,
            );
            if editing {
                let caret_x = tx + widgets::text_width(&ctx, &shown, 13.0) + 1.5;
                painter.line_segment(
                    [
                        Pos2::new(caret_x, r.center().y - 8.0),
                        Pos2::new(caret_x, r.center().y + 8.0),
                    ],
                    Stroke::new(1.5, t.accent),
                );
            }
            painter.text(
                Pos2::new(r.max.x - 10.0, r.center().y),
                Align2::RIGHT_CENTER,
                "px",
                widgets::font(10.5),
                t.text_muted,
            );
        }
        painter.text(
            Pos2::new(w_rect.max.x + 12.0, w_rect.center().y),
            Align2::CENTER_CENTER,
            "×",
            widgets::font(13.0),
            t.text_muted,
        );
        y += 34.0 + 10.0;
    }

    // summary line + suffix chip
    let target = crate::app::comic_target_from_config(&app.config_state.config, &app.catalog);
    let summary = format!(
        "等比撑满 {}×{}，不裁切{}",
        target.w,
        target.h,
        if app.config_state.config.rotate_spread {
            "，横跨页旋转"
        } else {
            ""
        }
    );
    let suffix = format!("_{}高", target.h);
    let suf_w = widgets::text_width(&ctx, &suffix, 10.5) + 16.0;
    painter.text(
        Pos2::new(inner_l, y + 11.0),
        Align2::LEFT_CENTER,
        widgets::fit_text(&ctx, &summary, 11.5, inner_w - suf_w - 12.0),
        widgets::font(11.5),
        t.text_secondary,
    );
    let chip = Rect::from_min_size(Pos2::new(inner_r - suf_w, y + 1.0), Vec2::new(suf_w, 20.0));
    painter.rect_filled(chip, CornerRadius::same(6), t.accent_soft);
    painter.text(
        chip.center(),
        Align2::CENTER_CENTER,
        &suffix,
        widgets::mono(10.5),
        t.accent,
    );
}

fn draw_rotate_card(app: &mut GuiApp, ui: &Ui, t: &Tokens, rect: Rect) {
    let painter = ui.painter().clone();
    let novel = app.config_state.config.module == "novel";
    widgets::glass_card(&painter, rect, t, false);
    section_header(
        &painter,
        t,
        rect,
        Icon::Rotate,
        Tone::Accent,
        if novel {
            "跨页旋转"
        } else {
            "横跨页旋转"
        },
    );

    let on = if novel {
        app.config_state.config.nv_rot_on
    } else {
        app.config_state.config.rotate_spread
    };
    let tooltip = if novel {
        "宽高比 > 1.35 的整页横插图才转 90° 贴满屏幕，4:3 插画不转"
    } else {
        "宽高比 > 1.15 的横图先转 90° 再缩放，跨页真正占满屏幕"
    };
    let track = Rect::from_min_size(
        Pos2::new(rect.max.x - 14.0 - 40.0, rect.min.y + 14.0),
        Vec2::new(40.0, 22.0),
    );
    if widgets::switch(
        ui,
        &painter,
        t,
        &mut app.hits,
        "rot.toggle",
        track,
        on,
        true,
        Some(tooltip),
    ) {
        app.set_rotate_spread(!on);
    }

    let seg = Rect::from_min_size(
        Pos2::new(rect.min.x + 14.0, rect.min.y + 46.0),
        Vec2::new(rect.width() - 28.0, 34.0),
    );
    let dir = if novel {
        app.config_state.config.nv_rot
    } else {
        app.config_state.config.rotate_dir
    };
    let active = if dir == 2 { 1 } else { 0 };
    if let Some(idx) = widgets::segmented(
        ui,
        &painter,
        t,
        &mut app.hits,
        "rot.dir",
        seg,
        &[("cw", "顺时针 90°"), ("ccw", "逆时针 90°")],
        active,
        on,
        SegTone::Subtle,
    ) {
        app.set_rotate_dir(if idx == 1 { 2 } else { 1 });
    }
}

fn draw_render_card(app: &mut GuiApp, ui: &Ui, t: &Tokens, rect: Rect) {
    let ctx = ui.ctx().clone();
    let painter = ui.painter().clone();
    widgets::glass_card(&painter, rect, t, false);
    section_header(&painter, t, rect, Icon::Sliders, Tone::Accent, "渲染");

    let inner_l = rect.min.x + 14.0;
    let inner_w = rect.width() - 28.0;
    let mut y = rect.min.y + 42.0;
    field_label(&painter, t, inner_l, y + 6.0, "缩放算法");
    y += 12.0;
    let dd = Rect::from_min_size(Pos2::new(inner_l, y), Vec2::new(inner_w, 34.0));
    let filter = app.config_state.config.filter.clone();
    let label = view::filter_label(&filter);
    let filter_resp = widgets::dropdown_trigger(
        ui,
        &painter,
        t,
        &mut app.hits,
        "dd.filter",
        dd,
        label,
        Some(label),
        true,
        app.open_dropdown.as_deref() == Some("dd.filter"),
    );
    if filter_resp.clicked() {
        app.toggle_dropdown("dd.filter");
    }
    y += 34.0 + 8.0;

    let q = app.config_state.config.quality.clamp(1, 8);
    field_label(&painter, t, inner_l, y + 10.0, "JPEG 质量");
    let chip_text = format!("档位 {q}");
    let chip_w = widgets::text_width(&ctx, &chip_text, 10.5) + 20.0;
    let chip = Rect::from_min_size(
        Pos2::new(inner_l + inner_w - chip_w, y),
        Vec2::new(chip_w, 20.0),
    );
    painter.rect_filled(chip, CornerRadius::same(10), t.accent_soft);
    painter.text(
        chip.center(),
        Align2::CENTER_CENTER,
        &chip_text,
        widgets::font(10.5),
        t.accent,
    );
    y += 22.0;
    let slider_rect = Rect::from_min_size(Pos2::new(inner_l, y), Vec2::new(inner_w, 24.0));
    if let Some(new_q) = widgets::slider(
        ui,
        &painter,
        t,
        &mut app.hits,
        "render.quality",
        slider_rect,
        q,
        1,
        8,
        true,
        Some("JPEG 质量档位（1–8）"),
    ) {
        app.set_quality(new_q);
    }
}

/// v2.2: compact worker-thread tier selector (1/2/4/8/16) in the output card
/// header — adds no vertical space, visible in both comic and novel modules.
fn draw_workers_header(
    app: &mut GuiApp,
    ui: &Ui,
    painter: &egui::Painter,
    ctx: &egui::Context,
    t: &Tokens,
    card: Rect,
) {
    let cy = card.min.y + 22.0;
    let inner_r = card.max.x - 14.0;
    let seg_w = 168.0;
    let seg = Rect::from_min_size(
        Pos2::new(inner_r - seg_w, cy - 14.0),
        Vec2::new(seg_w, 28.0),
    );
    let tiers = mrz_core::config::WORKER_TIERS;
    let labels: Vec<(String, String)> = tiers
        .iter()
        .map(|n| (n.to_string(), n.to_string()))
        .collect();
    let opts: Vec<(&str, &str)> = labels
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let cur = app.config_state.config.workers;
    let active = tiers
        .iter()
        .position(|n| *n == cur)
        .unwrap_or_else(|| tiers.iter().position(|n| *n == 8).unwrap_or(0));
    if let Some(idx) = widgets::segmented(
        ui,
        painter,
        t,
        &mut app.hits,
        "workers",
        seg,
        &opts,
        active,
        true,
        SegTone::Subtle,
    ) {
        if let Some(tier) = tiers.get(idx) {
            app.set_workers(*tier);
        }
    }
    let label = "线程";
    let label_w = widgets::text_width(ctx, label, 11.0);
    let label_x = seg.min.x - 8.0;
    let label_rect = Rect::from_min_size(
        Pos2::new(label_x - label_w - 4.0, cy - 12.0),
        Vec2::new(label_w + 8.0, 24.0),
    );
    widgets::hit(
        ui,
        "workers.label",
        label_rect,
        &mut app.hits,
        "处理线程",
        Some("同时处理的图片数：1 / 2 / 4 / 8 / 16。越大越快，也更占用 CPU 与内存。"),
        true,
    );
    painter.text(
        Pos2::new(label_x, cy),
        Align2::RIGHT_CENTER,
        label,
        widgets::font(11.0),
        t.text_secondary,
    );
}

fn output_card_height(app: &GuiApp) -> f32 {
    let cfg = &app.config_state.config;
    let mut h = OUTPUT_H;
    if cfg.out_mode == "custom" {
        h += OUT_CUSTOM_ROW_H;
    }
    if cfg.out_mode == "inplace" {
        h += INPLACE_WARN_H;
    }
    h
}

fn draw_output_card(app: &mut GuiApp, ui: &mut Ui, t: &Tokens, rect: Rect) {
    let ctx = ui.ctx().clone();
    let painter = ui.painter().clone();
    widgets::glass_card(&painter, rect, t, false);
    section_header(&painter, t, rect, Icon::Folder, Tone::Accent, "输出");
    draw_workers_header(app, ui, &painter, &ctx, t, rect);

    let inner_l = rect.min.x + 14.0;
    let inner_r = rect.max.x - 14.0;
    let inner_w = inner_r - inner_l;
    let mut y = rect.min.y + 42.0;

    // 3 output mode tiles (node 32: clickable)
    let tile_gap = 8.0;
    let tw = (inner_w - tile_gap * 2.0) / 3.0;
    let tiles = [
        ("same", "同目录副本", "原文件旁加后缀"),
        ("custom", "指定文件夹", "统一输出到目录"),
        ("inplace", "原地覆盖", "替换源文件"),
    ];
    let current = app.config_state.config.out_mode.clone();
    for (i, (key, title, sub)) in tiles.iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(inner_l + i as f32 * (tw + tile_gap), y),
            Vec2::new(tw, 62.0),
        );
        let active = current == *key;
        let id = format!("out.mode.{key}");
        let resp = widgets::hit(ui, &id, r, &mut app.hits, title, Some(title), true);
        if resp.clicked() {
            app.set_out_mode(key);
        }
        // Animated selected tile: idle grey-white surface -> hover accent tint
        // -> solid accent with white text (0.16 s), so the active output mode is
        // obvious at a glance.
        let p =
            ctx.animate_bool_with_time(egui::Id::unique(("out.mode.active", key)), active, 0.16);
        let h = ctx.animate_bool_with_time(
            egui::Id::unique(("out.mode.hover", key)),
            resp.hovered() && !active,
            0.12,
        );
        let idle_fill = widgets::mix_color(t.input_fill, t.accent_soft, h);
        let fill = widgets::mix_color(idle_fill, t.accent, p);
        painter.add(
            egui::Shadow {
                offset: [0, 3],
                blur: 10,
                spread: 0,
                color: widgets::fade_color(Color32::from_rgb(0, 122, 255), 0.30 * p),
            }
            .as_shape(r, t.tile()),
        );
        painter.rect_filled(r, t.tile(), fill);
        painter.rect_stroke(
            r,
            t.tile(),
            Stroke::new(
                1.0 + 0.6 * p,
                widgets::mix_color(widgets::mix_color(t.input_stroke, t.accent, h), t.accent, p),
            ),
            StrokeKind::Inside,
        );
        // Apple-style selection card: solid accent fill + white semibold title;
        // no inline radio dot so the full label fits the narrow inspector column.
        painter.text(
            Pos2::new(r.min.x + 10.0, r.min.y + 17.0),
            Align2::LEFT_CENTER,
            widgets::fit_text(&ctx, title, 12.0, tw - 18.0),
            widgets::bold(12.0),
            widgets::mix_color(t.text_primary, t.text_on_accent, p),
        );
        painter.text(
            Pos2::new(r.min.x + 10.0, r.min.y + 42.0),
            Align2::LEFT_CENTER,
            widgets::fit_text(&ctx, sub, 9.5, tw - 16.0),
            widgets::font(9.5),
            widgets::mix_color(t.text_secondary, t.text_on_accent, p),
        );
    }
    y += 62.0 + 10.0;

    // Custom output directory row (only in custom mode)
    if current == "custom" {
        field_label(&painter, t, inner_l, y + 5.0, "输出目录");
        y += 16.0;
        let pick_w = 62.0;
        let input_rect = Rect::from_min_size(
            Pos2::new(inner_l, y),
            Vec2::new(inner_w - pick_w - 8.0, 34.0),
        );
        let pick_rect =
            Rect::from_min_size(Pos2::new(inner_r - pick_w, y), Vec2::new(pick_w, 34.0));
        let edit_resp = widgets::hit(
            ui,
            "input.out_dir",
            input_rect,
            &mut app.hits,
            "输出目录",
            Some("点击输入或点「选择」指定输出文件夹"),
            true,
        );
        if edit_resp.clicked() {
            app.begin_out_dir_edit();
        }
        let editing = app.out_edit.is_some();
        let border = if editing {
            Stroke::new(1.4, t.accent)
        } else if edit_resp.hovered() {
            Stroke::new(1.0, t.accent)
        } else {
            Stroke::new(1.0, t.input_stroke)
        };
        painter.rect_filled(input_rect, t.input(), t.input_fill);
        painter.rect_stroke(input_rect, t.input(), border, StrokeKind::Inside);
        let raw_dir = app.config_state.config.out_dir.trim().to_owned();
        let placeholder = app.out_edit.is_none() && raw_dir.is_empty();
        let shown = match &app.out_edit {
            Some(buf) => buf.clone(),
            None => {
                if placeholder {
                    "选择或输入输出目录…".to_owned()
                } else {
                    raw_dir.clone()
                }
            }
        };
        let tx = input_rect.min.x + 10.0;
        let shown_fit = widgets::fit_text(&ctx, &shown, 11.5, input_rect.width() - 20.0);
        painter.text(
            Pos2::new(tx, input_rect.center().y),
            Align2::LEFT_CENTER,
            &shown_fit,
            widgets::font(11.5),
            if placeholder {
                t.text_muted
            } else {
                t.text_primary
            },
        );
        if editing {
            let caret_x = tx + widgets::text_width(&ctx, &shown_fit, 11.5) + 1.5;
            painter.line_segment(
                [
                    Pos2::new(caret_x, input_rect.center().y - 8.0),
                    Pos2::new(caret_x, input_rect.center().y + 8.0),
                ],
                Stroke::new(1.5, t.accent),
            );
        }
        if widgets::pill_button(
            ui,
            &painter,
            t,
            &mut app.hits,
            pick_rect,
            PillSpec {
                id: "btn.pick_out",
                label: "选择",
                kind: PillKind::Ghost,
                enabled: true,
                tooltip: Some("选择输出文件夹"),
            },
        ) {
            app.on_pick_out_dir();
        }
        y += 34.0 + 8.0;
    }

    // toggle rows (overwrite disabled in inplace mode like Studio)
    let overwrite_enabled = current != "inplace";
    let rows: [(&str, &str, &str, bool, bool); 2] = [
        (
            "out.overwrite",
            "覆盖已有输出",
            "目标文件已存在时替换它，否则跳过",
            app.config_state.config.overwrite,
            overwrite_enabled,
        ),
        (
            "out.subdirs",
            "添加文件夹包含子目录",
            "递归加入文件夹下所有层级的书",
            app.config_state.config.scan_subdirs,
            true,
        ),
    ];
    for (id, title, sub, on, enabled) in rows {
        painter.text(
            Pos2::new(inner_l, y + 6.0),
            Align2::LEFT_CENTER,
            title,
            widgets::font(12.0),
            if enabled {
                t.text_primary
            } else {
                t.text_muted
            },
        );
        painter.text(
            Pos2::new(inner_l, y + 22.0),
            Align2::LEFT_CENTER,
            widgets::fit_text(&ctx, sub, 10.0, inner_w - 56.0),
            widgets::font(10.0),
            t.text_muted,
        );
        let track = Rect::from_min_size(Pos2::new(inner_r - 40.0, y + 6.0), Vec2::new(40.0, 22.0));
        if widgets::switch(ui, &painter, t, &mut app.hits, id, track, on, enabled, None) {
            if id == "out.overwrite" {
                app.set_overwrite(!on);
            } else {
                app.set_scan_subdirs(!on);
            }
        }
        y += 40.0;
    }
    y += 6.0;

    // Inplace warning callout
    if current == "inplace" {
        let warn_rect = Rect::from_min_size(Pos2::new(inner_l, y), Vec2::new(inner_w, 24.0));
        painter.rect_filled(warn_rect, t.tile(), alpha(t.warning, 0.12));
        painter.rect_stroke(
            warn_rect,
            t.tile(),
            Stroke::new(1.0, alpha(t.warning, 0.40)),
            StrokeKind::Inside,
        );
        widgets::draw_icon(
            &painter,
            Icon::Alert,
            Pos2::new(warn_rect.min.x + 12.0, warn_rect.center().y),
            13.0,
            t.warning,
        );
        painter.text(
            Pos2::new(warn_rect.min.x + 24.0, warn_rect.center().y),
            Align2::LEFT_CENTER,
            widgets::fit_text(
                &ctx,
                "原始文件不可恢复：开始处理前会再确认一次。",
                11.0,
                inner_w - 32.0,
            ),
            widgets::font(11.0),
            t.warning,
        );
        y += 24.0 + 6.0;
    }

    // Output file name preview line (Studio `updateOutPreview`)
    let comic_target = crate::app::comic_target_from_config(&app.config_state.config, &app.catalog);
    let preview = view::out_preview_text(&app.config_state.config, &comic_target);
    let box_rect = Rect::from_min_size(Pos2::new(inner_l, y), Vec2::new(inner_w, 34.0));
    widgets::glass_tile(&painter, box_rect, t, t.input_fill, t.input());
    painter.text(
        Pos2::new(box_rect.min.x + 10.0, box_rect.center().y),
        Align2::LEFT_CENTER,
        widgets::fit_text(&ctx, &preview, 10.5, inner_w - 20.0),
        widgets::mono(10.5),
        t.text_secondary,
    );
}

// ---------------------------------------------------------------------------
// Dropdown popovers (node 30)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct PopupOption {
    key: String,
    label: String,
    tooltip: String,
}

fn dropdown_options(app: &GuiApp, id: &str) -> (Vec<PopupOption>, Option<usize>) {
    let cfg = &app.config_state.config;
    match id {
        "dd.brand" => {
            let opts: Vec<PopupOption> = app
                .catalog
                .brands
                .iter()
                .map(|(b, _)| PopupOption {
                    key: b.clone(),
                    label: b.clone(),
                    tooltip: b.clone(),
                })
                .collect();
            let sel = app.catalog.brands.iter().position(|(b, _)| b == &cfg.brand);
            (opts, sel)
        }
        "dd.model" => {
            let models = app.catalog.models(&cfg.brand);
            let opts: Vec<PopupOption> = models
                .iter()
                .map(|m| PopupOption {
                    key: (*m).to_owned(),
                    label: (*m).to_owned(),
                    tooltip: (*m).to_owned(),
                })
                .collect();
            let sel = models.iter().position(|m| *m == cfg.model);
            (opts, sel)
        }
        "dd.preset" => {
            let opts: Vec<PopupOption> = view::PRESETS
                .iter()
                .map(|(label, h)| PopupOption {
                    key: h.to_string(),
                    label: (*label).to_owned(),
                    tooltip: format!("{label} → {} × {h}", view::preset_width(*h)),
                })
                .collect();
            (opts, None)
        }
        "dd.filter" => {
            let opts: Vec<PopupOption> = view::FILTERS
                .iter()
                .map(|(k, label)| PopupOption {
                    key: (*k).to_owned(),
                    label: (*label).to_owned(),
                    tooltip: (*label).to_owned(),
                })
                .collect();
            let sel = view::FILTERS.iter().position(|(k, _)| *k == cfg.filter);
            (opts, sel)
        }
        _ => (Vec::new(), None),
    }
}

fn draw_dropdown_popovers(app: &mut GuiApp, ctx: &egui::Context, t: &Tokens) -> Option<Rect> {
    let open = app.open_dropdown.clone()?;
    // The anchor trigger must be present in this frame (e.g. brand/model
    // triggers disappear in manual mode -> close the popover).
    let Some(trigger) = app.hits.rect(&open) else {
        app.open_dropdown = None;
        return None;
    };
    let (options, selected) = dropdown_options(app, &open);
    if options.is_empty() {
        app.open_dropdown = None;
        return None;
    }
    let screen = ctx.input(|i| i.content_rect());
    let max_w = (screen.max.x - trigger.min.x - 8.0).clamp(140.0, 320.0);
    let width = if max_w >= 240.0 {
        trigger.width().clamp(240.0, max_w)
    } else {
        max_w
    };
    let row_h = 28.0;
    let pad = 6.0;
    let visible_rows = options.len().min(8);
    let list_h = visible_rows as f32 * row_h;
    let popup_h = list_h + pad * 2.0;
    let x = trigger.min.x.min(screen.max.x - width - 8.0).max(8.0);
    let mut y = trigger.max.y + 4.0;
    if y + popup_h > screen.max.y - 8.0 {
        y = (trigger.min.y - 4.0 - popup_h).max(8.0);
    }
    let popup_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(width, popup_h));
    // On the first frame of a popover, scroll the current selection into view
    // with one row of context (model lists can be much longer than 8 rows).
    let initial_offset = if app.popup_scroll_applied {
        None
    } else {
        app.popup_scroll_applied = true;
        match selected {
            Some(sel) if options.len() > visible_rows => {
                let max_off = (options.len() - visible_rows) as f32 * row_h;
                Some(((sel as f32 - 1.0) * row_h).clamp(0.0, max_off))
            }
            _ => None,
        }
    };
    let area_id = egui::Id::unique(("mrz-gui-popup", open.as_str()));
    let mut chosen: Option<usize> = None;
    let mut inside_press = false;
    {
        let hits = &mut app.hits;
        egui::Area::new(area_id)
            .order(egui::Order::Foreground)
            .fixed_pos(Pos2::new(x, y))
            .show(ctx, |ui| {
                let p = ui.painter().clone();
                p.add(t.shadow.as_shape(popup_rect, t.popup()));
                p.rect_filled(popup_rect, t.popup(), t.popup_fill);
                p.rect_stroke(
                    popup_rect,
                    t.popup(),
                    Stroke::new(1.0, t.glass_stroke),
                    StrokeKind::Inside,
                );
                let _ = ui.allocate_exact_size(Vec2::new(width, popup_h), Sense::hover());
                let list_rect = Rect::from_min_max(
                    Pos2::new(x + 1.0, y + pad),
                    Pos2::new(x + width - 1.0, y + pad + list_h),
                );
                let open_key = open.clone();
                ui.scope_builder(UiBuilder::new().max_rect(list_rect), |ui| {
                    let mut scroll = egui::ScrollArea::vertical()
                        .id_salt(("mrz_popup_scroll", open_key.as_str()))
                        .auto_shrink([false, false]);
                    if let Some(off) = initial_offset {
                        scroll = scroll.vertical_scroll_offset(off);
                    }
                    scroll.show(ui, |ui| {
                        let (content, _) = ui.allocate_exact_size(
                            Vec2::new((width - 2.0).max(10.0), options.len() as f32 * row_h),
                            Sense::hover(),
                        );
                        let p = ui.painter().clone();
                        for (i, opt) in options.iter().enumerate() {
                            let r = Rect::from_min_size(
                                Pos2::new(content.min.x, content.min.y + i as f32 * row_h),
                                Vec2::new(content.width(), row_h),
                            );
                            let item_id = format!("{open}.opt.{i}");
                            let resp = ui
                                .interact(
                                    r,
                                    egui::Id::unique(("mrz-gui-popup-item", open.as_str(), i)),
                                    Sense::click(),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(opt.tooltip.as_str());
                            hits.record(
                                &item_id,
                                r,
                                opt.label.as_str(),
                                Some(opt.tooltip.as_str()),
                                true,
                            );
                            let is_sel = selected == Some(i);
                            if is_sel {
                                p.rect_filled(r, CornerRadius::same(8), t.accent_soft);
                            } else if resp.hovered() {
                                p.rect_filled(r, CornerRadius::same(8), t.neutral_soft);
                            }
                            let text_max = r.width() - if is_sel { 34.0 } else { 20.0 };
                            let label = widgets::fit_text(ctx, &opt.label, 12.0, text_max);
                            p.text(
                                Pos2::new(r.min.x + 10.0, r.center().y),
                                Align2::LEFT_CENTER,
                                label,
                                widgets::font(12.0),
                                if is_sel { t.accent } else { t.text_primary },
                            );
                            if is_sel {
                                widgets::draw_icon(
                                    &p,
                                    Icon::Check,
                                    Pos2::new(r.max.x - 16.0, r.center().y),
                                    12.0,
                                    t.accent,
                                );
                            }
                            if resp.clicked() {
                                chosen = Some(i);
                            }
                        }
                    });
                });
                if ui.input(|i| i.pointer.any_pressed()) {
                    if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                        if popup_rect.contains(pos) {
                            inside_press = true;
                        }
                    }
                }
            });
    }

    if let Some(idx) = chosen {
        match open.as_str() {
            "dd.brand" => {
                let b = options[idx].key.clone();
                app.set_brand(&b);
            }
            "dd.model" => {
                let m = options[idx].key.clone();
                app.set_model(&m);
            }
            "dd.preset" => {
                app.apply_preset(idx);
            }
            "dd.filter" => {
                let f = options[idx].key.clone();
                app.set_filter(&f);
            }
            _ => {}
        }
        app.open_dropdown = None;
        return Some(popup_rect);
    }
    // Click outside the popup and its trigger closes it.
    if !inside_press && ctx.input(|i| i.pointer.any_pressed()) {
        if let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) {
            if !popup_rect.contains(pos) && !trigger.contains(pos) {
                app.open_dropdown = None;
            }
        }
    }
    Some(popup_rect)
}

// ---------------------------------------------------------------------------
// Footer
// ---------------------------------------------------------------------------

fn draw_footer(
    app: &mut GuiApp,
    ui: &Ui,
    painter: &egui::Painter,
    t: &Tokens,
    footer: Rect,
    report: &mut LayoutReport,
) {
    let ctx = ui.ctx().clone();
    let pill = CornerRadius::same(22);
    painter.add(t.shadow.as_shape(footer, pill));
    painter.rect_filled(footer, pill, t.glass_strong);
    painter.rect_stroke(
        footer,
        pill,
        Stroke::new(1.0, t.glass_stroke),
        StrokeKind::Inside,
    );

    let fm = app.footer_model();
    let has_files = !app.files.is_empty();
    let cy = footer.center().y;

    // Right button cluster: [打开输出文件夹] [停止] [预演扫描] [开始处理 ▶]
    let apply_rect = Rect::from_min_size(
        Pos2::new(footer.max.x - 12.0 - 112.0, cy - 16.0),
        Vec2::new(112.0, 32.0),
    );
    let mut x = apply_rect.min.x - 8.0;
    let preview_rect = Rect::from_min_size(Pos2::new(x - 98.0, cy - 16.0), Vec2::new(98.0, 32.0));
    x = preview_rect.min.x - 8.0;
    let stop_rect = if fm.busy {
        let r = Rect::from_min_size(Pos2::new(x - 84.0, cy - 16.0), Vec2::new(84.0, 32.0));
        x = r.min.x - 8.0;
        Some(r)
    } else {
        None
    };
    let open_dir = if !fm.busy {
        app.last_done
            .as_ref()
            .map(|d| d.open_dir.clone())
            .filter(|s| !s.is_empty())
    } else {
        None
    };
    let open_rect = if open_dir.is_some() {
        let r = Rect::from_min_size(Pos2::new(x - 112.0, cy - 14.0), Vec2::new(112.0, 28.0));
        x = r.min.x - 8.0;
        Some(r)
    } else {
        None
    };

    let text_x = footer.min.x + 32.0;
    let text_area_w = (x - 12.0 - text_x).max(60.0);
    let dot_color = widgets::tone_fg(t, fm.tone);
    let dot_y = if fm.frac.is_some() { cy - 6.0 } else { cy };
    painter.circle_filled(Pos2::new(footer.min.x + 20.0, dot_y), 4.0, dot_color);

    if let Some(frac) = fm.frac {
        // Busy: status line (+ image-level sub text right) + progress track.
        let sub_w = if fm.sub_text.is_empty() {
            0.0
        } else {
            widgets::text_width(&ctx, &fm.sub_text, 11.0) + 10.0
        };
        let main_w = (text_area_w - sub_w).max(40.0);
        painter.text(
            Pos2::new(text_x, cy - 6.0),
            Align2::LEFT_CENTER,
            widgets::fit_text(&ctx, &fm.text, 12.0, main_w),
            widgets::font(12.0),
            t.text_primary,
        );
        if !fm.sub_text.is_empty() {
            painter.text(
                Pos2::new(text_x + text_area_w, cy - 6.0),
                Align2::RIGHT_CENTER,
                &fm.sub_text,
                widgets::font(11.0),
                t.text_muted,
            );
        }
        let track = Rect::from_min_max(
            Pos2::new(text_x, cy + 8.0),
            Pos2::new(text_x + text_area_w, cy + 12.0),
        );
        painter.rect_filled(track, Tokens::pill(), alpha(t.text_muted, 0.25));
        let fill_w = track.width() * frac.clamp(0.0, 1.0);
        if fill_w > 0.0 {
            let fill = Rect::from_min_size(track.min, Vec2::new(fill_w.max(3.0), track.height()));
            painter.rect_filled(
                fill,
                Tokens::pill(),
                if app.stopping { t.warning } else { t.accent },
            );
        }
        report.footer_progress = Some(RectF::of(track));
    } else {
        painter.text(
            Pos2::new(text_x, cy),
            Align2::LEFT_CENTER,
            widgets::fit_text(&ctx, &fm.text, 12.0, text_area_w),
            widgets::font(12.0),
            t.text_primary,
        );
    }

    if widgets::pill_button(
        ui,
        painter,
        t,
        &mut app.hits,
        apply_rect,
        PillSpec {
            id: "btn.apply",
            label: "开始处理 ▶",
            kind: PillKind::Primary,
            enabled: has_files && !fm.busy,
            tooltip: Some("开始处理（Ctrl+Enter；原地覆盖前会再确认）"),
        },
    ) {
        app.on_apply();
    }
    if widgets::pill_button(
        ui,
        painter,
        t,
        &mut app.hits,
        preview_rect,
        PillSpec {
            id: "btn.preview",
            label: "预演扫描",
            kind: PillKind::Ghost,
            enabled: has_files && !fm.busy,
            tooltip: Some("预演扫描（F5；不改动任何文件）"),
        },
    ) {
        app.on_preview();
    }
    if let Some(r) = stop_rect {
        if widgets::pill_button(
            ui,
            painter,
            t,
            &mut app.hits,
            r,
            PillSpec {
                id: "btn.stop",
                label: "■ 停止",
                kind: PillKind::Danger,
                enabled: true,
                tooltip: Some("停止（当前文件处理完后停下）"),
            },
        ) {
            app.on_stop();
        }
    }
    if let Some(r) = open_rect {
        if widgets::pill_button(
            ui,
            painter,
            t,
            &mut app.hits,
            r,
            PillSpec {
                id: "btn.open_out",
                label: "打开输出文件夹",
                kind: PillKind::Quiet,
                enabled: true,
                tooltip: Some("在文件资源管理器中打开输出目录"),
            },
        ) {
            app.open_output_dir();
        }
    }
}

// ---------------------------------------------------------------------------
// Modal dialog & toasts (nodes 31-32)
// ---------------------------------------------------------------------------

fn draw_modal(app: &mut GuiApp, ctx: &egui::Context, screen: Rect, t: &Tokens) -> Option<Rect> {
    let modal_id = egui::Id::unique(("mrz-gui", "modal.open"));
    let modal: Modal = match app.modal.clone() {
        Some(m) => m,
        None => {
            // Drive the open animation back to 0 so the next modal fades in.
            ctx.animate_bool_with_time(modal_id, false, 0.10);
            return None;
        }
    };
    let open = ctx.animate_bool_with_time(modal_id, true, 0.16);
    let card_w = MODAL_W.min((screen.width() - 60.0).max(300.0));
    let inner_w = card_w - 44.0;
    let is_env = modal.kind == ModalKind::Env;
    let env_h = if is_env {
        modal.env_rows.len() as f32 * 30.0 + 4.0
    } else {
        0.0
    };
    let mut blocks: Vec<Vec<String>> = Vec::new();
    let mut body_h = 0.0;
    for para in &modal.body {
        let lines = wrap_text(ctx, para, 12.5, inner_w);
        body_h += lines.len() as f32 * 19.0 + 8.0;
        blocks.push(lines);
    }
    let card_h = 50.0 + env_h + body_h + 14.0 + 32.0 + 16.0;
    let cx = screen.min.x + (screen.width() - card_w) * 0.5;
    let cy = screen.min.y + ((screen.height() - card_h) * 0.42).max(16.0) + (1.0 - open) * 12.0;
    let card = Rect::from_min_size(Pos2::new(cx, cy), Vec2::new(card_w, card_h));
    let area_id = egui::Id::unique(("mrz-gui-modal", modal.title.as_str()));
    let mut chosen: Option<usize> = None;
    let mut backdrop_clicked = false;
    let mut env_pick: Option<ToolKind> = None;
    let mut env_clear: Option<ToolKind> = None;
    let cfg_calibre_custom = !app.config_state.config.calibre.trim().is_empty();
    egui::Area::new(area_id)
        .order(egui::Order::Foreground)
        .fixed_pos(Pos2::ZERO)
        .show(ctx, |ui| {
            ui.set_opacity(open.clamp(0.0, 1.0));
            let full = Rect::from_min_size(Pos2::ZERO, screen.size());
            let backdrop = ui.interact(
                full,
                egui::Id::unique(("mrz-gui", "modal.backdrop")),
                Sense::click(),
            );
            let p = ui.painter().clone();
            // Backdrop fades with the card (max 36% black); card scaled in from +12 px.
            p.rect_filled(
                full,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(0, 0, 0, (92.0 * open) as u8),
            );
            p.add(t.shadow.as_shape(card, CornerRadius::same(18)));
            p.rect_filled(card, CornerRadius::same(18), t.popup_fill);
            p.rect_stroke(
                card,
                CornerRadius::same(18),
                Stroke::new(1.0, t.glass_stroke),
                StrokeKind::Inside,
            );
            p.text(
                Pos2::new(card.min.x + 22.0, card.min.y + 28.0),
                Align2::LEFT_CENTER,
                widgets::fit_text(ctx, &modal.title, 15.0, inner_w),
                widgets::bold(15.0),
                t.text_primary,
            );
            let mut y = card.min.y + 50.0;
            if is_env {
                for (idx, row) in modal.env_rows.iter().enumerate() {
                    p.text(
                        Pos2::new(card.min.x + 22.0, y + 10.0),
                        Align2::LEFT_CENTER,
                        &row.name,
                        widgets::font(12.0),
                        t.text_primary,
                    );
                    let pill_txt = if row.ok { "已找到" } else { "缺失" };
                    let pill_w = 64.0;
                    let pill_rect = Rect::from_min_size(
                        Pos2::new(card.max.x - 22.0 - pill_w, y),
                        Vec2::new(pill_w, 20.0),
                    );
                    widgets::badge(
                        &p,
                        pill_rect,
                        t,
                        pill_txt,
                        if row.ok { Tone::Success } else { Tone::Warning },
                        true,
                    );
                    // Node 33: per-row tool path controls (Calibre; ffmpeg removed).
                    let mut right_limit = pill_rect.min.x - 8.0;
                    let kind = match idx {
                        0 => Some(ToolKind::Calibre),
                        _ => None,
                    };
                    if let Some(kind) = kind {
                        let key = kind.key();
                        let custom = cfg_calibre_custom;
                        if custom {
                            let auto_w = 38.0;
                            let auto_rect = Rect::from_min_size(
                                Pos2::new(right_limit - auto_w, y + 1.0),
                                Vec2::new(auto_w, 20.0),
                            );
                            let id = format!("env.auto.{key}");
                            if widgets::pill_button(
                                ui,
                                &p,
                                t,
                                &mut app.hits,
                                auto_rect,
                                PillSpec {
                                    id: &id,
                                    label: "自动",
                                    kind: PillKind::Ghost,
                                    enabled: true,
                                    tooltip: Some("清除自定义路径，恢复自动探测"),
                                },
                            ) {
                                env_clear = Some(kind);
                            }
                            right_limit = auto_rect.min.x - 4.0;
                        }
                        let pick_w = 46.0;
                        let pick_rect = Rect::from_min_size(
                            Pos2::new(right_limit - pick_w, y + 1.0),
                            Vec2::new(pick_w, 20.0),
                        );
                        let id = format!("env.pick.{key}");
                        if widgets::pill_button(
                            ui,
                            &p,
                            t,
                            &mut app.hits,
                            pick_rect,
                            PillSpec {
                                id: &id,
                                label: "选择…",
                                kind: PillKind::Ghost,
                                enabled: true,
                                tooltip: Some("选择可执行文件并写入配置（随设置保存）"),
                            },
                        ) {
                            env_pick = Some(kind);
                        }
                        right_limit = pick_rect.min.x - 4.0;
                    }
                    let path_x = card.min.x + 92.0;
                    let path_max = (right_limit - 10.0 - path_x).max(40.0);
                    p.text(
                        Pos2::new(path_x, y + 10.0),
                        Align2::LEFT_CENTER,
                        widgets::fit_text(ctx, &row.path, 11.0, path_max),
                        widgets::font(11.0),
                        if row.ok {
                            t.text_secondary
                        } else {
                            t.text_muted
                        },
                    );
                    y += 30.0;
                }
                y += 4.0;
            }
            for lines in &blocks {
                for line in lines {
                    p.text(
                        Pos2::new(card.min.x + 22.0, y + 10.0),
                        Align2::LEFT_CENTER,
                        line,
                        widgets::font(12.5),
                        t.text_secondary,
                    );
                    y += 19.0;
                }
                y += 8.0;
            }
            let btn_h = 32.0;
            let widths: Vec<f32> = modal
                .actions
                .iter()
                .map(|a| (widgets::text_width(ctx, &a.label, 12.5) + 30.0).max(66.0))
                .collect();
            let gaps = 8.0 * widths.len().saturating_sub(1) as f32;
            let total_w: f32 = widths.iter().sum::<f32>() + gaps;
            let mut ax = card.max.x - 20.0 - total_w;
            let ay = card.max.y - 16.0 - btn_h;
            for (i, act) in modal.actions.iter().enumerate() {
                let r = Rect::from_min_size(Pos2::new(ax, ay), Vec2::new(widths[i], btn_h));
                let kind = match act.kind {
                    ModalButton::Primary => PillKind::Primary,
                    ModalButton::Ghost => PillKind::Ghost,
                    ModalButton::Danger => PillKind::Danger,
                };
                let id = format!("modal.action.{i}");
                if widgets::pill_button(
                    ui,
                    &p,
                    t,
                    &mut app.hits,
                    r,
                    PillSpec {
                        id: &id,
                        label: &act.label,
                        kind,
                        enabled: true,
                        tooltip: None,
                    },
                ) {
                    chosen = Some(i);
                }
                ax += widths[i] + 8.0;
            }
            if backdrop.clicked() {
                backdrop_clicked = true;
            }
        });
    if let Some(idx) = chosen {
        if let Some(act) = modal.actions.get(idx) {
            let value = act.value.clone();
            app.modal_action(&value);
        }
    } else if let Some(kind) = env_pick {
        app.pick_tool_path(kind);
    } else if let Some(kind) = env_clear {
        app.clear_tool_override(kind);
    } else if backdrop_clicked {
        let outside = ctx.input(|i| {
            i.pointer
                .interact_pos()
                .map(|p| !card.contains(p))
                .unwrap_or(false)
        });
        if outside {
            app.modal_dismiss();
        }
    }
    Some(card)
}

fn draw_toasts(
    app: &GuiApp,
    ctx: &egui::Context,
    screen: Rect,
    footer: Rect,
    _t: &Tokens,
) -> Vec<Rect> {
    if app.toasts.is_empty() {
        return Vec::new();
    }
    let mut rects = Vec::new();
    let mut layouts: Vec<(Rect, &crate::app::Toast)> = Vec::new();
    let mut bottom = footer.min.y - 10.0;
    for toast in app.toasts.iter().rev() {
        let text_w = widgets::text_width(ctx, &toast.message, 12.0);
        let w = (text_w + 46.0).clamp(140.0, 540.0);
        let h = 38.0;
        let r = Rect::from_min_size(
            Pos2::new(screen.center().x - w * 0.5, bottom - h),
            Vec2::new(w, h),
        );
        layouts.push((r, toast));
        bottom = r.min.y - 8.0;
    }
    let dark = app.theme == ThemeMode::Dark;
    egui::Area::new(egui::Id::unique("mrz-gui-toasts"))
        .order(egui::Order::Tooltip)
        .fixed_pos(Pos2::ZERO)
        .interactable(false)
        .show(ctx, |ui| {
            let p = ui.painter().clone();
            for (r, toast) in &layouts {
                // Slide up 12 px + fade in (0.16 s) and fade out near TTL expiry.
                let tsec = toast.created.elapsed().as_secs_f32();
                let appear = (tsec / 0.16).clamp(0.0, 1.0);
                let ease = 1.0 - (1.0 - appear).powi(3);
                let ttl = toast.ttl_ms as f32 / 1000.0;
                let remain = if ttl > 0.25 {
                    ((ttl - tsec) / 0.22).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let a = ease * remain;
                let r = &r.translate(Vec2::new(0.0, (1.0 - ease) * 12.0));
                if appear < 1.0 || remain < 1.0 {
                    ctx.request_repaint();
                }
                let bg = if dark {
                    Color32::from_rgba_unmultiplied(56, 58, 66, 236)
                } else {
                    Color32::from_rgba_unmultiplied(28, 28, 32, 228)
                };
                let bg = widgets::fade_color(bg, a);
                p.add(
                    egui::Shadow {
                        offset: [0, 8],
                        blur: 22,
                        spread: 0,
                        color: Color32::from_rgba_unmultiplied(0, 0, 0, (90.0 * a) as u8),
                    }
                    .as_shape(*r, Tokens::pill()),
                );
                p.rect_filled(*r, Tokens::pill(), bg);
                p.rect_stroke(
                    *r,
                    Tokens::pill(),
                    Stroke::new(
                        1.0,
                        Color32::from_rgba_unmultiplied(255, 255, 255, (40.0 * a) as u8),
                    ),
                    StrokeKind::Inside,
                );
                let (icon, color) = match toast.level.as_str() {
                    "ok" => (Some(Icon::Check), Color32::from_rgb(48, 209, 88)),
                    "warn" => (Some(Icon::Alert), Color32::from_rgb(255, 159, 10)),
                    "err" => (Some(Icon::Alert), Color32::from_rgb(255, 69, 58)),
                    _ => (None, Color32::from_rgb(100, 210, 255)),
                };
                let color = widgets::fade_color(color, a);
                let ic = Pos2::new(r.min.x + 22.0, r.center().y);
                if let Some(icon) = icon {
                    widgets::draw_icon(&p, icon, ic, 15.0, color);
                } else {
                    p.circle_filled(ic, 4.5, color);
                }
                let text = widgets::fit_text(ctx, &toast.message, 12.0, r.width() - 46.0);
                p.text(
                    Pos2::new(r.min.x + 38.0, r.center().y),
                    Align2::LEFT_CENTER,
                    text,
                    widgets::font(12.0),
                    widgets::fade_color(Color32::from_rgb(245, 245, 247), a),
                );
                rects.push(*r);
            }
        });
    rects
}
