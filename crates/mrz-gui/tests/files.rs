//! Node 29: file list operations, native dialog abstraction (with injected
//! fakes), drag & drop paths, selection, removal/clear and module switching —
//! all headless (no window, no real dialogs).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{
    self, DroppedFile, DroppedFileHandle, Event, HoveredFile, Key, Modifiers, PointerButton, Pos2,
    RawInput,
};
use mrz_core::env_tools::ToolEnv;
use mrz_gui::dialogs::{DialogCall, FakeDialogs};
use mrz_gui::ui::{WIN_H, WIN_W};
use mrz_gui::view;
use mrz_gui::{GuiApp, ThemeMode};

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!(
            "mrz_gui_n29_{}_{}_{}",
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

fn norm(p: &str) -> String {
    p.to_ascii_lowercase().replace('\\', "/")
}

fn new_app(td: &TempDir) -> (GuiApp, egui::Context, Arc<FakeDialogs>) {
    let fake = Arc::new(FakeDialogs::new());
    let mut app = GuiApp::new_headless(td.path().join("config.json"), fixture_tools())
        .with_dialogs(fake.clone());
    let (ctx, _) = mrz_gui::new_headless_context(ThemeMode::Light, true);
    let report = app.attach(&ctx, true);
    assert!(report.cjk_ok);
    (app, ctx, fake)
}

fn frame_with(
    app: &mut GuiApp,
    ctx: &egui::Context,
    events: Vec<Event>,
    modifiers: Modifiers,
) -> egui::FullOutput {
    let mut input: RawInput = mrz_gui::headless_input(WIN_W, WIN_H);
    let _ = modifiers;
    input.events = events;
    let out = app.run_frame(ctx, input);
    assert!(!out.shapes.is_empty());
    out
}

fn frame(app: &mut GuiApp, ctx: &egui::Context) {
    frame_with(app, ctx, vec![], Modifiers::default());
}

fn press_event(pos: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers,
    }
}

fn click_mods(app: &mut GuiApp, ctx: &egui::Context, pos: Pos2, modifiers: Modifiers) {
    let press = modifiers != Modifiers::default();
    let mut down = Vec::new();
    if press {
        down.push(Event::ModifiersChanged(modifiers));
    }
    down.push(Event::PointerMoved(pos));
    down.push(press_event(pos, true, modifiers));
    frame_with(app, ctx, down, modifiers);
    let mut up = Vec::new();
    if press {
        up.push(Event::ModifiersChanged(modifiers));
    }
    up.push(press_event(pos, false, modifiers));
    frame_with(app, ctx, up, modifiers);
    if press {
        frame_with(
            app,
            ctx,
            vec![Event::ModifiersChanged(Modifiers::default())],
            Modifiers::default(),
        );
    } else {
        frame(app, ctx);
    }
}

fn click(app: &mut GuiApp, ctx: &egui::Context, pos: Pos2) {
    click_mods(app, ctx, pos, Modifiers::default());
}

fn ctrl_mods() -> Modifiers {
    Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::default()
    }
}

fn shift_mods() -> Modifiers {
    Modifiers {
        shift: true,
        ..Modifiers::default()
    }
}

fn key_event(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    }
}

fn press_key(app: &mut GuiApp, ctx: &egui::Context, key: Key, modifiers: Modifiers) {
    let mut down = Vec::new();
    if modifiers != Modifiers::default() {
        down.push(Event::ModifiersChanged(modifiers));
    }
    down.push(key_event(key, true, modifiers));
    frame_with(app, ctx, down, modifiers);
    frame_with(
        app,
        ctx,
        vec![
            Event::ModifiersChanged(Modifiers::default()),
            key_event(key, false, modifiers),
        ],
        Modifiers::default(),
    );
    frame(app, ctx);
}

#[derive(Debug)]
struct Dropped(PathBuf);

impl DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        fs::read(&self.0).map_err(|e| e.to_string())
    }
}

#[test]
fn add_files_dialog_scans_files_and_remove_clear_update_layout() {
    let td = TempDir::new("addfiles");
    let (mut app, ctx, fake) = new_app(&td);
    frame(&mut app, &ctx);
    let empty = app.layout.clone().unwrap();
    assert!(empty.empty);
    assert!(app.hits.rect("btn.add_files").is_some());

    let f1 = copy_fixture(&td, "ep04_mixed_rules.epub");
    let f2 = copy_fixture(&td, "ep10_comic_point.epub");
    fake.push_files(vec![f1.clone(), f2.clone()]);
    let pos = app.hits.rect("btn.add_files").unwrap().center();
    click(&mut app, &ctx, pos);
    assert_eq!(fake.calls(), vec![DialogCall::PickFiles(String::new())]);
    // Engine scan finishes; GUI reflects it after the next frames.
    app.wait_idle();
    frame(&mut app, &ctx);
    let rep = app.layout.clone().unwrap();
    assert_eq!(rep.row_count, 2);
    assert!(!rep.empty);
    assert_eq!(app.files.len(), 2);
    assert!(
        norm(&app.files[0]).ends_with("ep04_mixed_rules.epub"),
        "{:?}",
        app.files
    );
    assert!(norm(&app.files[1]).ends_with("ep10_comic_point.epub"));
    assert_eq!(
        rep.table_headers,
        vec!["文件", "格式", "体积", "图片", "高度", "状态", ""]
    );
    // Stats: ep04 needs work, ep10 is point-perfect.
    let st = view::compute_stats(&app.files, &app.infos, "comic", false);
    assert_eq!((st.total, st.need, st.ok, st.bad), (2, 1, 1, 0));
    assert!(app.hits.contains("btn.clear"));
    assert!(app.hits.contains("row.0") && app.hits.contains("row.1"));
    assert!(!app.hits.contains("empty.add_files"));

    // last_dir was persisted to the isolated config file (books directory).
    let cfg_text = fs::read_to_string(td.path().join("config.json")).unwrap();
    let cfg: serde_json::Value = serde_json::from_str(&cfg_text).unwrap();
    let last_dir = cfg["last_dir"].as_str().unwrap().to_owned();
    assert!(
        norm(&last_dir).ends_with("/books"),
        "last_dir should be the books dir: {last_dir}"
    );

    // Next dialog opens in last_dir; re-picking the same file adds nothing.
    fake.push_files(vec![f2.clone()]);
    let pos = app.hits.rect("btn.add_files").unwrap().center();
    click(&mut app, &ctx, pos);
    app.wait_idle();
    frame(&mut app, &ctx);
    assert_eq!(fake.calls().len(), 2);
    match &fake.calls()[1] {
        DialogCall::PickFiles(dir) => assert_eq!(dir, &last_dir),
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(app.files.len(), 2, "duplicate pick must not add twice");

    // Remove a single row via its X button.
    let rm = app.hits.rect("row.0.remove").unwrap().center();
    click(&mut app, &ctx, rm);
    frame(&mut app, &ctx);
    assert_eq!(app.files.len(), 1);
    assert!(norm(&app.files[0]).ends_with("ep10_comic_point.epub"));
    assert!(
        app.logs
            .iter()
            .any(|l| l.msg == "已移除 1 个文件（共 1 个）"),
        "{:?}",
        app.logs.iter().map(|l| &l.msg).collect::<Vec<_>>()
    );
    assert!(
        f1.exists() && f2.exists(),
        "removal never deletes disk files"
    );
    let rep = app.layout.clone().unwrap();
    assert_eq!(rep.row_count, 1);

    // Clear the list: asks for confirmation first (node 32), then returns to
    // the empty state with files on disk untouched.
    let clear = app.hits.rect("btn.clear").unwrap().center();
    click(&mut app, &ctx, clear);
    frame(&mut app, &ctx);
    assert_eq!(
        app.modal.as_ref().map(|m| &m.kind),
        Some(&mrz_gui::app::ModalKind::ConfirmClear)
    );
    assert!(
        !app.files.is_empty(),
        "clear must not run before confirmation"
    );
    let confirm = app.hits.rect("modal.action.1").unwrap().center();
    click(&mut app, &ctx, confirm);
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    assert!(app.modal.is_none());
    let rep = app.layout.clone().unwrap();
    assert!(app.files.is_empty());
    assert!(app.infos.is_empty());
    assert!(rep.empty);
    assert_eq!(rep.row_count, 0);
    assert!(rep.table_headers.is_empty());
    assert!(app.hits.contains("empty.add_files"));
    assert!(!app.hits.contains("btn.clear"), "clear hidden when empty");
    assert!(
        app.logs
            .iter()
            .any(|l| l.msg.contains("已清空列表（1 个文件")),
        "{:?}",
        app.logs.iter().map(|l| &l.msg).collect::<Vec<_>>()
    );
    assert!(f2.exists(), "clear never deletes disk files");
}

#[test]
fn folder_dialog_cancel_drag_drop_paths_and_hover_overlay() {
    let td = TempDir::new("drop");
    let (mut app, ctx, fake) = new_app(&td);
    frame(&mut app, &ctx);

    // Folder dialog with two books.
    let dir = td.path().join("collection");
    fs::create_dir_all(&dir).unwrap();
    for name in ["ep01_basic_novel.epub", "ep03_gallery_min_side.epub"] {
        fs::copy(
            repo_root().join("fixtures/epubs").join(name),
            dir.join(name),
        )
        .unwrap();
    }
    fake.push_folder(Some(dir.clone()));
    let pos = app.hits.rect("btn.add_folder").unwrap().center();
    click(&mut app, &ctx, pos);
    assert_eq!(fake.calls(), vec![DialogCall::PickFolder(String::new())]);
    app.wait_idle();
    frame(&mut app, &ctx);
    assert_eq!(app.files.len(), 2);
    assert_eq!(app.config_state.config.last_dir, dir.to_string_lossy());

    // Cancelled folder dialog changes nothing (but is recorded).
    fake.push_folder(None);
    let pos = app.hits.rect("btn.add_folder").unwrap().center();
    click(&mut app, &ctx, pos);
    frame(&mut app, &ctx);
    assert_eq!(app.files.len(), 2);
    assert_eq!(fake.calls().len(), 2);

    // Drag & drop: dropped file paths go through the same add_paths flow.
    let dropped_file = copy_fixture(&td, "ep05_case_percent.epub");
    let handle: DroppedFileHandle = Arc::new(Dropped(dropped_file.clone()));
    let mut input = mrz_gui::headless_input(WIN_W, WIN_H);
    input.dropped_files = vec![handle];
    let out = app.run_frame(&ctx, input);
    assert!(!out.shapes.is_empty());
    app.wait_idle();
    frame(&mut app, &ctx);
    assert_eq!(app.files.len(), 3);
    assert!(app
        .files
        .iter()
        .any(|p| norm(p).ends_with("ep05_case_percent.epub")));
    assert!(app.files.iter().any(|p| app.infos.contains_key(p)));

    // Drag hover: overlay flag is set while files hover, cleared afterwards.
    let mut input = mrz_gui::headless_input(WIN_W, WIN_H);
    input.hovered_files = vec![HoveredFile {
        path: Some(dropped_file.clone()),
        mime: String::new(),
    }];
    let out = app.run_frame(&ctx, input);
    assert!(!out.shapes.is_empty());
    assert!(app.drag_hover, "hovered files should show the drop overlay");
    frame(&mut app, &ctx);
    assert!(!app.drag_hover);
}

#[test]
fn selection_ctrl_shift_ctrl_a_escape_delete_and_remove_selected_button() {
    let td = TempDir::new("select");
    let (mut app, ctx, fake) = new_app(&td);
    let files: Vec<PathBuf> = [
        "ep01_basic_novel.epub",
        "ep04_mixed_rules.epub",
        "ep10_comic_point.epub",
    ]
    .iter()
    .map(|n| copy_fixture(&td, n))
    .collect();
    let res = app.add_paths(&files);
    assert!(res.ok);
    app.wait_idle();
    frame(&mut app, &ctx);
    assert_eq!(app.files.len(), 3);
    assert!(app.selected.is_empty());

    // Plain click selects exactly one row.
    let r0 = app.hits.rect("row.0").unwrap().center();
    click(&mut app, &ctx, r0);
    assert_eq!(app.selected.len(), 1);
    assert!(app.selected.contains(&app.files[0]));
    assert_eq!(app.layout.clone().unwrap().selected_rows, vec![0]);

    // Ctrl+click toggles row 2 into the selection.
    let r2 = app.hits.rect("row.2").unwrap().center();
    click_mods(&mut app, &ctx, r2, ctrl_mods());
    assert_eq!(app.selected.len(), 2);
    assert_eq!(app.layout.clone().unwrap().selected_rows, vec![0, 2]);
    let hit = app
        .hits
        .get("btn.remove_selected")
        .expect("remove-selected button");
    assert_eq!(hit.label, "移除所选 (2)");
    assert!(hit.enabled);

    // Ctrl+click again removes row 2 from the selection.
    click_mods(&mut app, &ctx, r2, ctrl_mods());
    assert_eq!(app.layout.clone().unwrap().selected_rows, vec![0]);
    click_mods(&mut app, &ctx, r2, ctrl_mods());
    assert_eq!(app.layout.clone().unwrap().selected_rows, vec![0, 2]);

    // Click "移除所选 (2)" removes rows 0 and 2; row 1 stays.
    let rm = app.hits.rect("btn.remove_selected").unwrap().center();
    click(&mut app, &ctx, rm);
    frame(&mut app, &ctx);
    assert_eq!(app.files.len(), 1);
    assert!(norm(&app.files[0]).ends_with("ep04_mixed_rules.epub"));
    assert!(app.selected.is_empty());
    assert!(app
        .logs
        .iter()
        .any(|l| l.msg == "已移除 2 个文件（共 1 个）"));
    assert!(!app.hits.contains("btn.remove_selected"));
    assert!(files[0].exists() && files[2].exists());

    // Clear (with the confirmation modal), then re-add through the empty-state
    // hero button (dialog fake).
    let clear = app.hits.rect("btn.clear").unwrap().center();
    click(&mut app, &ctx, clear);
    frame(&mut app, &ctx);
    let confirm = app.hits.rect("modal.action.1").unwrap().center();
    click(&mut app, &ctx, confirm);
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    assert!(app.files.is_empty());
    assert!(app.hits.contains("empty.add_files"));
    fake.push_files(files.clone());
    let hero = app.hits.rect("empty.add_files").unwrap().center();
    click(&mut app, &ctx, hero);
    app.wait_idle();
    frame(&mut app, &ctx);
    assert_eq!(app.files.len(), 3);
    assert_eq!(fake.calls().len(), 1);

    // Shift+click selects a range from the anchor (row 0 .. row 2).
    let r0 = app.hits.rect("row.0").unwrap().center();
    click(&mut app, &ctx, r0);
    let r2 = app.hits.rect("row.2").unwrap().center();
    click_mods(&mut app, &ctx, r2, shift_mods());
    assert_eq!(app.layout.clone().unwrap().selected_rows, vec![0, 1, 2]);

    // Escape clears the selection.
    press_key(&mut app, &ctx, Key::Escape, Modifiers::default());
    assert!(app.selected.is_empty());
    assert!(app.layout.clone().unwrap().selected_rows.is_empty());

    // Ctrl+A selects all; Delete removes all -> empty state.
    press_key(&mut app, &ctx, Key::A, ctrl_mods());
    assert_eq!(app.selected.len(), 3);
    assert_eq!(app.layout.clone().unwrap().selected_rows, vec![0, 1, 2]);
    press_key(&mut app, &ctx, Key::Delete, Modifiers::default());
    frame(&mut app, &ctx);
    assert!(app.files.is_empty());
    assert!(app.layout.clone().unwrap().empty);
    assert!(app
        .logs
        .iter()
        .any(|l| l.msg == "已移除 3 个文件（共 0 个）"));
    // Disk files still exist.
    for f in &files {
        assert!(f.exists(), "{} must stay on disk", f.display());
    }
}

#[test]
fn module_switch_rescans_and_table_columns_follow_the_mode() {
    let td = TempDir::new("module");
    let (mut app, ctx, _fake) = new_app(&td);
    let files: Vec<PathBuf> = [
        "ep01_basic_novel.epub",
        "ep04_mixed_rules.epub",
        "ep10_comic_point.epub",
        "ep12_no_images.epub",
    ]
    .iter()
    .map(|n| copy_fixture(&td, n))
    .collect();
    assert!(app.add_paths(&files).ok);
    app.wait_idle();
    frame(&mut app, &ctx);

    // Comic mode: 7-column header set, no `need` key in infos.
    let comic_headers: Vec<String> = view::column_headers("comic")
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(app.layout.clone().unwrap().table_headers, comic_headers);
    assert!(app.infos.values().all(|i| i.get("need").is_none()));

    // Switch to novel mode through the real segmented control -> rescan.
    let novel_tab = app.hits.rect("mode.novel").unwrap().center();
    click(&mut app, &ctx, novel_tab);
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);

    assert_eq!(app.config_state.config.module, "novel");
    assert_eq!(app.engine.config().module, "novel");
    let rep = app.layout.clone().unwrap();
    let novel_headers: Vec<String> = view::column_headers("novel")
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(rep.table_headers, novel_headers);
    assert_ne!(rep.table_headers, comic_headers);
    assert_eq!(rep.row_count, 4);
    assert_eq!(app.files.len(), 4);
    // Every info now comes from the novel scan (`need` key exists).
    assert!(app
        .infos
        .values()
        .all(|i| view::info_matches_module(i, "novel")));
    // Novel row model: ep01 (need 2) -> 需处理 2 张; ep10 (text) -> 已适配.
    let i0 = app.infos.get(&app.files[0]).unwrap();
    let row0 = view::row_model(&app.files[0], Some(i0), "novel", false, false);
    assert_eq!(row0.cells.len(), 5, "format,size + page/mixed/unrecognized");
    assert_eq!(row0.status.text, "需处理 2 张");
    assert_eq!(row0.status.tone, view::Tone::Warning);
    let i2 = app.infos.get(&app.files[2]).unwrap();
    let row2 = view::row_model(&app.files[2], Some(i2), "novel", false, false);
    assert_eq!(row2.status.text, "已适配");
    assert_eq!(row2.status.tone, view::Tone::Success);
    // Persisted config records the module.
    let cfg: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(td.path().join("config.json")).unwrap()).unwrap();
    assert_eq!(cfg["module"], "novel");

    // Switch back to comic -> rescan restores comic headers and infos.
    let comic_tab = app.hits.rect("mode.comic").unwrap().center();
    click(&mut app, &ctx, comic_tab);
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.module, "comic");
    let rep = app.layout.clone().unwrap();
    assert_eq!(rep.table_headers, comic_headers);
    assert!(app.infos.values().all(|i| i.get("need").is_none()));
    let i1 = app.infos.get(&app.files[1]).unwrap();
    let row1 = view::row_model(&app.files[1], Some(i1), "comic", false, false);
    assert_eq!(row1.status.text, "需放大");
}
