//! Node 28: layout metrics & static-data rendering at 1284×944 (headless).
//!
//! Everything runs in a headless egui context (no window). Layout rectangles
//! are read back from `GuiApp::layout` after a frame; optional JSON report is
//! written when `MRZ_GUI_LAYOUT_REPORT` is set.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, RawInput};
use mrz_core::env_tools::ToolEnv;
use mrz_gui::ui::{LayoutReport, MIN_H, MIN_W, WIN_H, WIN_W};
use mrz_gui::view;
use mrz_gui::{GuiApp, ThemeMode};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("mrz_gui_n28_{}_{}_{}", std::process::id(), tag, n));
        fs::create_dir_all(&p).unwrap();
        Self(p)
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

fn fixture_tools() -> ToolEnv {
    ToolEnv {
        ffmpeg: "C:\\fixtures\\ffmpeg.exe".to_owned(),
        calibre: "C:\\fixtures\\ebook-convert.exe".to_owned(),
        pdf: true,
        pdfium: None,
    }
}

fn frame(app: &mut GuiApp, ctx: &egui::Context, w: f32, h: f32, events: Vec<Event>) {
    let mut input: RawInput = mrz_gui::headless_input(w, h);
    input.events = events;
    let out = app.run_frame(ctx, input);
    assert!(!out.shapes.is_empty(), "frame produced no shapes");
}

fn press(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::default(),
    }
}

/// Simulate a mouse click at `pos` and run one settling frame.
fn click(app: &mut GuiApp, ctx: &egui::Context, w: f32, h: f32, pos: Pos2) {
    frame(
        app,
        ctx,
        w,
        h,
        vec![Event::PointerMoved(pos), press(pos, true)],
    );
    frame(app, ctx, w, h, vec![press(pos, false)]);
    frame(app, ctx, w, h, vec![]);
}

fn setup_app(td: &TempDir, cfg: &str) -> GuiApp {
    let cfg_path = td.path().join("config.json");
    if !cfg.is_empty() {
        fs::write(&cfg_path, cfg).unwrap();
    }
    let mut app = GuiApp::new_headless(cfg_path, fixture_tools());
    let ctx = egui::Context::default();
    let report = app.attach(&ctx, true);
    assert!(report.cjk_ok, "{report:?}");
    app
}

/// Copy the 7 fixture EPUBs used by the static layout sample into `in/`.
fn prepare_sample(app: &mut GuiApp, td: &TempDir) -> PathBuf {
    let input = td.path().join("in");
    fs::create_dir_all(&input).unwrap();
    for name in [
        "ep01_basic_novel.epub",
        "ep02_svg_image_only.epub",
        "ep03_gallery_min_side.epub",
        "ep04_mixed_rules.epub",
        "ep10_comic_point.epub",
        "ep11_comic_text.epub",
        "ep12_no_images.epub",
    ] {
        fs::copy(
            repo_root().join("fixtures/epubs").join(name),
            input.join(name),
        )
        .unwrap();
    }
    let res = app.add_paths(std::slice::from_ref(&input));
    assert!(res.ok, "{res:?}");
    app.wait_idle();
    input
}

fn inside(inner: [f32; 4], outer: [f32; 4]) -> bool {
    let eps = 0.6;
    inner[0] >= outer[0] - eps
        && inner[1] >= outer[1] - eps
        && inner[0] + inner[2] <= outer[0] + outer[2] + eps
        && inner[1] + inner[3] <= outer[1] + outer[3] + eps
}

fn rf(r: mrz_gui::ui::RectF) -> [f32; 4] {
    [r.x, r.y, r.w, r.h]
}

fn assert_layout_contained(report: &LayoutReport, w: f32, h: f32) {
    let screen = [0.0, 0.0, w, h];
    assert!(
        inside(rf(report.topbar), screen),
        "topbar {:?}",
        report.topbar
    );
    assert!(inside(rf(report.list), screen), "list {:?}", report.list);
    assert!(inside(rf(report.log), screen), "log {:?}", report.log);
    assert!(inside(rf(report.inspector), screen), "inspector");
    assert!(inside(rf(report.footer), screen), "footer");
    assert_eq!(rf(report.screen), screen);
    // Major regions do not overlap.
    assert!(
        report.list.x + report.list.w <= report.inspector.x + 0.01,
        "list overlaps inspector"
    );
    assert!(report
        .stats
        .map(|s| s.y + s.h <= report.list.y + 0.01)
        .unwrap_or(true));
    assert!(report.list.y + report.list.h <= report.log.y + 0.01);
    assert!(report.topbar.y + report.topbar.h <= report.list.y + 0.01);
    assert!(report.log.y + report.log.h <= report.footer.y + 0.01);
    let fits = report.inspector_content_h <= report.inspector_viewport_h + 0.5;
    for c in &report.inspector_cards {
        assert!(
            (c.1.x - report.inspector.x).abs() < 0.01 && (c.1.w - report.inspector.w).abs() < 0.01,
            "card {} must share the inspector column: {:?}",
            c.0,
            c.1
        );
        if fits {
            assert!(
                c.1.y + c.1.h <= report.inspector.y + report.inspector.h + 0.5,
                "card {} outside inspector viewport: {:?}",
                c.0,
                c.1
            );
        }
    }
    if !report.inspector_cards.is_empty() {
        let last = report.inspector_cards.last().unwrap().1;
        assert!(
            ((last.y + last.h) - (report.inspector.y + report.inspector_content_h)).abs() < 0.5,
            "content height must match the stacked cards"
        );
    }

    for c in &report.stat_cards {
        assert!(inside(rf(*c), rf(report.stats.unwrap())), "stat card {c:?}");
    }
}

#[test]
fn layout_at_1284x944_fits_without_scroll_and_has_all_sections() {
    let td = TempDir::new("full");
    let mut app = setup_app(&td, "");
    let (ctx, _) = mrz_gui::new_headless_context(ThemeMode::Light, true);
    app.attach(&ctx, true);
    prepare_sample(&mut app, &td);

    // Two frames so scroll areas settle their measured sizes.
    frame(&mut app, &ctx, WIN_W, WIN_H, vec![]);
    frame(&mut app, &ctx, WIN_W, WIN_H, vec![]);
    let report = app.layout.clone().expect("layout report");

    assert_eq!(rf(report.screen), [0.0, 0.0, 1284.0, 944.0]);
    assert!(!report.min_size);

    // Top bar: floating 56px pill spanning 16..1268.
    assert_eq!(rf(report.topbar), [16.0, 12.0, 1252.0, 56.0]);

    // Three equal overview cards.
    assert_eq!(report.stat_cards.len(), 3);
    let w0 = report.stat_cards[0].w;
    for c in &report.stat_cards {
        assert!((c.w - w0).abs() < 0.01, "stat card widths differ");
        assert!((c.h - 72.0).abs() < 0.01);
    }
    // Left column 16..898 (882 wide), right inspector 356 wide at x=912.
    assert_eq!(report.list.x, 16.0);
    assert!(
        (report.list.w - 882.0).abs() < 0.01,
        "list w={}",
        report.list.w
    );
    assert_eq!(report.inspector.x, 912.0);
    assert_eq!(report.inspector.w, 356.0);
    assert_eq!(report.inspector.y, 78.0);
    assert!((report.inspector.h - 800.0).abs() < 0.01);

    // Footer at the bottom.
    assert_eq!(rf(report.footer), [16.0, 888.0, 1252.0, 44.0]);

    // Inspector: 4 cards stacked with 10px gaps; fits at 1284x944.
    let names: Vec<&str> = report
        .inspector_cards
        .iter()
        .map(|c| c.0.as_str())
        .collect();
    assert_eq!(names, vec!["target", "rotate", "render", "output"]);
    for pair in report.inspector_cards.windows(2) {
        let gap = pair[1].1.y - (pair[0].1.y + pair[0].1.h);
        assert!((gap - 10.0).abs() < 0.01, "card gap {gap}");
        assert_eq!(pair[0].1.x, 912.0);
        assert_eq!(pair[0].1.w, 356.0);
    }
    assert!(
        !report
            .inspector_content_h
            .gt(&(report.inspector_viewport_h + 0.5)),
        "inspector should fit at 1284x944: content {} vs viewport {}",
        report.inspector_content_h,
        report.inspector_viewport_h
    );
    for c in &report.inspector_cards {
        assert!(c.1.y + c.1.h <= report.inspector.y + report.inspector.h + 0.5);
    }

    // File table: 7 rows * 52 = 364 <= viewport (fits, no scroll needed).
    assert_eq!(report.row_count, 7);
    assert!(!report.empty);
    assert_eq!(report.row_height, 52.0);
    assert!((report.file_content_h - 364.0).abs() < 0.01);
    assert!(
        report.file_content_h <= report.file_viewport_h + 0.5,
        "file table should fit: {} vs {}",
        report.file_content_h,
        report.file_viewport_h
    );
    assert!(report.table_head.is_some() && report.table_body.is_some());

    // Log panel expanded: 150px card; body positive; content measured.
    assert!(report.log_expanded);
    assert_eq!(report.log.h, 150.0);
    assert!(report.log_content_h > 0.0);
    assert!(report.log_body.h > 0.0);

    assert_layout_contained(&report, WIN_W, WIN_H);

    // Hit targets: all expected ids exist, are within screen and non-empty.
    for id in [
        "btn.add_files",
        "btn.add_folder",
        "btn.clear",
        "btn.theme",
        "btn.env",
        "mode.comic",
        "mode.novel",
        "btn.log_toggle",
        "dd.brand",
        "dd.model",
        "target.mode.auto",
        "target.mode.manual",
        "rot.toggle",
        "rot.dir.cw",
        "rot.dir.ccw",
        "dd.filter",
        "render.quality",
        "out.mode.same",
        "out.mode.custom",
        "out.mode.inplace",
        "out.overwrite",
        "out.subdirs",
        "btn.preview",
        "btn.apply",
        "row.0",
        "row.6",
        "row.0.remove",
    ] {
        let e = app
            .hits
            .get(id)
            .unwrap_or_else(|| panic!("missing hit id {id}; have {:?}", app.hits.ids()));
        assert!(e.rect.width() > 0.0 && e.rect.height() > 0.0, "{id}");
        let r = e.rect;
        assert!(
            r.min.x >= 0.0 && r.min.y >= 0.0 && r.max.x <= WIN_W + 4.0 && r.max.y <= WIN_H + 4.0,
            "hit {id} out of screen: {r:?}"
        );
    }
    assert!(report.hit_count >= 28, "hit_count={}", report.hit_count);
    // Task buttons are wired in node 32: enabled with a loaded list & idle.
    assert!(app.hits.get("btn.preview").unwrap().enabled);
    assert!(app.hits.get("btn.apply").unwrap().enabled);
    assert!(!app.hits.contains("btn.stop"), "stop only while busy");
    assert!(
        !app.hits.contains("btn.open_out"),
        "open-dir link only after a run"
    );
    assert!(app.hits.get("btn.add_files").unwrap().enabled);
    // Top bar controls don't overlap each other.
    let add = app.hits.rect("btn.add_files").unwrap();
    let folder = app.hits.rect("btn.add_folder").unwrap();
    let clear = app.hits.rect("btn.clear").unwrap();
    let theme = app.hits.rect("btn.theme").unwrap();
    let env = app.hits.rect("btn.env").unwrap();
    let seg = app
        .hits
        .rect("mode.novel")
        .unwrap()
        .union(app.hits.rect("mode.comic").unwrap());
    assert!(env.max.x <= theme.min.x + 0.01);
    assert!(theme.max.x <= clear.min.x + 0.01);
    assert!(clear.max.x <= folder.min.x + 0.01);
    assert!(folder.max.x <= add.min.x + 0.01);
    assert!(
        seg.max.x <= env.min.x + 0.01,
        "mode switch overlaps env pill"
    );

    // Optional JSON report export.
    if let Ok(path) = std::env::var("MRZ_GUI_LAYOUT_REPORT") {
        let path = PathBuf::from(path);
        let path = if path.is_relative() {
            repo_root().join(path)
        } else {
            path
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let mut doc = report.to_json();
        doc["hits"] = serde_json::Value::Array(
            app.hits
                .ids()
                .iter()
                .filter_map(|id| {
                    app.hits.get(id).map(|e| {
                        serde_json::json!({
                            "id": id,
                            "x": (e.rect.min.x * 100.0).round() / 100.0,
                            "y": (e.rect.min.y * 100.0).round() / 100.0,
                            "w": (e.rect.width() * 100.0).round() / 100.0,
                            "h": (e.rect.height() * 100.0).round() / 100.0,
                            "enabled": e.enabled,
                            "label": e.label,
                        })
                    })
                })
                .collect(),
        );
        fs::write(&path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    }
}

#[test]
fn static_fixture_data_renders_studio_counts_and_rows() {
    let td = TempDir::new("static");
    let mut app = setup_app(&td, "");
    let (ctx, _) = mrz_gui::new_headless_context(ThemeMode::Light, true);
    app.attach(&ctx, true);
    prepare_sample(&mut app, &td);
    frame(&mut app, &ctx, WIN_W, WIN_H, vec![]);
    let report = app.layout.clone().unwrap();

    // 7 fixture books: 4 need work, 1 point-perfect, 1 text, 1 broken.
    let st = view::compute_stats(
        &app.files,
        &app.infos,
        "comic",
        app.tool_env.calibre.is_empty(),
    );
    assert_eq!(
        (st.total, st.need, st.ok, st.text, st.bad, st.kf8),
        (7, 4, 1, 1, 1, 0)
    );
    assert_eq!(
        view::toolbar_subtitle(&st, true, "comic"),
        "7 本书 · 4 本待处理 · 文字版 1 本 · 失败 1 本"
    );
    let (summary, tone) = view::scan_summary_text(&st, true, "comic");
    assert_eq!(
        summary,
        "扫描完成：需处理 4 本 · 点对点 1 本 · 文字版 1 本 · 失败 1 本"
    );
    assert_eq!(tone, view::Tone::Danger);

    // Row labels recorded in the hit map match the scanned file names in order.
    assert_eq!(report.row_count, 7);
    let first = app.hits.get("row.0").unwrap();
    assert_eq!(first.label, "ep01_basic_novel.epub");
    let labels: Vec<String> = (0..7)
        .map(|i| app.hits.get(&format!("row.{i}")).unwrap().label.clone())
        .collect();
    assert_eq!(
        labels,
        vec![
            "ep01_basic_novel.epub",
            "ep02_svg_image_only.epub",
            "ep03_gallery_min_side.epub",
            "ep04_mixed_rules.epub",
            "ep10_comic_point.epub",
            "ep11_comic_text.epub",
            "ep12_no_images.epub",
        ]
    );
    // Row models for the sample carry the expected status pills.
    let module = app.config_state.config.module.clone();
    let no_cal = app.tool_env.calibre.is_empty();
    let row = |i: usize| {
        view::row_model(
            &app.files[i],
            app.infos.get(&app.files[i]),
            &module,
            no_cal,
            false,
        )
    };
    assert_eq!(row(0).status.text, "需放大");
    assert_eq!(row(4).status.text, "点对点");
    assert_eq!(row(4).status.tone, view::Tone::Success);
    assert_eq!(row(5).status.text, "文字版");
    assert_eq!(row(5).cells, vec!["EPUB", "—", "—", "—"]);
    assert_eq!(row(6).status.text, "读取失败");
    assert_eq!(row(6).status.tone, view::Tone::Danger);

    // Log panel collapsed / expanded via its real button hit rect.
    assert!(app.log_expanded);
    let toggle = app.hits.rect("btn.log_toggle").unwrap().center();
    click(&mut app, &ctx, WIN_W, WIN_H, toggle);
    frame(&mut app, &ctx, WIN_W, WIN_H, vec![]);
    let collapsed = app.layout.clone().unwrap();
    assert!(
        !app.log_expanded,
        "clicking the log chevron collapses the log"
    );
    assert_eq!(collapsed.log.h, 44.0);
    assert_eq!(collapsed.log_content_h, 0.0);
    assert_layout_contained(&collapsed, WIN_W, WIN_H);
    // Collapsing gives the file card more room.
    assert!(collapsed.list.h > report.list.h);

    let toggle = app.hits.rect("btn.log_toggle").unwrap().center();
    click(&mut app, &ctx, WIN_W, WIN_H, toggle);
    frame(&mut app, &ctx, WIN_W, WIN_H, vec![]);
    assert!(app.log_expanded);

    // Theme toggle (real button) switches tokens and keeps the layout valid.
    let theme_btn = app.hits.rect("btn.theme").unwrap().center();
    click(&mut app, &ctx, WIN_W, WIN_H, theme_btn);
    frame(&mut app, &ctx, WIN_W, WIN_H, vec![]);
    assert_eq!(app.theme, ThemeMode::Dark);
    assert_eq!(ctx.theme(), egui::Theme::Dark);
    let dark = app.layout.clone().unwrap();
    assert_layout_contained(&dark, WIN_W, WIN_H);
}

#[test]
fn layout_min_size_1040x700_scrolls_instead_of_overflowing() {
    let td = TempDir::new("min");
    let mut app = setup_app(&td, "");
    let (ctx, _) = mrz_gui::new_headless_context(ThemeMode::Light, true);
    app.attach(&ctx, true);
    prepare_sample(&mut app, &td);

    for _ in 0..2 {
        frame(&mut app, &ctx, MIN_W, MIN_H, vec![]);
    }
    let report = app.layout.clone().unwrap();
    assert!(report.min_size, "1040x700 is below the 1284x944 reference");
    assert_eq!(rf(report.screen), [0.0, 0.0, MIN_W, MIN_H]);
    assert_layout_contained(&report, MIN_W, MIN_H);

    // At the minimum height the inspector scrolls (content taller than viewport)
    // and cards stay inside the inspector column.
    assert!(
        report.inspector_content_h > report.inspector_viewport_h,
        "expected inspector scroll at min height: {} vs {}",
        report.inspector_content_h,
        report.inspector_viewport_h
    );
    assert!(report.inspector_viewport_h > 300.0);
    assert!(
        (report.inspector.w - 330.0).abs() < 0.01,
        "narrow inspector at min width"
    );
    assert!(report.inspector.x + report.inspector.w <= MIN_W - 16.0 + 0.01);

    // File table overflows its viewport at min height → scroll area handles it.
    assert!(
        report.file_content_h > report.file_viewport_h,
        "expected file scroll at min height: {} vs {}",
        report.file_content_h,
        report.file_viewport_h
    );
    assert!(report.file_viewport_h > 100.0);
    // No hit rect escapes the window.
    for id in [
        "btn.add_files",
        "btn.theme",
        "btn.env",
        "mode.novel",
        "btn.apply",
    ] {
        let r = app.hits.rect(id).unwrap_or_else(|| panic!("missing {id}"));
        assert!(
            r.min.x >= 0.0 && r.min.y >= 0.0 && r.max.x <= MIN_W + 4.0 && r.max.y <= MIN_H + 4.0,
            "{id} out of window: {r:?}"
        );
    }
}

#[test]
fn empty_state_buttons_and_layout_are_present_without_files() {
    let td = TempDir::new("empty");
    let mut app = setup_app(&td, "");
    let (ctx, _) = mrz_gui::new_headless_context(ThemeMode::Light, true);
    app.attach(&ctx, true);
    frame(&mut app, &ctx, WIN_W, WIN_H, vec![]);
    let report = app.layout.clone().unwrap();
    assert!(report.empty);
    assert_eq!(report.row_count, 0);
    assert!(report.stats.is_none(), "stats row hidden when empty");
    // With no files the task buttons stay disabled (node 32).
    assert!(!app.hits.get("btn.preview").unwrap().enabled);
    assert!(!app.hits.get("btn.apply").unwrap().enabled);
    assert!(report.table_head.is_none());
    assert!(app.files.is_empty());
    // Empty state replaces stats + table but keeps the log card and inspector.
    assert!(report.list.h > 600.0, "list h={}", report.list.h);
    assert_layout_contained(&report, WIN_W, WIN_H);
    // Empty-state hero buttons + top bar buttons recorded; clear is absent.
    for id in [
        "empty.add_files",
        "empty.add_folder",
        "btn.add_files",
        "btn.add_folder",
    ] {
        assert!(app.hits.contains(id), "missing {id}");
        let r = app.hits.rect(id).unwrap();
        assert!(inside(
            [r.min.x, r.min.y, r.width(), r.height()],
            [0.0, 0.0, WIN_W, WIN_H]
        ));
    }
    assert!(
        !app.hits.contains("btn.clear"),
        "clear hidden when no files"
    );
    // Stats cards are absent in the empty layout.
    assert!(report.stat_cards.is_empty());
}

/// Regression from the visible-window smoke test: with selected rows the
/// top bar shows `移除所选 (N)` and the env pill used to slide over the
/// centre mode switch. All top-bar hit rects must stay disjoint, at both the
/// default and the minimum window size.
#[test]
fn topbar_controls_stay_disjoint_with_selection_buttons() {
    let td = TempDir::new("seltop");
    let mut app = setup_app(&td, "");
    let (ctx, _) = mrz_gui::new_headless_context(ThemeMode::Light, true);
    app.attach(&ctx, true);
    prepare_sample(&mut app, &td);
    frame(&mut app, &ctx, WIN_W, WIN_H, vec![]);
    app.select_all();
    assert_eq!(app.selected_count(), 7);
    for (w, h) in [(WIN_W, WIN_H), (MIN_W, MIN_H)] {
        frame(&mut app, &ctx, w, h, vec![]);
        frame(&mut app, &ctx, w, h, vec![]);
        let ids = [
            "mode.comic",
            "mode.novel",
            "btn.env",
            "btn.theme",
            "btn.remove_selected",
            "btn.clear",
            "btn.add_folder",
            "btn.add_files",
        ];
        let rects: Vec<(&str, egui::Rect)> = ids
            .iter()
            .filter_map(|id| app.hits.rect(id).map(|r| (*id, r)))
            .collect();
        assert!(
            rects.iter().any(|(id, _)| *id == "btn.remove_selected"),
            "remove button missing at {w}x{h}"
        );
        for (i, (aid, a)) in rects.iter().enumerate() {
            assert!(
                a.min.x >= 16.0 && a.max.x <= 16.0 + 1252.0 + 0.01,
                "{aid} outside topbar at {w}x{h}: {a:?}"
            );
            for (bid, b) in &rects[i + 1..] {
                let ox = a.max.x.min(b.max.x) - a.min.x.max(b.min.x);
                let oy = a.max.y.min(b.max.y) - a.min.y.max(b.min.y);
                assert!(
                    ox <= 0.5 || oy <= 0.5,
                    "{aid} overlaps {bid} at {w}x{h}: {a:?} vs {b:?}"
                );
            }
        }
        // The env pill collapses to the compact dot form when crowded.
        if w == WIN_W {
            let env = app.hits.rect("btn.env").expect("env pill");
            assert!(
                env.width() <= 50.0,
                "env pill should be compact, got {env:?}"
            );
        }
    }
}
