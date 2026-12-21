//! Node 33: system integration — CLI parsing/behaviour, single-instance lock +
//! open-request inbox, window chrome (icon/title/dark-titlebar hook), tool
//! path overrides written back to config, and keyboard shortcuts. All headless
//! (no window, no native dialog, no registry writes).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, RawInput};
use mrz_core::env_tools::ToolEnv;
use mrz_gui::app::{GuiApp, ToolKind};
use mrz_gui::dialogs::{DialogCall, FakeDialogs};
use mrz_gui::instance;
use mrz_gui::ui::{WIN_H, WIN_W};
use mrz_gui::{window_chrome, ThemeMode};
use serde_json::Value;

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!(
            "mrz_gui_n33_{}_{}_{}",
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

fn frame_with(app: &mut GuiApp, ctx: &egui::Context, events: Vec<Event>) -> egui::FullOutput {
    let mut input: RawInput = mrz_gui::headless_input(WIN_W, WIN_H);
    input.events = events;
    let out = app.run_frame(ctx, input);
    assert!(!out.shapes.is_empty());
    out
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

/// Press `key` with `mods` held (ModifiersChanged first, then key down/up,
/// then modifiers released), matching how egui updates `InputState.modifiers`.
fn combo(app: &mut GuiApp, ctx: &egui::Context, key: Key, mods: Modifiers) {
    frame_with(
        app,
        ctx,
        vec![
            Event::ModifiersChanged(mods),
            Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: mods,
            },
        ],
    );
    frame_with(
        app,
        ctx,
        vec![
            Event::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: mods,
            },
            Event::ModifiersChanged(Modifiers::default()),
        ],
    );
    frame(app, ctx);
}

fn press_key(app: &mut GuiApp, ctx: &egui::Context, key: Key) {
    combo(app, ctx, key, Modifiers::default());
}

fn ctrl() -> Modifiers {
    Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::default()
    }
}

fn ctrl_shift() -> Modifiers {
    Modifiers {
        ctrl: true,
        command: true,
        shift: true,
        ..Modifiers::default()
    }
}

fn hit_center(app: &GuiApp, id: &str) -> Pos2 {
    app.hits
        .rect(id)
        .unwrap_or_else(|| panic!("missing hit {id}; have {:?}", app.hits.ids()))
        .center()
}

fn saved_cfg(td: &TempDir) -> Value {
    let text = fs::read_to_string(td.path().join("config.json")).expect("config.json saved");
    serde_json::from_str(&text).expect("config json")
}

// ---------------------------------------------------------------------------
// Binary CLI + help
// ---------------------------------------------------------------------------

#[test]
fn binary_cli_version_help_and_bad_args_never_open_a_window() {
    let exe = env!("CARGO_BIN_EXE_mrz-gui");
    let ver = Command::new(exe).arg("--version").output().unwrap();
    assert!(ver.status.success());
    assert_eq!(
        String::from_utf8_lossy(&ver.stdout).trim(),
        format!("mrz-gui {}", mrz_core::APP_VERSION)
    );
    assert!(ver.stderr.is_empty());

    let help = Command::new(exe).arg("--help").output().unwrap();
    assert!(help.status.success());
    let text = String::from_utf8_lossy(&help.stdout);
    for needle in [
        "mrz-gui [--] [PATH ...]",
        "单实例",
        "Ctrl+O",
        "Ctrl+Shift+O",
        "F5",
        "Ctrl+Enter",
        "Ctrl+,",
        "EXIT CODES",
    ] {
        assert!(text.contains(needle), "help missing {needle}: {text}");
    }

    // Unknown flag -> exit 2 + message, no window.
    let bad = Command::new(exe)
        .arg("--definitely-unknown")
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("unknown argument"));
    // `--selftest` cannot be combined with a path -> exit 2.
    let mixed = Command::new(exe)
        .args(["--selftest", "x.epub"])
        .output()
        .unwrap();
    assert_eq!(mixed.status.code(), Some(2));
    assert!(mixed.stdout.is_empty());
}

// ---------------------------------------------------------------------------
// Single instance / open-request inbox
// ---------------------------------------------------------------------------

#[test]
fn inbox_handoff_loads_files_and_raises_window() {
    let td = TempDir::new("inbox");
    let inbox = td.path().join("inbox");
    let (app, ctx, _fake, _opened) = new_app(&td, r#"{"module":"comic"}"#);
    let mut app = app.with_open_inbox(inbox.clone());
    frame(&mut app, &ctx);

    // No requests -> false, nothing changes.
    assert!(!app.poll_open_requests(&ctx));

    // Simulate a second instance: write a request with one book path.
    let book = copy_fixture_as(&td, "epubs/ep10_comic_point.epub", "handoff.epub");
    instance::write_open_request(&inbox, std::slice::from_ref(&book)).unwrap();
    let out = frame_with(&mut app, &ctx, vec![]);
    // poll_open_requests runs inside show(): file added + logs recorded.
    assert_eq!(app.files.len(), 1, "handoff path loaded");
    assert!(
        app.logs
            .iter()
            .any(|l| l.level == "info" && l.msg == "收到另一实例打开请求：1 个路径"),
        "{:?}",
        app.logs
            .iter()
            .rev()
            .take(5)
            .map(|l| &l.msg)
            .collect::<Vec<_>>()
    );
    // Window is raised/focused via viewport commands.
    let cmds: Vec<&egui::ViewportCommand> = out
        .viewport_output
        .values()
        .flat_map(|v| v.commands.iter())
        .collect();
    assert!(
        cmds.iter()
            .any(|c| matches!(c, egui::ViewportCommand::Focus)),
        "expected Focus command, got {cmds:?}"
    );
    assert!(
        cmds.iter()
            .any(|c| matches!(c, egui::ViewportCommand::Minimized(false))),
        "expected un-minimize command"
    );
    app.wait_idle();
    frame(&mut app, &ctx);
    assert_eq!(app.infos.len(), 1, "added book was scanned");

    // Empty request = plain "bring the existing window to front".
    instance::write_open_request(&inbox, &[]).unwrap();
    assert!(app.poll_open_requests(&ctx));
    assert_eq!(app.files.len(), 1);
    assert!(app.logs.iter().any(|l| l.msg == "收到另一实例的唤醒请求"));

    // Second copy of the same path through the inbox does not duplicate.
    instance::write_open_request(&inbox, std::slice::from_ref(&book)).unwrap();
    assert!(app.poll_open_requests(&ctx));
    assert_eq!(app.files.len(), 1);
    app.wait_idle();
}

#[test]
fn lock_is_single_instance_and_cross_thread_request_roundtrip() {
    let name = format!(
        "Local\\MangaResizeRust.Test.{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let first = instance::InstanceLock::acquire(&name).expect("first instance");
    assert_eq!(
        instance::InstanceLock::acquire(&name).err(),
        Some(instance::AlreadyRunning)
    );
    drop(first);
    let again = instance::InstanceLock::acquire(&name).expect("lock released after drop");
    drop(again);

    // Cross-process-style write from a spawned thread into the inbox.
    let td = TempDir::new("xproc");
    let dir = td.path().join("inbox");
    let d2 = dir.clone();
    let target = PathBuf::from("C:\\books\\a.epub");
    let t2 = target.clone();
    std::thread::spawn(move || {
        instance::write_open_request(&d2, &[t2]).unwrap();
    })
    .join()
    .unwrap();
    let reqs = instance::take_requests(&dir);
    assert_eq!(reqs, vec![vec![target]]);
}

#[test]
fn window_chrome_sync_is_safe_without_a_real_window_and_logs_once() {
    let td = TempDir::new("chrome");
    let (mut app, ctx, _fake, _opened) = new_app(&td, r#"{"module":"comic"}"#);
    frame(&mut app, &ctx);
    app.sync_window_chrome(None);
    assert!(app.window_hwnd.is_none());
    assert!(app.applied_title_theme.is_none());

    // An invalid HWND cannot be themed: safe false, one log line, no retry
    // spam while the theme stays the same.
    app.sync_window_chrome(Some(0x1234));
    assert_eq!(app.window_hwnd, Some(0x1234));
    assert_eq!(app.applied_title_theme, Some(ThemeMode::Light));
    let logs_before = app
        .logs
        .iter()
        .filter(|l| l.msg.contains("标题栏深色适配不可用"))
        .count();
    assert_eq!(logs_before, 1);
    app.sync_window_chrome(Some(0x1234));
    frame(&mut app, &ctx);
    assert_eq!(
        app.logs
            .iter()
            .filter(|l| l.msg.contains("标题栏深色适配不可用"))
            .count(),
        1,
        "no repeated log for the same theme"
    );

    // Switching theme makes the next frame re-apply DWM.
    app.toggle_theme(&ctx);
    assert_eq!(app.theme, ThemeMode::Dark);
    app.sync_window_chrome(Some(0x1234));
    assert_eq!(app.applied_title_theme, Some(ThemeMode::Dark));
    assert!(!window_chrome::set_dark_titlebar(0, true));
    assert_eq!(window_chrome::WINDOW_TITLE, mrz_core::APP_NAME);
}

// ---------------------------------------------------------------------------
// External tool paths written back to config
// ---------------------------------------------------------------------------

#[test]
fn env_modal_tool_overrides_persist_to_config_and_redetect() {
    let td = TempDir::new("tools");
    let (mut app, ctx, fake, _opened) = new_app(&td, r#"{"module":"comic"}"#);
    type Probe = Arc<Mutex<Vec<(String, String)>>>;
    let probes: Probe = Arc::new(Mutex::new(Vec::new()));
    let p2 = probes.clone();
    app = app.with_redetect(Arc::new(move |cfg| {
        p2.lock()
            .unwrap()
            .push((cfg.ffmpeg.clone(), cfg.calibre.clone()));
        ToolEnv {
            ffmpeg: if cfg.ffmpeg.is_empty() {
                "C:\\auto\\ffmpeg.exe".to_owned()
            } else {
                cfg.ffmpeg.clone()
            },
            calibre: if cfg.calibre.is_empty() {
                "C:\\auto\\ebook-convert.exe".to_owned()
            } else {
                cfg.calibre.clone()
            },
            pdf: true,
            pdfium: None,
        }
    }));
    frame(&mut app, &ctx);

    // Open env modal: rows have per-tool pick buttons, PDF does not, no clear
    // buttons while both overrides are unset.
    let env_btn = hit_center(&app, "btn.env");
    click(&mut app, &ctx, env_btn);
    frame(&mut app, &ctx);
    assert!(app.hits.contains("env.pick.ffmpeg"));
    assert!(app.hits.contains("env.pick.calibre"));
    assert!(!app.hits.contains("env.pick.pdf"));
    assert!(!app.hits.contains("env.auto.ffmpeg"));
    assert!(!app.hits.contains("env.auto.calibre"));
    // The extra row buttons sit inside the modal card reported in layout.
    let rep = app.layout.clone().unwrap();
    let modal_rect = rep.modal.expect("modal rect").to_rect();
    for id in ["env.pick.ffmpeg", "env.pick.calibre"] {
        let r = app.hits.rect(id).unwrap();
        assert!(modal_rect.contains_rect(r), "{id} outside modal: {r:?}");
    }

    // Cancel picker -> no config change, no redetect.
    let probes_before = probes.lock().unwrap().len();
    fake.push_executable(None);
    let pick = hit_center(&app, "env.pick.ffmpeg");
    click(&mut app, &ctx, pick);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.ffmpeg, "");
    assert_eq!(probes.lock().unwrap().len(), probes_before);
    assert!(fake.calls().iter().any(|c| matches!(
        c,
        DialogCall::PickExecutable(_, title) if title == "选择 ffmpeg 可执行文件"
    )));

    // Pick ffmpeg -> config written + saved + redetect reads the new override;
    // env modal reopens with the new path and a clear button.
    let ff = td.path().join("tools").join("ffmpeg.exe");
    fake.push_executable(Some(ff.clone()));
    let pick = hit_center(&app, "env.pick.ffmpeg");
    click(&mut app, &ctx, pick);
    frame(&mut app, &ctx);
    let ff_str = ff.to_string_lossy().into_owned();
    assert_eq!(app.config_state.config.ffmpeg, ff_str);
    assert_eq!(saved_cfg(&td)["ffmpeg"], ff_str);
    assert_eq!(app.tool_env.ffmpeg, ff_str);
    assert_eq!(
        probes.lock().unwrap().last().cloned(),
        Some((ff_str.clone(), String::new()))
    );
    let modal = app.modal.clone().expect("env modal reopened after pick");
    assert_eq!(modal.kind, mrz_gui::app::ModalKind::Env);
    assert_eq!(modal.env_rows[0].path, ff_str);
    assert!(app.hits.contains("env.auto.ffmpeg"));
    assert!(!app.hits.contains("env.auto.calibre"));
    assert!(app
        .toasts
        .iter()
        .any(|t| t.level == "info" && t.message == "已更新 ffmpeg 路径"));
    assert!(app
        .logs
        .iter()
        .any(|l| l.level == "info" && l.msg == format!("已设置 ffmpeg 路径：{ff_str}")));

    // Pick Calibre through row 1 -> second override saved; dialog title.
    let cal = td.path().join("tools").join("ebook-convert.exe");
    fake.push_executable(Some(cal.clone()));
    let pick_cal = hit_center(&app, "env.pick.calibre");
    click(&mut app, &ctx, pick_cal);
    frame(&mut app, &ctx);
    let cal_str = cal.to_string_lossy().into_owned();
    assert_eq!(app.config_state.config.calibre, cal_str);
    assert_eq!(saved_cfg(&td)["calibre"], cal_str);
    assert_eq!(app.tool_env.calibre, cal_str);
    assert_eq!(
        probes.lock().unwrap().last().cloned(),
        Some((ff_str.clone(), cal_str.clone()))
    );
    assert!(fake.calls().iter().any(|c| matches!(
        c,
        DialogCall::PickExecutable(_, title) if title == "选择 Calibre 的 ebook-convert.exe"
    )));
    assert!(app.hits.contains("env.auto.calibre"));

    // Click 自动 on the Calibre row -> override cleared, auto-probe result
    // back in tool_env, row path reverts, clear button disappears.
    let auto_cal = hit_center(&app, "env.auto.calibre");
    click(&mut app, &ctx, auto_cal);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.calibre, "");
    assert_eq!(saved_cfg(&td)["calibre"], "");
    assert_eq!(app.tool_env.calibre, "C:\\auto\\ebook-convert.exe");
    let modal = app.modal.clone().expect("env modal still open");
    assert_eq!(modal.env_rows[1].path, "C:\\auto\\ebook-convert.exe");
    assert!(!app.hits.contains("env.auto.calibre"));
    assert!(
        app.hits.contains("env.auto.ffmpeg"),
        "ffmpeg override remains"
    );
    assert!(app
        .toasts
        .iter()
        .any(|t| t.level == "info" && t.message == "已恢复 Calibre 自动检测"));

    // Direct API: clearing a non-overridden tool is a no-op; setting an empty
    // path clears; unchanged value returns false and skips probe/toast.
    assert!(!app.set_tool_override(ToolKind::Calibre, None));
    let probes_now = probes.lock().unwrap().len();
    assert!(!app.set_tool_override(ToolKind::Ffmpeg, Some(&ff_str)));
    assert_eq!(probes.lock().unwrap().len(), probes_now);
    assert!(app.set_tool_override(ToolKind::Ffmpeg, None));
    assert_eq!(app.config_state.config.ffmpeg, "");
    assert_eq!(app.tool_env.ffmpeg, "C:\\auto\\ffmpeg.exe");
    assert_eq!(saved_cfg(&td)["ffmpeg"], "");
    assert_eq!(app.tool_override(ToolKind::Ffmpeg), None);

    // Close the modal with Esc, reopen clean: no custom overrides -> no
    // 自动 buttons.
    press_key(&mut app, &ctx, Key::Escape);
    frame(&mut app, &ctx);
    assert!(app.modal.is_none());
    let env_btn = hit_center(&app, "btn.env");
    click(&mut app, &ctx, env_btn);
    frame(&mut app, &ctx);
    assert!(app.modal.is_some());
    assert!(!app.hits.contains("env.auto.ffmpeg"));
    assert!(!app.hits.contains("env.auto.calibre"));
}

// ---------------------------------------------------------------------------
// Keyboard shortcuts
// ---------------------------------------------------------------------------

#[test]
fn shortcuts_drive_add_preview_apply_env_and_are_swallowed_by_modal() {
    let td = TempDir::new("keys");
    let (mut app, ctx, fake, _opened) = new_app(
        &td,
        r#"{"module":"comic","mode":"manual","width":600,"height":800}"#,
    );
    frame(&mut app, &ctx);

    // Ctrl+O -> file dialog -> add + scan.
    let book = copy_fixture_as(&td, "epubs/ep03_gallery_min_side.epub", "a.epub");
    fake.push_files(vec![book.clone()]);
    combo(&mut app, &ctx, Key::O, ctrl());
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    assert_eq!(app.files.len(), 1);
    assert!(fake
        .calls()
        .iter()
        .any(|c| matches!(c, DialogCall::PickFiles(_))));
    // Tooltip documents the shortcut.
    assert!(app
        .hits
        .get("btn.add_files")
        .unwrap()
        .tooltip
        .as_deref()
        .unwrap_or("")
        .contains("Ctrl+O"));

    // Ctrl+Shift+O -> folder dialog -> adds the nested book.
    let folder = td.path().join("more");
    fs::create_dir_all(&folder).unwrap();
    fs::copy(
        repo_root().join("fixtures/epubs/ep04_mixed_rules.epub"),
        folder.join("b.epub"),
    )
    .unwrap();
    fake.push_folder(Some(folder));
    combo(&mut app, &ctx, Key::O, ctrl_shift());
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    assert_eq!(app.files.len(), 2);
    assert!(fake
        .calls()
        .iter()
        .any(|c| matches!(c, DialogCall::PickFolder(_))));

    // F5 -> preview run (no output files written).
    press_key(&mut app, &ctx, Key::F5);
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    let d = app.last_done.clone().expect("preview done via F5");
    assert_eq!((d.done, d.failed, d.stopped), (2, 0, false));
    assert!(!app.last_apply);
    assert!(app.logs.iter().any(|l| l.msg.contains("── 预演扫描 ──")));
    assert!(!td.path().join("books").join("a_800高.epub").exists());

    // Ctrl+Enter -> real apply (writes outputs, no modal in same mode).
    app.last_done = None;
    combo(&mut app, &ctx, Key::Enter, ctrl());
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    let d = app.last_done.clone().expect("apply done via Ctrl+Enter");
    assert_eq!((d.done, d.skipped, d.failed), (2, 0, 0));
    assert!(app.last_apply);
    assert!(app.modal.is_none());
    assert!(td.path().join("books").join("a_800高.epub").is_file());

    // Ctrl+, -> env modal; while modal is open, Ctrl+O is swallowed.
    combo(&mut app, &ctx, Key::Comma, ctrl());
    frame(&mut app, &ctx);
    assert_eq!(
        app.modal.as_ref().map(|m| m.kind.clone()),
        Some(mrz_gui::app::ModalKind::Env)
    );
    let calls_before = fake.calls().len();
    fake.push_files(Vec::new());
    combo(&mut app, &ctx, Key::O, ctrl());
    frame(&mut app, &ctx);
    assert_eq!(fake.calls().len(), calls_before, "modal swallows Ctrl+O");
    assert!(app.modal.is_some());
    // Esc closes the modal.
    press_key(&mut app, &ctx, Key::Escape);
    frame(&mut app, &ctx);
    assert!(app.modal.is_none());

    // After closing, shortcuts work again (Ctrl+, reopens then closes).
    combo(&mut app, &ctx, Key::Comma, ctrl());
    frame(&mut app, &ctx);
    assert!(app.modal.is_some());
    let close = hit_center(&app, "modal.action.0");
    click(&mut app, &ctx, close);
    frame(&mut app, &ctx);
    assert!(app.modal.is_none());
}
