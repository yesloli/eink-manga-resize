//! Node 31: novel-specific inspector panel (屏幕与版心, ratio band, column
//! slider), calibration test-page generation, screenshot recognition, the
//! debounced novel rescan and the novel scan columns — all headless with an
//! injected FakeDialogs provider (no window, no real dialogs).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, RawInput};
use mrz_core::env_tools::ToolEnv;
use mrz_gui::app::SizeField;
use mrz_gui::dialogs::{DialogCall, FakeDialogs};
use mrz_gui::ui::{WIN_H, WIN_W};
use mrz_gui::view;
use mrz_gui::{GuiApp, ThemeMode};
use serde_json::Value;

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!(
            "mrz_gui_n31_{}_{}_{}",
            std::process::id(),
            tag,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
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

fn copy_fixture(td: &TempDir, name: &str) -> PathBuf {
    let dir = td.path().join("books");
    fs::create_dir_all(&dir).unwrap();
    let dst = dir.join(name);
    fs::copy(repo_root().join("fixtures/epubs").join(name), &dst).unwrap();
    dst
}

fn new_app(td: &TempDir, cfg: &str) -> (GuiApp, egui::Context, Arc<FakeDialogs>) {
    let cfg_path = td.path().join("config.json");
    if !cfg.is_empty() {
        fs::write(&cfg_path, cfg).unwrap();
    }
    let fake = Arc::new(FakeDialogs::new());
    let mut app = GuiApp::new_headless(cfg_path, fixture_tools()).with_dialogs(fake.clone());
    let (ctx, _) = mrz_gui::new_headless_context(ThemeMode::Light, true);
    let report = app.attach(&ctx, true);
    assert!(report.cjk_ok);
    (app, ctx, fake)
}

fn frame_with(app: &mut GuiApp, ctx: &egui::Context, events: Vec<Event>) {
    let mut input: RawInput = mrz_gui::headless_input(WIN_W, WIN_H);
    input.events = events;
    let out = app.run_frame(ctx, input);
    assert!(!out.shapes.is_empty());
}

fn frame(app: &mut GuiApp, ctx: &egui::Context) {
    frame_with(app, ctx, vec![]);
}

fn press_event(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::default(),
    }
}

fn click(app: &mut GuiApp, ctx: &egui::Context, pos: Pos2) {
    frame_with(
        app,
        ctx,
        vec![Event::PointerMoved(pos), press_event(pos, true)],
    );
    frame_with(app, ctx, vec![press_event(pos, false)]);
    frame(app, ctx);
}

fn press_key(app: &mut GuiApp, ctx: &egui::Context, key: Key) {
    frame_with(
        app,
        ctx,
        vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::default(),
        }],
    );
    frame_with(
        app,
        ctx,
        vec![Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::default(),
        }],
    );
    frame(app, ctx);
}

fn type_text(app: &mut GuiApp, ctx: &egui::Context, text: &str) {
    frame_with(app, ctx, vec![Event::Text(text.to_owned())]);
    frame(app, ctx);
}

fn saved_cfg(td: &TempDir) -> Value {
    let text = fs::read_to_string(td.path().join("config.json")).expect("config.json saved");
    serde_json::from_str(&text).expect("config json")
}

fn hit_center(app: &GuiApp, id: &str) -> Pos2 {
    app.hits
        .rect(id)
        .unwrap_or_else(|| panic!("missing hit {id}; have {:?}", app.hits.ids()))
        .center()
}

#[test]
fn novel_card_binds_config_ranges_and_column_slider() {
    let td = TempDir::new("card");
    let (mut app, ctx, _fake) = new_app(&td, r#"{"module":"novel"}"#);
    let files = vec![
        copy_fixture(&td, "ep01_basic_novel.epub"),
        copy_fixture(&td, "ep02_svg_image_only.epub"),
        copy_fixture(&td, "ep08_unrecognized_and_junk.epub"),
    ];
    assert!(app.add_paths(&files).ok);
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);

    // Inspector in novel mode: novel target card + rotate + output, no render.
    let rep = app.layout.clone().unwrap();
    let names: Vec<&str> = rep.inspector_cards.iter().map(|c| c.0.as_str()).collect();
    assert_eq!(names, vec!["target", "rotate", "output"]);
    assert!(
        rep.inspector_content_h <= rep.inspector_viewport_h + 0.5,
        "novel inspector should fit: {} / {}",
        rep.inspector_content_h,
        rep.inspector_viewport_h
    );
    assert!(
        app.hits.contains("nv.input.w")
            && app.hits.contains("nv.input.h")
            && app.hits.contains("nv.input.col")
            && app.hits.contains("nv.slider")
            && app.hits.contains("btn.gen_test")
            && app.hits.contains("btn.pick_shot")
    );
    for hidden in [
        "input.width",
        "dd.brand",
        "dd.model",
        "dd.filter",
        "render.quality",
    ] {
        assert!(
            !app.hits.contains(hidden),
            "{hidden} should be hidden in novel mode"
        );
    }
    let target_rect = rep
        .inspector_cards
        .iter()
        .find(|c| c.0 == "target")
        .unwrap()
        .1;
    assert!(
        (target_rect.h - 277.0).abs() < 0.01,
        "base novel card h={}",
        target_rect.h
    );
    for id in [
        "nv.input.w",
        "nv.input.h",
        "nv.input.col",
        "nv.slider",
        "btn.gen_test",
        "btn.pick_shot",
    ] {
        let r = app.hits.rect(id).unwrap();
        assert!(
            r.min.x >= target_rect.x - 0.5
                && r.max.x <= target_rect.x + target_rect.w + 0.5
                && r.min.y >= target_rect.y - 0.5
                && r.max.y <= target_rect.y + target_rect.h + 0.5,
            "{id} outside novel target card: {r:?} card={target_rect:?}"
        );
    }

    // Novel scan columns render the scanned values (插图页 / 混排页 / 未识别).
    assert_eq!(
        rep.table_headers,
        vec![
            "文件",
            "格式",
            "体积",
            "插图页",
            "混排页",
            "未识别",
            "状态",
            ""
        ]
    );
    for (path, expected, status) in [
        (&files[0], ("1", "1", "0"), "需处理 2 张"),
        (&files[1], ("1", "0", "0"), "需处理 1 张"),
        (&files[2], ("0", "0", "2"), "已适配"),
    ] {
        let p = path.to_string_lossy();
        let info = app.infos.get(p.as_ref()).expect("novel info");
        let model = view::row_model(&p, Some(info), "novel", false, false);
        assert_eq!(
            model.cells[2..5],
            [expected.0, expected.1, expected.2],
            "novel cells for {p}"
        );
        assert_eq!(model.cells[2], info["page"].as_i64().unwrap().to_string());
        assert_eq!(model.cells[3], info["mixed"].as_i64().unwrap().to_string());
        assert_eq!(
            model.cells[4],
            info["unrecognized"].as_i64().unwrap().to_string()
        );
        assert_eq!(model.status.text, status);
    }
    assert_eq!(
        app.infos[&files[2].to_string_lossy().into_owned()]["unrecognized"],
        2
    );

    // ---- numeric input: width 1072 (Enter commits, invalid ignored) ----
    let w_pos = hit_center(&app, "nv.input.w");
    click(&mut app, &ctx, w_pos);
    frame(&mut app, &ctx);
    assert_eq!(app.size_edit, Some((SizeField::NvWidth, String::new())));
    type_text(&mut app, &ctx, "1072");
    press_key(&mut app, &ctx, Key::Enter);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.nv_w, 1072);
    assert_eq!(saved_cfg(&td)["nv_w"], 1072);
    assert_eq!(app.engine.config().novel_target.w, 1072);
    // Column 1300 > screen 1072 -> warning, and no rescan is scheduled.
    assert_eq!(app.config_state.config.nv_col, 1300);
    assert!(
        app.novel_rescan_deadline.is_none(),
        "col>w must not schedule rescan"
    );
    frame(&mut app, &ctx);
    let rep = app.layout.clone().unwrap();
    let target_rect = rep
        .inspector_cards
        .iter()
        .find(|c| c.0 == "target")
        .unwrap()
        .1;
    assert!(
        (target_rect.h - 295.0).abs() < 0.01,
        "warn card h={}",
        target_rect.h
    );
    assert!(view::novel_view(1072, 1920, 1300, true, 2).warn);

    // Starting a run is rejected while col > w.
    let preview = hit_center(&app, "btn.preview");
    click(&mut app, &ctx, preview);
    frame(&mut app, &ctx);
    assert!(!app.busy && !app.engine.is_busy());
    assert!(app
        .toasts
        .iter()
        .any(|t| t.message == "版心宽不能大于屏幕宽，先调整一下" && t.level == "warn"));

    // Invalid height 150 is ignored; 1448 commits.
    let h_pos = hit_center(&app, "nv.input.h");
    click(&mut app, &ctx, h_pos);
    type_text(&mut app, &ctx, "150");
    press_key(&mut app, &ctx, Key::Enter);
    assert_eq!(app.config_state.config.nv_h, 1920);
    click(&mut app, &ctx, h_pos);
    type_text(&mut app, &ctx, "1448");
    press_key(&mut app, &ctx, Key::Enter);
    assert_eq!(app.config_state.config.nv_h, 1448);
    assert_eq!(saved_cfg(&td)["nv_h"], 1448);

    // Column input: 0/20001 ignored; 960 valid and now schedules a rescan.
    let col_pos = hit_center(&app, "nv.input.col");
    click(&mut app, &ctx, col_pos);
    type_text(&mut app, &ctx, "0");
    press_key(&mut app, &ctx, Key::Enter);
    assert_eq!(app.config_state.config.nv_col, 1300);
    click(&mut app, &ctx, col_pos);
    type_text(&mut app, &ctx, "20001");
    press_key(&mut app, &ctx, Key::Enter);
    assert_eq!(app.config_state.config.nv_col, 1300);
    click(&mut app, &ctx, col_pos);
    type_text(&mut app, &ctx, "960");
    press_key(&mut app, &ctx, Key::Enter);
    assert_eq!(app.config_state.config.nv_col, 960);
    assert!(
        app.novel_rescan_deadline.is_some(),
        "col<=w schedules rescan"
    );
    assert_eq!(app.engine.config().novel_target.column, 960);
    assert_eq!(app.engine.config().novel_target.h, 1448);
    // Debounced rescan fires via tick_timers and refreshes infos.
    let before: Vec<(String, Value)> = app
        .infos
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    assert!(!before.is_empty());
    app.tick_timers(Instant::now() + Duration::from_secs(2));
    app.wait_idle();
    frame(&mut app, &ctx);
    assert!(app.novel_rescan_deadline.is_none());
    assert_eq!(app.infos.len(), 3);
    assert!(app.infos.values().all(|i| i.get("page").is_some()));
    assert_eq!(app.files.len(), 3);

    // Column slider clamps to 200..=screen width.
    assert!(app.set_novel_col_slider(5000));
    assert_eq!(app.config_state.config.nv_col, 1072);
    assert!(app.set_novel_col_slider(10));
    assert_eq!(app.config_state.config.nv_col, 200);
    // Clicking the slider at its centre maps to mid-range (~636).
    frame(&mut app, &ctx);
    let sr = app.hits.rect("nv.slider").unwrap();
    click(&mut app, &ctx, sr.center());
    frame(&mut app, &ctx);
    let col = app.config_state.config.nv_col;
    assert!((600..=680).contains(&col), "slider click col={col}");

    // ---- rotation card routes to nv_rot_on / nv_rot in novel mode ----
    let spread_before = app.config_state.config.rotate_spread;
    let rot_pos = hit_center(&app, "rot.toggle");
    click(&mut app, &ctx, rot_pos);
    frame(&mut app, &ctx);
    assert!(!app.config_state.config.nv_rot_on);
    assert_eq!(app.config_state.config.rotate_spread, spread_before);
    assert!(!app.engine.config().novel_target.rot_on);
    assert!(!app.hits.get("rot.dir.cw").unwrap().enabled);
    let cw = hit_center(&app, "rot.dir.cw");
    click(&mut app, &ctx, cw);
    assert_eq!(app.config_state.config.nv_rot, 2, "disabled dir ignored");
    click(&mut app, &ctx, rot_pos);
    frame(&mut app, &ctx);
    assert!(app.config_state.config.nv_rot_on);
    assert!(app.hits.get("rot.dir.cw").unwrap().enabled);
    click(&mut app, &ctx, cw);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.nv_rot, 1);
    assert_eq!(app.engine.config().novel_target.rot_dir, 1);
    let ccw = hit_center(&app, "rot.dir.ccw");
    click(&mut app, &ctx, ccw);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.nv_rot, 2);
    assert_eq!(app.engine.config().novel_target.rot_dir, 2);
    assert!(saved_cfg(&td)["nv_rot"].as_i64() == Some(2));

    // Width too small is rejected by the setters directly too.
    assert!(!app.set_novel_width(199));
    assert!(!app.set_novel_width(20001));
    assert!(!app.set_novel_height(199));
    assert!(!app.set_novel_col(0));
    assert!(app.set_novel_width(200));
    assert_eq!(app.config_state.config.nv_w, 200);
}

#[test]
fn calibration_test_page_save_dialog_modal_and_busy_guard() {
    let td = TempDir::new("gen");
    let (mut app, ctx, fake) = new_app(&td, r#"{"module":"novel"}"#);
    frame(&mut app, &ctx);

    // Cancel -> nothing happens.
    fake.push_save(None);
    let gen = hit_center(&app, "btn.gen_test");
    click(&mut app, &ctx, gen);
    frame(&mut app, &ctx);
    assert!(app.modal.is_none());
    assert!(fake.calls().iter().any(|c| matches!(
        c,
        DialogCall::SaveFile(dir, name)
            if dir.is_empty() && name == mrz_core::calib_page::TEST_EPUB_NAME
    )));

    // Busy guard (real runs make app.busy true via pump_events): no dialog,
    // warning toast.
    app.busy = true;
    let calls_before = fake.calls().len();
    app.on_gen_test_page();
    assert_eq!(fake.calls().len(), calls_before);
    assert!(app
        .toasts
        .iter()
        .any(|t| t.message == "正在忙，稍后再试" && t.level == "warn"));
    app.busy = false;
    frame(&mut app, &ctx);

    // Save path without ".epub" gets the suffix appended; modal shows path+guide.
    let raw = td.path().join("屏幕标定测试_自动");
    fake.push_save(Some(raw.clone()));
    click(&mut app, &ctx, gen);
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    let expected = raw.with_file_name("屏幕标定测试_自动.epub");
    assert!(expected.is_file(), "generated epub missing at {expected:?}");
    let saved_size = fs::metadata(&expected).unwrap().len();
    assert!(saved_size > 200);
    let modal = app.modal.clone().expect("generated modal");
    assert!(
        modal.title.starts_with("标定测试页已生成（") && modal.title.ends_with(" KB）"),
        "{}",
        modal.title
    );
    assert_eq!(
        modal
            .actions
            .iter()
            .map(|a| a.label.as_str())
            .collect::<Vec<_>>(),
        vec!["知道了"]
    );
    assert!(modal.body.iter().any(|p| p == "已保存到："));
    assert!(modal
        .body
        .iter()
        .any(|p| p.contains("屏幕标定测试_自动.epub")));
    assert!(
        modal.body.len() >= 3,
        "guide lines expected in modal body: {:?}",
        modal.body
    );
    assert!(app
        .logs
        .iter()
        .any(|l| l.msg.starts_with("已生成标定测试页：") && l.level == "ok"));
    let rep = app.layout.clone().unwrap();
    assert!(rep.modal.is_some(), "modal rect reported");
    assert!(app.hits.contains("modal.action.0"));

    // Clicking outside the modal card dismisses it without triggering the
    // underlying 生成 reading page button again.
    let calls_before = fake.calls().len();
    click(&mut app, &ctx, gen);
    frame(&mut app, &ctx);
    assert!(app.modal.is_none(), "backdrop click dismisses modal");
    assert_eq!(
        fake.calls().len(),
        calls_before,
        "underlying button must not fire"
    );
    assert!(app.layout.clone().unwrap().modal.is_none());

    // Modal button "知道了" closes it; Esc dismisses too.
    fake.push_save(Some(td.path().join("b.epub")));
    click(&mut app, &ctx, gen);
    frame(&mut app, &ctx);
    assert!(app.modal.is_some());
    let ok = hit_center(&app, "modal.action.0");
    click(&mut app, &ctx, ok);
    frame(&mut app, &ctx);
    assert!(app.modal.is_none());
    fake.push_save(Some(td.path().join("c.epub")));
    click(&mut app, &ctx, gen);
    frame(&mut app, &ctx);
    assert!(app.modal.is_some());
    press_key(&mut app, &ctx, Key::Escape);
    frame(&mut app, &ctx);
    assert!(app.modal.is_none());

    // Unwritable destination -> error toast + log, no modal.
    let bad = td.path().join("no_such_dir").join("x.epub");
    fake.push_save(Some(bad));
    click(&mut app, &ctx, gen);
    frame(&mut app, &ctx);
    assert!(app.modal.is_none());
    assert!(app.toasts.iter().any(|t| t.level == "err"));
    assert!(app.logs.iter().any(|l| l.level == "err"));
}

#[test]
fn pick_shot_recognizes_fills_config_and_reports_failures() {
    let td = TempDir::new("shot");
    let (mut app, ctx, fake) = new_app(&td, r#"{"module":"novel"}"#);
    let book = copy_fixture(&td, "ep01_basic_novel.epub");
    assert!(app.add_paths(&[book]).ok);
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    let base_info = app.infos.values().next().cloned().unwrap();

    let shot_ok = repo_root().join("fixtures/calib/shot_ok_1072x1448.png");
    fake.push_image(Some(shot_ok.clone()));
    let pick = hit_center(&app, "btn.pick_shot");
    click(&mut app, &ctx, pick);
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    // 1072x1448 screen, column 952.
    assert_eq!(app.config_state.config.nv_w, 1072);
    assert_eq!(app.config_state.config.nv_h, 1448);
    assert_eq!(app.config_state.config.nv_col, 952);
    assert_eq!(saved_cfg(&td)["nv_w"], 1072);
    assert_eq!(app.engine.config().novel_target.w, 1072);
    assert_eq!(app.engine.config().novel_target.column, 952);
    assert!(fake
        .calls()
        .iter()
        .any(|c| matches!(c, DialogCall::PickImage(_))));
    let cr = app.calib_result.clone().expect("calib result box");
    assert_eq!(
        cr.head,
        "已识别：屏幕 1072×1448，版心 952 px（占屏宽 88.8%）"
    );
    assert!(cr.warn.is_none());
    assert!(app.modal.is_none());
    assert!(app
        .logs
        .iter()
        .any(|l| l.msg == "截图识别：屏幕 1072×1448，版心 952（88.8%）" && l.level == "ok"));
    assert!(app
        .toasts
        .iter()
        .any(|t| t.message == "已识别并填入：1072×1448，版心 952" && t.level == "ok"));
    assert!(
        app.novel_rescan_deadline.is_some(),
        "calibration schedules a novel rescan"
    );
    // The calib result box grows the target card and stays inside the inspector.
    let rep = app.layout.clone().unwrap();
    let target = rep
        .inspector_cards
        .iter()
        .find(|c| c.0 == "target")
        .unwrap()
        .1;
    assert!(
        target.h > 277.0 + 30.0,
        "calib box should add height: {target:?}"
    );
    assert!(rep.inspector_content_h <= rep.inspector_viewport_h + 0.5);
    // Debounced rescan refreshes the novel scan with the new target.
    app.tick_timers(Instant::now() + Duration::from_secs(2));
    app.wait_idle();
    frame(&mut app, &ctx);
    assert_eq!(app.infos.len(), 1);
    let _ = base_info;

    // Warn case: stretched shot -> ok + warn, toast level warn, result box warn.
    let shot_warn = repo_root().join("fixtures/calib/shot_stretched_1000x1400.png");
    fake.push_image(Some(shot_warn));
    frame(&mut app, &ctx);
    let pick = hit_center(&app, "btn.pick_shot");
    click(&mut app, &ctx, pick);
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.nv_w, 1000);
    assert_eq!(app.config_state.config.nv_h, 1400);
    assert_eq!(app.config_state.config.nv_col, 800);
    let cr = app.calib_result.clone().unwrap();
    assert!(cr.warn.is_some(), "stretched shot carries a warning");
    assert!(app
        .toasts
        .iter()
        .any(|t| t.message == "已识别并填入：1000×1400，版心 800" && t.level == "warn"));

    // Failure: blank screenshot -> "没能识别这张截图" modal, config unchanged.
    let w_before = app.config_state.config.nv_w;
    let shot_bad = repo_root().join("fixtures/calib/shot_blank_1000x1400.png");
    fake.push_image(Some(shot_bad));
    frame(&mut app, &ctx);
    let pick = hit_center(&app, "btn.pick_shot");
    click(&mut app, &ctx, pick);
    frame(&mut app, &ctx);
    let modal = app.modal.clone().expect("failure modal");
    assert_eq!(modal.title, "没能识别这张截图");
    assert!(modal.body[0].contains("找不到黑色横条"), "{:?}", modal.body);
    assert!(modal.body[1].contains("屏幕标定测试.epub"));
    assert_eq!(modal.actions.len(), 1);
    assert_eq!(app.config_state.config.nv_w, w_before);
    assert!(app
        .logs
        .iter()
        .any(|l| l.msg.starts_with("截图识别失败：") && l.level == "warn"));
    // Dismiss with 知道了.
    let ok = hit_center(&app, "modal.action.0");
    click(&mut app, &ctx, ok);
    frame(&mut app, &ctx);
    assert!(app.modal.is_none());

    // Busy guard + cancel path.
    app.busy = true;
    let calls_before = fake.calls().len();
    app.on_pick_shot();
    assert_eq!(fake.calls().len(), calls_before);
    app.busy = false;
    frame(&mut app, &ctx);
    fake.push_image(None);
    let pick = hit_center(&app, "btn.pick_shot");
    click(&mut app, &ctx, pick);
    frame(&mut app, &ctx);
    assert!(app.modal.is_none());

    // Switching module clears the result box (Studio hides #calibResult).
    app.set_module("comic");
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    assert!(app.calib_result.is_none());
    let names: Vec<String> = app
        .layout
        .clone()
        .unwrap()
        .inspector_cards
        .iter()
        .map(|c| c.0.clone())
        .collect();
    assert_eq!(names, vec!["target", "rotate", "render", "output"]);
}
