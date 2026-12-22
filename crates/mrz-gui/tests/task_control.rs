//! Node 32: output panel, task control, modals, toasts and environment
//! modal — all headless with injected fake dialogs / URL opener / redetect
//! probe so nothing ever opens a window, dialog, browser or Explorer.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, RawInput};
use mrz_core::env_tools::ToolEnv;
use mrz_gui::app::{comic_target_from_config, EnvRow, ModalKind, CALIBRE_URL};
use mrz_gui::dialogs::FakeDialogs;
use mrz_gui::ui::{WIN_H, WIN_W};
use mrz_gui::view::Tone;
use mrz_gui::{GuiApp, ThemeMode};
use serde_json::Value;

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!(
            "mrz_gui_n32_{}_{}_{}",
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
        calibre: "C:\\fixtures\\ebook-convert.exe".to_owned(),
        pdf: true,
        pdfium: None,
    }
}

fn copy_fixture_as(td: &TempDir, rel: &str, name: &str) -> PathBuf {
    let dir = td.path().join("books");
    fs::create_dir_all(&dir).unwrap();
    let dst = dir.join(name);
    fs::copy(repo_root().join("fixtures").join(rel), &dst).unwrap();
    dst
}

type Opened = Arc<Mutex<Vec<String>>>;

fn new_app(td: &TempDir, cfg: &str) -> (GuiApp, egui::Context, Arc<FakeDialogs>, Opened) {
    let cfg_path = td.path().join("config.json");
    if !cfg.is_empty() {
        fs::write(&cfg_path, cfg).unwrap();
    }
    let fake = Arc::new(FakeDialogs::new());
    let opened: Opened = Arc::new(Mutex::new(Vec::new()));
    let o2 = opened.clone();
    let app = GuiApp::new_headless(cfg_path, fixture_tools())
        .with_dialogs(fake.clone())
        .with_url_opener(Arc::new(move |target: &str| {
            o2.lock().unwrap().push(target.to_owned());
            true
        }));
    let (ctx, _) = mrz_gui::new_headless_context(ThemeMode::Light, true);
    let mut app = app;
    let report = app.attach(&ctx, true);
    assert!(report.cjk_ok);
    (app, ctx, fake, opened)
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

fn output_card_h(app: &GuiApp) -> f32 {
    app.layout
        .as_ref()
        .unwrap()
        .inspector_cards
        .iter()
        .find(|c| c.0 == "output")
        .unwrap()
        .1
        .h
}

// ---------------------------------------------------------------------------
// Output panel
// ---------------------------------------------------------------------------

#[test]
fn output_modes_dir_edit_pick_blur_and_toggles_bind_cfg_engine_and_layout() {
    let td = TempDir::new("out");
    let (mut app, ctx, fake, _opened) = new_app(&td, r#"{"module":"comic"}"#);
    let f = copy_fixture_as(&td, "epubs/ep10_comic_point.epub", "point.epub");
    assert!(app.add_paths(&[f]).ok);
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);

    let target_h = comic_target_from_config(&app.config_state.config, &app.catalog).h;
    let suffix = format!("_{target_h}高.epub");
    assert!(
        (output_card_h(&app) - 246.0).abs() < 0.01,
        "same card height"
    );
    assert!(app.hits.get("out.overwrite").unwrap().enabled);
    assert!(app.hits.get("out.subdirs").unwrap().enabled);
    assert!(
        !app.hits.contains("input.out_dir"),
        "dir row hidden in same mode"
    );
    assert!(!app.hits.contains("btn.pick_out"));
    let preview = mrz_gui::view::out_preview_text(
        &app.config_state.config,
        &comic_target_from_config(&app.config_state.config, &app.catalog),
    );
    assert_eq!(preview, format!("某漫画 卷01.epub → 某漫画 卷01{suffix}"));

    // ---- switch to 指定文件夹 (custom): dir row appears, card grows by 58 ----
    let custom = hit_center(&app, "out.mode.custom");
    click(&mut app, &ctx, custom);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.out_mode, "custom");
    assert_eq!(saved_cfg(&td)["out_mode"], "custom");
    assert_eq!(app.engine.config().out_mode, "custom");
    assert!(
        (output_card_h(&app) - 304.0).abs() < 0.01,
        "custom card height"
    );
    let rep = app.layout.clone().unwrap();
    assert!(
        rep.inspector_content_h <= rep.inspector_viewport_h + 0.5,
        "custom inspector overflows: {} / {}",
        rep.inspector_content_h,
        rep.inspector_viewport_h
    );
    assert!(app.hits.contains("input.out_dir") && app.hits.contains("btn.pick_out"));
    let preview = mrz_gui::view::out_preview_text(
        &app.config_state.config,
        &comic_target_from_config(&app.config_state.config, &app.catalog),
    );
    assert!(
        preview.contains("（未选择输出文件夹）"),
        "empty custom dir placeholder: {preview}"
    );

    // ---- inline dir edit: click -> type -> Enter commits ----
    let dir_input = hit_center(&app, "input.out_dir");
    click(&mut app, &ctx, dir_input);
    frame(&mut app, &ctx);
    assert_eq!(app.out_edit, Some(String::new()));
    type_text(&mut app, &ctx, "D:\\out\\books");
    press_key(&mut app, &ctx, Key::Enter);
    frame(&mut app, &ctx);
    assert!(app.out_edit.is_none());
    assert_eq!(app.config_state.config.out_dir, "D:\\out\\books");
    assert_eq!(app.engine.config().out_dir, "D:\\out\\books");
    assert_eq!(saved_cfg(&td)["out_dir"], "D:\\out\\books");
    let preview = mrz_gui::view::out_preview_text(
        &app.config_state.config,
        &comic_target_from_config(&app.config_state.config, &app.catalog),
    );
    assert_eq!(
        preview,
        format!("某漫画 卷01.epub → D:\\out\\books\\某漫画 卷01{suffix}")
    );

    // ---- Esc cancels the edit ----
    click(&mut app, &ctx, dir_input);
    frame(&mut app, &ctx);
    assert_eq!(app.out_edit, Some(String::new()));
    type_text(&mut app, &ctx, "C:\\wrong");
    press_key(&mut app, &ctx, Key::Escape);
    frame(&mut app, &ctx);
    assert!(app.out_edit.is_none());
    assert_eq!(app.config_state.config.out_dir, "D:\\out\\books");

    // ---- clicking outside blurs and commits ----
    click(&mut app, &ctx, dir_input);
    frame(&mut app, &ctx);
    type_text(&mut app, &ctx, "E:\\blurred");
    let inplace_tile = hit_center(&app, "out.mode.inplace");
    click(&mut app, &ctx, inplace_tile);
    frame(&mut app, &ctx);
    assert!(app.out_edit.is_none());
    assert_eq!(app.config_state.config.out_dir, "E:\\blurred");
    assert_eq!(app.config_state.config.out_mode, "inplace");
    assert!(
        (output_card_h(&app) - 276.0).abs() < 0.01,
        "inplace card height"
    );
    let rep = app.layout.clone().unwrap();
    assert!(rep.inspector_content_h <= rep.inspector_viewport_h + 0.5);

    // ---- inplace: overwrite switch disabled, warning + preview text ----
    assert!(!app.hits.get("out.overwrite").unwrap().enabled);
    assert!(app.hits.get("out.subdirs").unwrap().enabled);
    let ow = hit_center(&app, "out.overwrite");
    click(&mut app, &ctx, ow);
    assert!(
        !app.config_state.config.overwrite,
        "disabled switch ignored"
    );
    assert!(!app.engine.config().overwrite);
    let preview = mrz_gui::view::out_preview_text(
        &app.config_state.config,
        &comic_target_from_config(&app.config_state.config, &app.catalog),
    );
    assert_eq!(
        preview,
        "某漫画 卷01.epub → 同名覆盖原文件（处理前会再次确认）"
    );

    // ---- back to same ----
    let same = hit_center(&app, "out.mode.same");
    click(&mut app, &ctx, same);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.out_mode, "same");
    assert!((output_card_h(&app) - 246.0).abs() < 0.01);
    assert!(app.hits.get("out.overwrite").unwrap().enabled);
    assert!(!app.hits.contains("input.out_dir"));

    // ---- switches: overwrite + scan_subdirs ----
    let ow = hit_center(&app, "out.overwrite");
    click(&mut app, &ctx, ow);
    frame(&mut app, &ctx);
    assert!(app.config_state.config.overwrite);
    assert!(app.engine.config().overwrite);
    assert_eq!(saved_cfg(&td)["overwrite"], true);
    let sub = hit_center(&app, "out.subdirs");
    click(&mut app, &ctx, sub);
    frame(&mut app, &ctx);
    assert!(!app.config_state.config.scan_subdirs);
    assert!(!app.engine.config().scan_subdirs);
    assert_eq!(saved_cfg(&td)["scan_subdirs"], false);

    // ---- custom dir picker (FakeDialogs): cancel keeps, Some commits ----
    let custom = hit_center(&app, "out.mode.custom");
    click(&mut app, &ctx, custom);
    frame(&mut app, &ctx);
    let before = app.config_state.config.out_dir.clone();
    fake.push_folder(None);
    let pick = hit_center(&app, "btn.pick_out");
    click(&mut app, &ctx, pick);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.out_dir, before);
    let picked = td.path().join("exports");
    fake.push_folder(Some(picked.clone()));
    let pick = hit_center(&app, "btn.pick_out");
    click(&mut app, &ctx, pick);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.out_dir, picked.to_string_lossy());
    assert_eq!(app.engine.config().out_dir, picked.to_string_lossy());
    assert!(fake
        .calls()
        .iter()
        .any(|c| matches!(c, mrz_gui::dialogs::DialogCall::PickFolder(_))));
}

// ---------------------------------------------------------------------------
// Hyperlinks for start preconditions
// ---------------------------------------------------------------------------

#[test]
fn start_prechecks_emit_wrong_state_warn_toasts_and_never_launch() {
    let td = TempDir::new("pre");
    // Novel with column wider than the screen.
    let (mut app, ctx, _fake, _opened) = new_app(
        &td,
        r#"{"module":"novel","nv_w":1000,"nv_h":1920,"nv_col":1300}"#,
    );
    frame(&mut app, &ctx);

    // No files: footer buttons are disabled; the direct guard still warns.
    assert!(!app.hits.get("btn.preview").unwrap().enabled);
    assert!(!app.hits.get("btn.apply").unwrap().enabled);
    app.do_start(false, false);
    assert!(app
        .toasts
        .iter()
        .any(|t| t.message == "先添加要处理的文件" && t.level == "warn"));
    assert!(!app.engine.is_busy());

    let book = copy_fixture_as(&td, "epubs/ep10_comic_point.epub", "a.epub");
    assert!(app.add_paths(&[book]).ok);
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    assert!(app.hits.get("btn.preview").unwrap().enabled);
    assert!(app.hits.get("btn.apply").unwrap().enabled);
    app.toasts.clear();

    // col > w -> warn toast, no engine start.
    let preview = hit_center(&app, "btn.preview");
    click(&mut app, &ctx, preview);
    frame(&mut app, &ctx);
    assert!(!app.busy && !app.engine.is_busy());
    assert!(app
        .toasts
        .iter()
        .any(|t| t.message == "版心宽不能大于屏幕宽，先调整一下" && t.level == "warn"));

    // Fix col, switch to custom output with empty dir -> 请选择输出目录.
    assert!(app.set_novel_col(900));
    app.set_out_mode("custom");
    app.toasts.clear();
    frame(&mut app, &ctx);
    let apply = hit_center(&app, "btn.apply");
    click(&mut app, &ctx, apply);
    frame(&mut app, &ctx);
    assert!(!app.busy && !app.engine.is_busy());
    assert!(app
        .toasts
        .iter()
        .any(|t| t.message == "请选择输出目录" && t.level == "warn"));
    assert!(app.modal.is_none());

    // Comic auto mode with an unknown device -> 请先选择阅读器型号.
    let td2 = TempDir::new("pre2");
    let (mut app2, ctx2, _fake2, _opened2) = new_app(&td2, r#"{"module":"comic","mode":"auto"}"#);
    // Normalisation fixes unknown loaded brand/model, so break the selection
    // in memory to exercise the `device() == None` guard.
    app2.config_state.config.brand = "Bogus".to_owned();
    app2.config_state.config.model = "None".to_owned();
    let b2 = copy_fixture_as(&td2, "epubs/ep10_comic_point.epub", "b.epub");
    assert!(app2.add_paths(&[b2]).ok);
    app2.wait_idle();
    frame(&mut app2, &ctx2);
    frame(&mut app2, &ctx2);
    app2.toasts.clear();
    let preview = hit_center(&app2, "btn.preview");
    click(&mut app2, &ctx2, preview);
    frame(&mut app2, &ctx2);
    assert!(!app2.busy && !app2.engine.is_busy());
    assert!(app2
        .toasts
        .iter()
        .any(|t| t.message == "请先选择阅读器型号" && t.level == "warn"));
}

// ---------------------------------------------------------------------------
// Inplace confirm + preview / apply / done footer + buttons
// ---------------------------------------------------------------------------

#[test]
fn inplace_apply_confirms_and_preview_never_asks() {
    let td = TempDir::new("inplace");
    let (mut app, ctx, _fake, _opened) = new_app(
        &td,
        r#"{"module":"comic","mode":"manual","width":600,"height":800,"out_mode":"inplace"}"#,
    );
    let src = copy_fixture_as(&td, "epubs/ep03_gallery_min_side.epub", "book.epub");
    assert!(app.add_paths(std::slice::from_ref(&src)).ok);
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    assert!(!app.hits.get("out.overwrite").unwrap().enabled);

    // ---- apply -> 原地覆盖确认 modal; cancel/esc never start ----
    let apply = hit_center(&app, "btn.apply");
    click(&mut app, &ctx, apply);
    frame(&mut app, &ctx);
    let modal = app.modal.clone().expect("inplace confirm modal");
    assert_eq!(modal.kind, ModalKind::ConfirmInplace);
    assert_eq!(modal.title, "原地覆盖源文件？");
    assert_eq!(
        modal
            .actions
            .iter()
            .map(|a| a.label.as_str())
            .collect::<Vec<_>>(),
        vec!["取消", "确认覆盖"]
    );
    assert!(modal.body[0].contains("将直接替换列表里的 1 个源文件"));
    assert!(modal.body[1].contains("已经是目标尺寸的插图会自动跳过"));
    assert!(!app.busy && !app.engine.is_busy() && app.last_done.is_none());
    // Modal surface is reported in layout; underlying apply is covered.
    let rep = app.layout.clone().unwrap();
    assert!(rep.modal.is_some());

    let cancel = hit_center(&app, "modal.action.0");
    click(&mut app, &ctx, cancel);
    frame(&mut app, &ctx);
    assert!(app.modal.is_none());
    assert!(!app.engine.is_busy());

    click(&mut app, &ctx, apply);
    frame(&mut app, &ctx);
    assert!(app.modal.is_some());
    press_key(&mut app, &ctx, Key::Escape);
    frame(&mut app, &ctx);
    assert!(app.modal.is_none());
    assert!(!app.engine.is_busy());

    // ---- confirm -> engine runs a real apply; inplace hides 打开输出文件夹 ----
    app.toasts.clear();
    click(&mut app, &ctx, apply);
    frame(&mut app, &ctx);
    assert!(app.modal.is_some());
    let ok = hit_center(&app, "modal.action.1");
    click(&mut app, &ctx, ok);
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    // Studio `_finish_run`: `done` is followed by a rescan of the rewritten
    // in-place files; `scan_start` clears lastDone, and the refreshed infos
    // make the footer show the scan summary (toast/log still report the run).
    assert!(
        app.last_done.is_none(),
        "inplace rescan ScanStart clears last_done like Studio"
    );
    let src_key = src.to_string_lossy().into_owned();
    let info = app.infos.get(&src_key).expect("rescan refreshed infos");
    assert_eq!(
        info["verdict"], "点对点",
        "rewritten book scanned as point-perfect: {info}"
    );
    assert!(app.logs.iter().any(|l| l.msg.contains("原地覆盖源文件")));
    assert!(app
        .logs
        .iter()
        .any(|l| l.level == "ok" && l.msg.contains("✓ book.epub")));
    assert!(app
        .toasts
        .iter()
        .any(|t| t.message == "处理完成：成功 1 个，跳过 0 个" && t.level == "ok"));
    assert!(app.last_apply);
    let fm = app.footer_model();
    assert!(
        fm.text.starts_with("扫描完成：全部点对点或无需处理"),
        "footer after inplace rescan: {}",
        fm.text
    );
    assert!(!fm.busy);
    assert!(!app.hits.contains("btn.open_out"));

    // ---- preview in inplace mode: no confirmation modal, records preview;
    // the rescan now sees the book as point-perfect, so it is skipped ----
    app.toasts.clear();
    frame(&mut app, &ctx);
    let preview = hit_center(&app, "btn.preview");
    click(&mut app, &ctx, preview);
    frame(&mut app, &ctx);
    assert!(
        app.modal.is_none(),
        "preview must not ask for inplace confirm"
    );
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    let d = app.last_done.clone().expect("preview done");
    assert_eq!((d.done, d.skipped, d.failed), (0, 1, 0));
    assert_eq!(d.open_dir, "");
    assert!(!app.last_apply, "preview keeps last_apply=false");
    assert!(app.logs.iter().any(|l| l.msg.contains("── 预演扫描 ──")));
    assert_eq!(app.footer_model().text, "完成：成功 0 · 跳过 1 · 失败 0");
}

#[test]
fn same_mode_run_streams_sub_progress_updates_footer_and_guards_busy() {
    let td = TempDir::new("run");
    let (mut app, ctx, _fake, opened) = new_app(
        &td,
        r#"{"module":"comic","mode":"manual","width":600,"height":800}"#,
    );
    let files: Vec<PathBuf> = (0..4)
        .map(|i| {
            copy_fixture_as(
                &td,
                "epubs/ep03_gallery_min_side.epub",
                &format!("copy{i}.epub"),
            )
        })
        .collect();
    assert!(app.add_paths(&files).ok);
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);

    app.toasts.clear();
    app.do_start(true, false);
    assert!(app.engine.is_busy(), "engine started synchronously");
    assert!(app.busy && app.phase == "run");
    let fm = app.footer_model();
    assert_eq!(fm.text, "准备处理…");
    assert_eq!(fm.tone, Tone::Accent);
    assert!(fm.busy && fm.running);
    assert_eq!(fm.frac, Some(0.0));

    // Busy guards (Studio setModule / clearAll mid-run).
    app.set_module("novel");
    assert_eq!(
        app.config_state.config.module, "comic",
        "module switch refused"
    );
    assert!(app
        .toasts
        .iter()
        .any(|t| t.message == "正在处理，等当前任务结束再切换模块" && t.level == "warn"));
    assert!(!app.clear_all(), "clear refused while processing");
    assert!(app
        .toasts
        .iter()
        .any(|t| t.message == "正在处理，等当前任务结束再清空" && t.level == "warn"));
    assert_eq!(app.files.len(), 4);

    // Poll events while the worker runs: progress + image-level sub events.
    let mut saw_sub = false;
    let mut saw_progress = false;
    let deadline = Instant::now() + Duration::from_secs(30);
    while app.engine.is_busy() && Instant::now() < deadline {
        app.pump_events();
        if app.sub_progress.is_some() {
            saw_sub = true;
        }
        if app.progress.map(|(i, _)| i >= 1).unwrap_or(false) {
            saw_progress = true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        saw_sub,
        "image-level sub events should stream while processing"
    );
    assert!(saw_progress, "file-level progress events observed");
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);

    let d = app.last_done.clone().expect("done stats");
    assert_eq!((d.done, d.skipped, d.failed, d.stopped), (4, 0, 0, false));
    assert!(d.open_dir.ends_with("books"), "open_dir={}", d.open_dir);
    assert!(app.last_apply);
    let fm = app.footer_model();
    assert_eq!(fm.text, "完成：成功 4 · 跳过 0 · 失败 0");
    assert_eq!(fm.tone, Tone::Success);
    assert!(!fm.busy && fm.frac.is_none());
    assert!(app
        .toasts
        .iter()
        .any(|t| t.message == "处理完成：成功 4 个，跳过 0 个" && t.level == "ok"));
    assert_eq!(app.sub_progress, None);
    assert_eq!(app.progress, None);
    assert!(app.logs.iter().any(|l| l.msg.contains('✓')));

    // 打开输出文件夹 button uses the injected URL opener (no Explorer).
    assert!(app.hits.contains("btn.open_out"));
    assert!(!app.hits.contains("btn.stop"));
    let open_btn = hit_center(&app, "btn.open_out");
    click(&mut app, &ctx, open_btn);
    assert_eq!(
        opened.lock().unwrap().last().cloned(),
        Some(d.open_dir.clone())
    );
}

#[test]
fn stop_button_marks_stopping_and_done_reports_stopped_footer() {
    let td = TempDir::new("stop");
    let (mut app, ctx, _fake, _opened) = new_app(
        &td,
        r#"{"module":"comic","mode":"manual","width":600,"height":800}"#,
    );
    let files: Vec<PathBuf> = (0..4)
        .map(|i| {
            copy_fixture_as(
                &td,
                "epubs/ep03_gallery_min_side.epub",
                &format!("s{i}.epub"),
            )
        })
        .collect();
    assert!(app.add_paths(&files).ok);
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    app.toasts.clear();

    app.do_start(true, false);
    assert!(app.engine.is_busy());
    app.on_stop();
    assert!(app.stopping);
    let fm = app.footer_model();
    assert_eq!(fm.text, "正在停止…");
    assert_eq!(fm.tone, Tone::Warning);
    assert!(fm.busy && fm.running);

    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    let d = app.last_done.clone().expect("stopped done");
    assert!(d.stopped, "worker must report stopped: {d:?}");
    assert!(
        d.done < 4,
        "all files should not have been processed: {d:?}"
    );
    assert!(!app.stopping);
    let fm = app.footer_model();
    assert_eq!(
        fm.text,
        format!(
            "已停止：成功 {} · 跳过 {} · 失败 {}",
            d.done, d.skipped, d.failed
        )
    );
    assert_eq!(fm.tone, Tone::Warning);
    assert!(!fm.busy && fm.frac.is_none());
    assert!(app
        .toasts
        .iter()
        .any(|t| t.level == "warn" && t.message.starts_with("已停止：")));
    assert!(app.logs.iter().any(|l| l.msg == "已停止。"));
    assert!(!app.hits.contains("btn.stop"), "stop hidden after done");

    // Idle stop is a no-op.
    app.stopping = false;
    app.on_stop();
    assert!(!app.stopping);
}

// ---------------------------------------------------------------------------
// Calibre gate modal + env modal + add-path toasts
// ---------------------------------------------------------------------------

#[test]
fn calibre_gate_modal_cancel_download_and_skip_paths() {
    let td = TempDir::new("cal");
    let (mut app, ctx, _fake, opened) = new_app(
        &td,
        r#"{"module":"comic","mode":"manual","width":600,"height":800}"#,
    );
    app.engine.set_resolved_calibre(None);
    app.tool_env.calibre.clear();
    let mobi = copy_fixture_as(&td, "kf8/sample.mobi", "sample.mobi");
    app.toasts.clear();

    let res = app.add_paths(&[mobi]);
    assert!(res.ok);
    assert_eq!(res.need_calibre, 1);
    assert!(app.toasts.iter().any(|t| {
        t.level == "warn" && t.message == "列表里有 1 个 MOBI / AZW3，但本机未安装 Calibre"
    }));
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);

    // ---- apply -> Calibre gate modal ----
    app.toasts.clear();
    let apply = hit_center(&app, "btn.apply");
    click(&mut app, &ctx, apply);
    frame(&mut app, &ctx);
    let modal = app.modal.clone().expect("calibre gate modal");
    assert_eq!(modal.kind, ModalKind::Calibre { apply: true });
    assert_eq!(modal.title, "处理 MOBI / AZW3 需要 Calibre");
    assert!(modal.body[0].contains("列表里有 1 个 MOBI / AZW3 文件"));
    assert_eq!(
        modal
            .actions
            .iter()
            .map(|a| a.label.as_str())
            .collect::<Vec<_>>(),
        vec!["取消", "打开下载页", "跳过这些文件，先处理其他"]
    );
    assert!(!app.engine.is_busy());
    assert!(app.last_done.is_none());

    // Cancel branch.
    let cancel = hit_center(&app, "modal.action.0");
    click(&mut app, &ctx, cancel);
    frame(&mut app, &ctx);
    assert!(app.modal.is_none());
    assert!(!app.engine.is_busy() && app.last_done.is_none());

    // Download branch: injected opener, modal closes, log + info toast.
    click(&mut app, &ctx, apply);
    frame(&mut app, &ctx);
    assert!(app.modal.is_some());
    let dll = hit_center(&app, "modal.action.1");
    click(&mut app, &ctx, dll);
    frame(&mut app, &ctx);
    assert!(app.modal.is_none());
    assert_eq!(
        opened.lock().unwrap().last().map(String::as_str),
        Some(CALIBRE_URL)
    );
    assert!(app
        .logs
        .iter()
        .any(|l| l.level == "info" && l.msg == format!("已打开 Calibre 下载页：{CALIBRE_URL}")));
    assert!(app
        .toasts
        .iter()
        .any(|t| t.message == "已在浏览器打开 Calibre 下载页" && t.level == "info"));
    assert!(!app.engine.is_busy());

    // Skip branch (apply): file skipped, done 0 / skipped 1.
    app.toasts.clear();
    click(&mut app, &ctx, apply);
    frame(&mut app, &ctx);
    assert!(app.modal.is_some());
    let skip = hit_center(&app, "modal.action.2");
    click(&mut app, &ctx, skip);
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    let d = app.last_done.clone().expect("done after skip");
    assert_eq!((d.done, d.skipped, d.failed, d.stopped), (0, 1, 0, false));
    assert!(app.last_apply);
    assert!(app
        .logs
        .iter()
        .any(|l| l.msg.contains("需要 Calibre，已跳过")));
    assert_eq!(app.footer_model().text, "完成：成功 0 · 跳过 1 · 失败 0");
    assert!(app
        .toasts
        .iter()
        .any(|t| t.message == "处理完成：成功 0 个，跳过 1 个" && t.level == "ok"));

    // Preview run: the gate modal keeps apply=false and 跳过 starts a preview.
    app.toasts.clear();
    let preview = hit_center(&app, "btn.preview");
    click(&mut app, &ctx, preview);
    frame(&mut app, &ctx);
    let modal = app.modal.clone().expect("preview calibre gate");
    assert_eq!(modal.kind, ModalKind::Calibre { apply: false });
    let skip = hit_center(&app, "modal.action.2");
    click(&mut app, &ctx, skip);
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    let d = app.last_done.clone().expect("preview done");
    assert_eq!((d.done, d.skipped, d.failed), (0, 1, 0));
    assert!(!app.last_apply, "skip from preview stays a preview");
    assert!(app.logs.iter().any(|l| l.msg.contains("── 预演扫描 ──")));
    assert_eq!(app.footer_model().text, "完成：成功 0 · 跳过 1 · 失败 0");
}

#[test]
fn env_modal_rows_redetect_and_calibre_download_links() {
    let td = TempDir::new("env");
    let (mut app, ctx, _fake, opened) = new_app(&td, r#"{"module":"comic"}"#);
    let missing = ToolEnv {
        calibre: String::new(),
        pdf: false,
        pdfium: None,
    };
    let ret = missing.clone();
    app = app.with_redetect(Arc::new(move |_cfg| ret.clone()));
    frame(&mut app, &ctx);

    // Open through the topbar 外部工具 pill.
    let env_btn = hit_center(&app, "btn.env");
    click(&mut app, &ctx, env_btn);
    frame(&mut app, &ctx);
    let modal = app.modal.clone().expect("env modal");
    assert_eq!(modal.kind, ModalKind::Env);
    assert_eq!(modal.title, "外部工具");
    assert!(modal.body[0].contains("Calibre 与 PDF 组件为可选组件"));
    assert_eq!(
        modal.env_rows,
        vec![
            EnvRow {
                name: "Calibre".to_owned(),
                ok: true,
                path: "C:\\fixtures\\ebook-convert.exe".to_owned(),
            },
            EnvRow {
                name: "PDF 组件".to_owned(),
                ok: true,
                path: "PDFium 已就绪".to_owned(),
            },
        ]
    );
    assert_eq!(
        modal
            .actions
            .iter()
            .map(|a| (a.label.as_str(), a.value.as_str()))
            .collect::<Vec<_>>(),
        vec![("关闭", "close"), ("重新检测", "redetect")]
    );

    // Close button dismisses without opening anything.
    let close = hit_center(&app, "modal.action.0");
    click(&mut app, &ctx, close);
    frame(&mut app, &ctx);
    assert!(app.modal.is_none());
    assert!(opened.lock().unwrap().is_empty());

    // Reopen and click 重新检测: tools become missing, modal reopens with
    // missing rows + Calibre download action, logs + info toast.
    click(&mut app, &ctx, env_btn);
    frame(&mut app, &ctx);
    let redetect = hit_center(&app, "modal.action.1");
    click(&mut app, &ctx, redetect);
    frame(&mut app, &ctx);
    let modal = app.modal.clone().expect("env modal reopened");
    assert_eq!(modal.kind, ModalKind::Env);
    assert_eq!(
        modal
            .actions
            .iter()
            .map(|a| (a.label.as_str(), a.value.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("关闭", "close"),
            ("重新检测", "redetect"),
            ("打开 Calibre 下载页", "calibre")
        ]
    );
    assert_eq!(
        modal.env_rows,
        vec![
            EnvRow {
                name: "Calibre".to_owned(),
                ok: false,
                path: "未找到 · MOBI / AZW3 无法处理".to_owned(),
            },
            EnvRow {
                name: "PDF 组件".to_owned(),
                ok: false,
                path: "未找到 · PDF 无法处理".to_owned(),
            },
        ]
    );
    assert_eq!(app.tool_env, missing);
    assert!(app
        .toasts
        .iter()
        .any(|t| t.message == "已重新检测外部工具" && t.level == "info"));
    assert!(app.logs.iter().any(|l| l.level == "warn"
        && l.msg == "未找到 Calibre：MOBI / AZW3 无法处理，加入这类文件时会提示。"));
    assert!(app
        .logs
        .iter()
        .any(|l| l.level == "warn" && l.msg == "缺少 PDF 组件（PDFium），PDF 无法处理。"));

    // Calibre download action from the env modal (injected opener).
    let cal = hit_center(&app, "modal.action.2");
    click(&mut app, &ctx, cal);
    frame(&mut app, &ctx);
    assert!(app.modal.is_none());
    assert_eq!(
        opened.lock().unwrap().last().map(String::as_str),
        Some(CALIBRE_URL)
    );
    assert!(app
        .toasts
        .iter()
        .any(|t| t.message == "已在浏览器打开 Calibre 下载页" && t.level == "info"));

    // The engine received the redetected tools: a MOBI now hits the gate.
    let mobi = copy_fixture_as(&td, "kf8/sample.mobi", "m.mobi");
    assert!(app.add_paths(&[mobi]).ok);
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    app.toasts.clear();
    let apply = hit_center(&app, "btn.apply");
    click(&mut app, &ctx, apply);
    frame(&mut app, &ctx);
    assert_eq!(
        app.modal.as_ref().map(|m| m.kind.clone()),
        Some(ModalKind::Calibre { apply: true })
    );
}

#[test]
fn add_paths_toasts_for_hint_no_new_files_and_missing_calibre_once() {
    let td = TempDir::new("addtoast");
    let (mut app, ctx, _fake, _opened) = new_app(
        &td,
        r#"{"module":"comic","scan_subdirs":false,"mode":"manual","width":600,"height":800}"#,
    );
    app.engine.set_resolved_calibre(None);
    frame(&mut app, &ctx);

    // Folder with only a nested book: no top-level book -> subdir hint toast.
    let folder = td.path().join("nested");
    let inner = folder.join("inner");
    fs::create_dir_all(&inner).unwrap();
    fs::copy(
        repo_root().join("fixtures/epubs/ep10_comic_point.epub"),
        inner.join("deep.epub"),
    )
    .unwrap();
    app.toasts.clear();
    let res = app.add_paths(&[folder]);
    assert!(res.ok);
    assert!(res.hint.is_some());
    assert_eq!(res.added, 0);
    assert!(app.toasts.iter().any(|t| {
        t.level == "warn"
            && t.ttl_ms == 4800
            && t.message.contains("打开「添加文件夹包含子目录」后再加一次")
    }));
    app.wait_idle();
    app.toasts.clear();

    // Top-level book added twice: second time -> 没有新增文件 info toast.
    let book = copy_fixture_as(&td, "epubs/ep10_comic_point.epub", "top.epub");
    assert!(app.add_paths(std::slice::from_ref(&book)).ok);
    app.wait_idle();
    app.toasts.clear();
    let res = app.add_paths(&[book]);
    assert!(res.ok);
    assert_eq!(res.added, 0);
    assert!(app
        .toasts
        .iter()
        .any(|t| t.message == "没有新增文件" && t.level == "info"));
    assert_eq!(app.toasts.len(), 1, "hint is None -> only the no-new toast");

    // Missing Calibre warning is shown once per engine tool state.
    let mobi = copy_fixture_as(&td, "kf8/sample.mobi", "one.mobi");
    let mobi2 = copy_fixture_as(&td, "kf8/sample.mobi", "two.mobi");
    app.toasts.clear();
    let res = app.add_paths(&[mobi]);
    assert!(res.ok);
    assert_eq!(res.need_calibre, 1);
    assert!(app.toasts.iter().any(|t| {
        t.level == "warn"
            && t.ttl_ms == 4500
            && t.message == "列表里有 1 个 MOBI / AZW3，但本机未安装 Calibre"
    }));
    app.wait_idle();
    app.toasts.clear();
    let res = app.add_paths(&[mobi2]);
    assert!(res.ok);
    assert_eq!(res.added, 1);
    assert_eq!(res.need_calibre, 0, "already warned for this tool state");
    assert!(
        !app.toasts
            .iter()
            .any(|t| t.message.contains("未安装 Calibre")),
        "missing-Calibre toast only once"
    );

    // Adding while a run is busy -> warn toast (engine rejects with busy).
    let td3 = TempDir::new("busyadd");
    let (mut app3, ctx3, _fake3, _opened3) = new_app(
        &td3,
        r#"{"module":"comic","mode":"manual","width":600,"height":800}"#,
    );
    let b3 = copy_fixture_as(&td3, "epubs/ep03_gallery_min_side.epub", "run.epub");
    let b4 = copy_fixture_as(&td3, "epubs/ep03_gallery_min_side.epub", "extra.epub");
    assert!(app3.add_paths(&[b3]).ok);
    app3.wait_idle();
    frame(&mut app3, &ctx3);
    frame(&mut app3, &ctx3);
    app3.do_start(true, false);
    assert!(app3.engine.is_busy());
    app3.toasts.clear();
    let res = app3.add_paths(&[b4]);
    assert!(!res.ok);
    assert!(app3
        .toasts
        .iter()
        .any(|t| t.level == "warn" && t.message == "正在处理，等当前任务结束再添加"));
    app3.wait_idle();
}

#[test]
fn workers_selector_updates_config_engine_and_persists() {
    let td = TempDir::new("workers");
    let (mut app, ctx, _fake, _opened) = new_app(&td, r#"{"module":"comic"}"#);
    frame(&mut app, &ctx);
    // Default tier 8; all five tiers have hit targets in the output card header
    // (v2.2: inline selector, no extra inspector height).
    assert_eq!(app.config_state.config.workers, 8);
    assert_eq!(app.engine.config().workers, 8);
    for tier in ["1", "2", "4", "8", "16"] {
        assert!(
            app.hits.contains(&format!("workers.{tier}")),
            "workers.{tier} hit missing"
        );
    }
    assert!(app.hits.contains("workers.label"));

    // Pick 4 -> config + saved JSON + engine updated.
    let hit = hit_center(&app, "workers.4");
    click(&mut app, &ctx, hit);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.workers, 4);
    assert_eq!(saved_cfg(&td)["workers"], 4);
    assert_eq!(app.engine.config().workers, 4);

    // Pick 16, then 2.
    let hit = hit_center(&app, "workers.16");
    click(&mut app, &ctx, hit);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.workers, 16);
    assert_eq!(app.engine.config().workers, 16);
    let hit = hit_center(&app, "workers.2");
    click(&mut app, &ctx, hit);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.workers, 2);
    assert_eq!(saved_cfg(&td)["workers"], 2);

    // Invalid / unchanged values are ignored.
    assert!(!app.set_workers(3));
    assert_eq!(app.config_state.config.workers, 2);
    assert!(!app.set_workers(2));
    assert!(app.set_workers(8));
    assert_eq!(app.engine.config().workers, 8);

    // Selector is visible in novel mode too.
    app.set_module("novel");
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    assert!(app.hits.contains("workers.8"));
    assert!(app.hits.contains("workers.16"));
}
