//! Node 30: comic target panel (brand/model dropdowns, manual size + presets,
//! rotation, quality/filter, device info, verdict refresh). Headless only.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, RawInput};
use mrz_core::comic::{verdict_of, Target, VerdictInfo};
use mrz_core::env_tools::ToolEnv;
use mrz_gui::dialogs::FakeDialogs;
use mrz_gui::ui::{WIN_H, WIN_W};
use mrz_gui::view;
use mrz_gui::{GuiApp, ThemeMode};
use serde_json::Value;

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!(
            "mrz_gui_n30_{}_{}_{}",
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

fn new_app_with(td: &TempDir, cfg_json: Option<&str>) -> (GuiApp, egui::Context) {
    let cfg_path = td.path().join("config.json");
    if let Some(txt) = cfg_json {
        fs::write(&cfg_path, txt).unwrap();
    }
    let fake = Arc::new(FakeDialogs::new());
    let mut app = GuiApp::new_headless(cfg_path, fixture_tools()).with_dialogs(fake);
    let (ctx, _) = mrz_gui::new_headless_context(ThemeMode::Light, true);
    let report = app.attach(&ctx, true);
    assert!(report.cjk_ok);
    (app, ctx)
}

fn new_app(td: &TempDir) -> (GuiApp, egui::Context) {
    new_app_with(td, None)
}

fn frame_with(app: &mut GuiApp, ctx: &egui::Context, events: Vec<Event>, modifiers: Modifiers) {
    let mut input: RawInput = mrz_gui::headless_input(WIN_W, WIN_H);
    input.events = events;
    let out = app.run_frame(ctx, input);
    assert!(!out.shapes.is_empty());
    let _ = modifiers;
}

fn frame(app: &mut GuiApp, ctx: &egui::Context) {
    frame_with(app, ctx, vec![], Modifiers::default());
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
        Modifiers::default(),
    );
    frame_with(
        app,
        ctx,
        vec![press_event(pos, false)],
        Modifiers::default(),
    );
    frame(app, ctx);
}

fn drag(app: &mut GuiApp, ctx: &egui::Context, from: Pos2, to: Pos2) {
    frame_with(
        app,
        ctx,
        vec![Event::PointerMoved(from), press_event(from, true)],
        Modifiers::default(),
    );
    frame_with(
        app,
        ctx,
        vec![Event::PointerMoved(to)],
        Modifiers::default(),
    );
    frame_with(app, ctx, vec![press_event(to, false)], Modifiers::default());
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
        Modifiers::default(),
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
        Modifiers::default(),
    );
    frame(app, ctx);
}

fn type_text(app: &mut GuiApp, ctx: &egui::Context, text: &str) {
    frame_with(
        app,
        ctx,
        vec![Event::Text(text.to_owned())],
        Modifiers::default(),
    );
    frame(app, ctx);
}

fn saved_cfg(td: &TempDir) -> Value {
    let text = fs::read_to_string(td.path().join("config.json")).expect("config.json saved");
    serde_json::from_str(&text).expect("config json")
}

fn target(app: &GuiApp) -> Target {
    mrz_gui::app::comic_target_from_config(&app.config_state.config, &app.catalog)
}

/// Expected verdict for a cached comic scan info under `target`.
fn expected_verdict(info: &Value, target: &Target) -> String {
    let err = info.get("err").and_then(Value::as_str).unwrap_or("");
    if !err.is_empty() {
        return "读取失败".to_owned();
    }
    let kind = info.get("kind").and_then(Value::as_str).unwrap_or("");
    if kind == "text" {
        return "文字版".to_owned();
    }
    let n_img = info.get("n_img").and_then(Value::as_u64).unwrap_or(0);
    if n_img == 0 {
        return info
            .get("verdict")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
    }
    let w = info.get("w_med").and_then(Value::as_i64).unwrap_or(0);
    let h = info.get("h_med").and_then(Value::as_i64).unwrap_or(0);
    verdict_of(&VerdictInfo::new(kind, n_img as u32, w, h), target).to_owned()
}

fn assert_verdicts_refreshed(app: &GuiApp, target: &Target, ctx_label: &str) {
    assert!(!app.files.is_empty());
    for p in &app.files {
        let info = app
            .infos
            .get(p)
            .unwrap_or_else(|| panic!("{ctx_label}: missing info {p}"));
        let exp = expected_verdict(info, target);
        assert_eq!(
            info["verdict"].as_str().unwrap_or(""),
            exp,
            "{ctx_label}: verdict of {p}"
        );
    }
}

fn popup_option_center(app: &GuiApp, id: &str, idx: usize) -> Pos2 {
    app.hits
        .rect(&format!("{id}.opt.{idx}"))
        .unwrap_or_else(|| {
            panic!(
                "missing popup option {id}.opt.{idx}; have {:?}",
                app.hits.ids()
            )
        })
        .center()
}

#[test]
fn brand_and_model_popovers_bind_cfg_engine_and_verdicts() {
    let td = TempDir::new("dd");
    let (mut app, ctx) = new_app(&td);
    let files = vec![
        copy_fixture(&td, "ep01_basic_novel.epub"),
        copy_fixture(&td, "ep04_mixed_rules.epub"),
    ];
    assert!(app.add_paths(&files).ok);
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);

    // Default merged model name is shown in full as tooltip on the trigger.
    let default_model = app.config_state.config.model.clone();
    assert!(
        default_model.contains(" / "),
        "expected merged default model: {default_model}"
    );
    assert_eq!(
        app.hits.get("dd.model").unwrap().tooltip.as_deref(),
        Some(default_model.as_str())
    );
    assert_eq!(
        app.hits.get("dd.brand").unwrap().tooltip.as_deref(),
        Some(app.config_state.config.brand.as_str())
    );
    assert!(app.open_dropdown.is_none());

    // ---- brand dropdown ----
    let brand_trigger = app.hits.rect("dd.brand").unwrap().center();
    click(&mut app, &ctx, brand_trigger);
    assert_eq!(app.open_dropdown.as_deref(), Some("dd.brand"));
    let brands: Vec<String> = app.catalog.brands.iter().map(|(b, _)| b.clone()).collect();
    assert!(brands.len() >= 2);
    for (i, b) in brands.iter().enumerate().take(8) {
        let e = app
            .hits
            .get(&format!("dd.brand.opt.{i}"))
            .unwrap_or_else(|| panic!("missing brand option {i}"));
        assert_eq!(e.label, *b);
        assert_eq!(e.tooltip.as_deref(), Some(b.as_str()));
    }
    let cur_brand = app.config_state.config.brand.clone();
    let cur_idx = brands.iter().position(|b| *b == cur_brand).unwrap_or(0);
    // Pick a brand that is actually visible in the (possibly scrolled) popup.
    let brand_popup = app
        .layout
        .as_ref()
        .and_then(|l| l.popup)
        .expect("brand popup rect");
    let pick_idx = (0..brands.len())
        .find(|i| {
            *i != cur_idx
                && app
                    .hits
                    .rect(&format!("dd.brand.opt.{i}"))
                    .is_some_and(|r| {
                        let c = r.center();
                        c.x >= brand_popup.x
                            && c.x <= brand_popup.x + brand_popup.w
                            && c.y >= brand_popup.y
                            && c.y <= brand_popup.y + brand_popup.h
                    })
        })
        .expect("a visible brand option other than the current one");
    let opt_pos = popup_option_center(&app, "dd.brand", pick_idx);
    click(&mut app, &ctx, opt_pos);
    frame(&mut app, &ctx);

    let new_brand = brands[pick_idx].clone();
    let new_models: Vec<String> = app
        .catalog
        .models(&new_brand)
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(app.config_state.config.brand, new_brand);
    assert_eq!(
        app.config_state.config.model, new_models[0],
        "brand change picks the first model of the brand"
    );
    assert!(app.open_dropdown.is_none(), "popover closes after choosing");
    assert!(
        !app.hits.contains("dd.brand.opt.0"),
        "popover items gone next frame"
    );
    // Target / engine config follow the catalog device.
    let dev = app.device().expect("device row");
    assert_eq!(
        (target(&app).w, target(&app).h),
        (dev.w as u32, dev.h as u32)
    );
    assert_eq!(app.engine.config().comic_target, target(&app));
    let cfg = saved_cfg(&td);
    assert_eq!(cfg["brand"], new_brand);
    assert_eq!(cfg["model"], new_models[0].as_str());
    assert_verdicts_refreshed(&app, &target(&app), "after brand change");

    // ---- model dropdown ----
    let model_trigger = app.hits.rect("dd.model").unwrap().center();
    click(&mut app, &ctx, model_trigger);
    assert_eq!(app.open_dropdown.as_deref(), Some("dd.model"));
    // Opening the popover scrolls the current selection into view (a brand can
    // have more models than the 8 visible rows, e.g. 掌阅 iReader).
    let selected_model = app.config_state.config.model.clone();
    let sel_idx = new_models
        .iter()
        .position(|m| *m == selected_model)
        .expect("selected model is an option");
    let popup = app
        .layout
        .as_ref()
        .and_then(|l| l.popup)
        .expect("popup rect");
    let sel_rect = app
        .hits
        .rect(&format!("dd.model.opt.{sel_idx}"))
        .expect("selected option hit");
    let sc = sel_rect.center();
    assert!(
        sc.x >= popup.x
            && sc.x <= popup.x + popup.w
            && sc.y >= popup.y
            && sc.y <= popup.y + popup.h,
        "selected option {sel_idx} at {sc:?} must be visible in popup {popup:?}"
    );
    for (i, m) in new_models.iter().enumerate().take(8) {
        let e = app
            .hits
            .get(&format!("dd.model.opt.{i}"))
            .expect("model option");
        assert_eq!(e.label, *m);
        assert_eq!(e.tooltip.as_deref(), Some(m.as_str()));
    }
    // Pick a different model within the visible rows (index 1 if available).
    let pick_model_idx = if new_models.len() > 1 && new_models[0] == app.config_state.config.model {
        1
    } else {
        0
    };
    let opt_pos = popup_option_center(&app, "dd.model", pick_model_idx);
    click(&mut app, &ctx, opt_pos);
    frame(&mut app, &ctx);
    let picked_model = new_models[pick_model_idx].clone();
    assert_eq!(app.config_state.config.model, picked_model);
    assert_eq!(
        app.hits.get("dd.model").unwrap().tooltip.as_deref(),
        Some(picked_model.as_str()),
        "hover shows the full model name"
    );
    let dev = app.device().expect("device row");
    assert_eq!(
        (target(&app).w, target(&app).h),
        (dev.w as u32, dev.h as u32)
    );
    assert_eq!(app.engine.config().comic_target, target(&app));
    assert_eq!(saved_cfg(&td)["model"], picked_model.as_str());
    assert_verdicts_refreshed(&app, &target(&app), "after model change");

    // ---- click outside closes a popover without changing the value ----
    let filter_trigger = app.hits.rect("dd.filter").unwrap().center();
    click(&mut app, &ctx, filter_trigger);
    assert_eq!(app.open_dropdown.as_deref(), Some("dd.filter"));
    assert!(app.hits.contains("dd.filter.opt.0"));
    let filter_before = app.config_state.config.filter.clone();
    // Click the 文件库 title area (non-interactive).
    click(&mut app, &ctx, Pos2::new(110.0, 34.0));
    assert!(
        app.open_dropdown.is_none(),
        "outside click closes the popover"
    );
    assert_eq!(app.config_state.config.filter, filter_before);
    assert!(!app.hits.contains("dd.filter.opt.0"));
}

#[test]
fn manual_mode_inputs_and_presets_refresh_target_and_verdicts() {
    let td = TempDir::new("manual");
    let (mut app, ctx) = new_app(&td);
    let files = vec![
        copy_fixture(&td, "ep01_basic_novel.epub"),
        copy_fixture(&td, "ep04_mixed_rules.epub"),
    ];
    assert!(app.add_paths(&files).ok);
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    assert_eq!(
        view::row_model(
            &app.files[1],
            app.infos.get(&app.files[1]),
            "comic",
            false,
            false
        )
        .status
        .text,
        "需放大"
    );

    // Switch to manual: inputs and presets appear; brand/model triggers vanish.
    let manual_tab = app.hits.rect("target.mode.manual").unwrap().center();
    click(&mut app, &ctx, manual_tab);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.mode, "manual");
    assert!(app.hits.contains("input.width"));
    assert!(app.hits.contains("input.height"));
    assert!(app.hits.contains("dd.preset"));
    assert!(!app.hits.contains("dd.brand"));
    assert!(!app.hits.contains("dd.model"));
    assert_eq!(
        view::row_model(
            &app.files[1],
            app.infos.get(&app.files[1]),
            "comic",
            false,
            false
        )
        .status
        .text,
        "需放大"
    );

    // Edit width: click input, type 1200, Enter.
    let w_pos = app.hits.rect("input.width").unwrap().center();
    click(&mut app, &ctx, w_pos);
    assert!(
        app.size_edit.is_some(),
        "clicking the width input starts editing"
    );
    type_text(&mut app, &ctx, "1200");
    press_key(&mut app, &ctx, Key::Enter);
    frame(&mut app, &ctx);
    assert!(app.size_edit.is_none());
    assert_eq!(app.config_state.config.width, 1200);
    assert_eq!(app.config_state.config.height, 1920);
    assert_eq!((target(&app).w, target(&app).h), (1200, 1920));
    assert_eq!(app.engine.config().comic_target, target(&app));
    // ep04 medians 1200x1000 fit 1200x1920 exactly -> 点对点.
    assert_verdicts_refreshed(&app, &target(&app), "after width edit");
    assert_eq!(
        view::row_model(
            &app.files[1],
            app.infos.get(&app.files[1]),
            "comic",
            false,
            false
        )
        .status
        .text,
        "点对点"
    );
    assert_eq!(
        view::row_model(
            &app.files[0],
            app.infos.get(&app.files[0]),
            "comic",
            false,
            false
        )
        .status
        .text,
        "需放大"
    );
    // Stats in the layout round follow the refreshed verdicts.
    let st = view::compute_stats(&app.files, &app.infos, "comic", false);
    assert_eq!((st.total, st.need, st.ok), (2, 1, 1));
    assert_eq!(saved_cfg(&td)["width"], 1200);

    // Edit height: click input, type 1000, Enter -> 1200x1000.
    let h_pos = app.hits.rect("input.height").unwrap().center();
    click(&mut app, &ctx, h_pos);
    type_text(&mut app, &ctx, "1000");
    press_key(&mut app, &ctx, Key::Enter);
    frame(&mut app, &ctx);
    assert_eq!(
        (
            app.config_state.config.width,
            app.config_state.config.height
        ),
        (1200, 1000)
    );
    assert_eq!((target(&app).w, target(&app).h), (1200, 1000));
    assert_verdicts_refreshed(&app, &target(&app), "after height edit");

    // Invalid values are rejected (range 100..=20000), config unchanged.
    let h_pos = app.hits.rect("input.height").unwrap().center();
    click(&mut app, &ctx, h_pos);
    type_text(&mut app, &ctx, "50");
    press_key(&mut app, &ctx, Key::Enter);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.height, 1000);
    let w_pos = app.hits.rect("input.width").unwrap().center();
    click(&mut app, &ctx, w_pos);
    type_text(&mut app, &ctx, "999999"); // truncated to 5 digits (99999) -> > 20000
    press_key(&mut app, &ctx, Key::Enter);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.width, 1200);
    assert!(app.size_edit.is_none());

    // Escape cancels an edit.
    let w_pos = app.hits.rect("input.width").unwrap().center();
    click(&mut app, &ctx, w_pos);
    type_text(&mut app, &ctx, "1300");
    press_key(&mut app, &ctx, Key::Escape);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.width, 1200);
    assert!(app.size_edit.is_none());

    // Clicking elsewhere blurs (commits a valid value).
    let w_pos = app.hits.rect("input.width").unwrap().center();
    click(&mut app, &ctx, w_pos);
    type_text(&mut app, &ctx, "1300");
    click(&mut app, &ctx, Pos2::new(930.0, 92.0)); // inspector header area (non-input)
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.width, 1300);
    assert!(app.size_edit.is_none());
    assert_eq!((target(&app).w, target(&app).h), (1300, 1000));

    // Preset: open dd.preset and pick 1920 高 (1440 x 1920).
    let preset_trigger = app.hits.rect("dd.preset").unwrap().center();
    click(&mut app, &ctx, preset_trigger);
    assert_eq!(app.open_dropdown.as_deref(), Some("dd.preset"));
    assert_eq!(
        app.hits.get("dd.preset.opt.0").unwrap().label,
        view::PRESETS[0].0
    );
    assert_eq!(
        app.hits.get("dd.preset.opt.0").unwrap().tooltip.as_deref(),
        Some("1920 高（掌阅 Ocean 3 Plus，8 寸） → 1440 × 1920")
    );
    let opt0 = popup_option_center(&app, "dd.preset", 0);
    click(&mut app, &ctx, opt0);
    frame(&mut app, &ctx);
    assert_eq!(
        (
            app.config_state.config.width,
            app.config_state.config.height
        ),
        (1440, 1920)
    );
    assert_eq!((target(&app).w, target(&app).h), (1440, 1920));
    assert!(app.open_dropdown.is_none());
    assert_verdicts_refreshed(&app, &target(&app), "after preset");
    let st = view::compute_stats(&app.files, &app.infos, "comic", false);
    assert_eq!((st.total, st.need, st.ok), (2, 2, 0));
    assert_eq!(saved_cfg(&td)["height"], 1920);

    // Back to 型号库 (auto): brand/model triggers return; target = device.
    let auto_tab = app.hits.rect("target.mode.auto").unwrap().center();
    click(&mut app, &ctx, auto_tab);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.mode, "auto");
    assert!(app.hits.contains("dd.brand"));
    assert!(app.hits.contains("dd.model"));
    assert!(!app.hits.contains("input.width"));
    let dev = app.device().expect("device row");
    assert_eq!(
        (target(&app).w, target(&app).h),
        (dev.w as u32, dev.h as u32)
    );
    assert_verdicts_refreshed(&app, &target(&app), "back to auto");
}

#[test]
fn rotation_quality_and_filter_bind_cfg_engine_and_config_file() {
    let td = TempDir::new("opts");
    let (mut app, ctx) = new_app(&td);
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);

    // ---- rotation ----
    assert!(!app.config_state.config.rotate_spread);
    assert!(!app.hits.get("rot.dir.cw").unwrap().enabled);
    assert!(!app.hits.get("rot.dir.ccw").unwrap().enabled);
    // Disabled direction clicks are ignored.
    let ccw = app.hits.rect("rot.dir.ccw").unwrap().center();
    click(&mut app, &ctx, ccw);
    assert_eq!(app.config_state.config.rotate_dir, 1);

    // Toggle on: direction segment becomes enabled; engine config follows.
    let toggle = app.hits.rect("rot.toggle").unwrap().center();
    click(&mut app, &ctx, toggle);
    frame(&mut app, &ctx);
    assert!(app.config_state.config.rotate_spread);
    assert!(app.engine.config().rotate_spread);
    assert!(app.hits.get("rot.dir.ccw").unwrap().enabled);
    let ccw = app.hits.rect("rot.dir.ccw").unwrap().center();
    click(&mut app, &ctx, ccw);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.rotate_dir, 2);
    assert_eq!(app.engine.config().rotate_dir, 2);
    let cw = app.hits.rect("rot.dir.cw").unwrap().center();
    click(&mut app, &ctx, cw);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.rotate_dir, 1);
    assert_eq!(app.engine.config().rotate_dir, 1);
    let cfg = saved_cfg(&td);
    assert_eq!(cfg["rotate_spread"], true);
    assert_eq!(cfg["rotate_dir"], 1);
    // Toggle off again: segment disabled; dir stays 1.
    let toggle = app.hits.rect("rot.toggle").unwrap().center();
    click(&mut app, &ctx, toggle);
    frame(&mut app, &ctx);
    assert!(!app.config_state.config.rotate_spread);
    assert!(!app.engine.config().rotate_spread);
    assert!(!app.hits.get("rot.dir.ccw").unwrap().enabled);

    // ---- quality slider ----
    let slider = app.hits.rect("render.quality").unwrap();
    let track_l = slider.min.x + 6.0;
    let track_w = slider.width() - 12.0;
    let x_for = |v: i64| track_l + (v - 1) as f32 / 7.0 * track_w;
    assert_eq!(app.config_state.config.quality, 2);
    click(&mut app, &ctx, Pos2::new(x_for(6), slider.center().y));
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.quality, 6);
    assert_eq!(app.engine.config().quality, 6);
    assert_eq!(saved_cfg(&td)["quality"], 6);
    // Drag to the far right -> 8.
    let slider = app.hits.rect("render.quality").unwrap();
    let from = Pos2::new(
        slider.min.x + 6.0 + (2.0 - 1.0) / 7.0 * (slider.width() - 12.0),
        slider.center().y,
    );
    let to = Pos2::new(slider.max.x, slider.center().y);
    drag(&mut app, &ctx, from, to);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.quality, 8);
    assert_eq!(app.engine.config().quality, 8);
    // Drag to the far left -> 1.
    let slider = app.hits.rect("render.quality").unwrap();
    drag(
        &mut app,
        &ctx,
        Pos2::new(slider.max.x - 8.0, slider.center().y),
        Pos2::new(slider.min.x, slider.center().y),
    );
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.quality, 1);
    assert_eq!(saved_cfg(&td)["quality"], 1);

    // ---- filter dropdown ----
    let f_trigger = app.hits.rect("dd.filter").unwrap().center();
    click(&mut app, &ctx, f_trigger);
    assert_eq!(app.open_dropdown.as_deref(), Some("dd.filter"));
    for (i, (_, label)) in view::FILTERS.iter().enumerate() {
        let e = app
            .hits
            .get(&format!("dd.filter.opt.{i}"))
            .unwrap_or_else(|| panic!("filter opt {i}"));
        assert_eq!(e.label, *label);
    }
    let opt = popup_option_center(&app, "dd.filter", 1); // lanczos
    click(&mut app, &ctx, opt);
    frame(&mut app, &ctx);
    assert_eq!(app.config_state.config.filter, "lanczos");
    assert_eq!(app.engine.config().filter, "lanczos");
    assert_eq!(saved_cfg(&td)["filter"], "lanczos");
    assert!(app.open_dropdown.is_none());
    // Clicking the trigger again toggles the popover closed without changes.
    let f_trigger = app.hits.rect("dd.filter").unwrap().center();
    click(&mut app, &ctx, f_trigger);
    assert_eq!(app.open_dropdown.as_deref(), Some("dd.filter"));
    let f_trigger = app.hits.rect("dd.filter").unwrap().center();
    click(&mut app, &ctx, f_trigger);
    assert!(app.open_dropdown.is_none());
    assert_eq!(app.config_state.config.filter, "lanczos");
}

#[test]
fn legacy_and_manual_configs_load_show_correct_state_and_verdicts() {
    // (a) Old config: removed brand (Amazon Kindle), manual 1200x1000, options set.
    let td = TempDir::new("oldcfg");
    let old = r#"{
      "mode": "manual",
      "brand": "Amazon Kindle",
      "model": "Kindle Paperwhite 5",
      "width": 1200,
      "height": 1000,
      "rotate_spread": true,
      "rotate_dir": 2,
      "quality": 7,
      "filter": "bicubic",
      "module": "comic"
    }"#;
    let (mut app, ctx) = new_app_with(&td, Some(old));
    assert_ne!(app.config_state.config.brand, "Amazon Kindle");
    assert!(
        app.device().is_some(),
        "removed brand normalized to a valid device"
    );
    assert_eq!(app.config_state.config.mode, "manual");
    assert_eq!(
        (
            app.config_state.config.width,
            app.config_state.config.height
        ),
        (1200, 1000)
    );
    assert!(app.config_state.config.rotate_spread);
    assert_eq!(app.config_state.config.rotate_dir, 2);
    assert_eq!(app.config_state.config.quality, 7);
    assert_eq!(app.config_state.config.filter, "bicubic");
    let files = vec![
        copy_fixture(&td, "ep01_basic_novel.epub"),
        copy_fixture(&td, "ep04_mixed_rules.epub"),
    ];
    assert!(app.add_paths(&files).ok);
    app.wait_idle();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    // Manual UI shown: inputs + preset present, brand/model triggers hidden.
    assert!(app.hits.contains("input.width"));
    assert!(app.hits.contains("dd.preset"));
    assert!(!app.hits.contains("dd.brand"));
    assert!(app.hits.get("rot.dir.ccw").unwrap().enabled);
    // Verdicts follow the manual 1200x1000 target: ep04 point-perfect, ep01 需放大.
    assert_eq!(target(&app).w, 1200);
    assert_eq!(target(&app).h, 1000);
    assert_eq!(
        view::row_model(
            &app.files[1],
            app.infos.get(&app.files[1]),
            "comic",
            false,
            false
        )
        .status
        .text,
        "点对点"
    );
    assert_eq!(
        view::row_model(
            &app.files[0],
            app.infos.get(&app.files[0]),
            "comic",
            false,
            false
        )
        .status
        .text,
        "需放大"
    );
    assert_eq!(app.engine.config().filter, "bicubic");
    assert_eq!(app.engine.config().quality, 7);
    assert!(app.engine.config().rotate_spread);
    assert_eq!(app.engine.config().rotate_dir, 2);

    // (b) Legacy alias model name in auto mode normalizes to the merged row.
    let td2 = TempDir::new("alias");
    let legacy =
        r#"{"brand":"掌阅 iReader","model":"Ocean 3 Plus","mode":"auto","module":"comic"}"#;
    let (mut app2, ctx2) = new_app_with(&td2, Some(legacy));
    let canonical = app2.catalog.canonical_model("掌阅 iReader", "Ocean 3 Plus");
    assert_eq!(canonical, "Ocean 3 Plus / Ocean 4 Plus 典藏版");
    assert_eq!(app2.config_state.config.model, canonical);
    let dev = app2.device().expect("device row for merged model");
    assert_eq!((dev.w, dev.h), (1440, 1920));
    frame(&mut app2, &ctx2);
    frame(&mut app2, &ctx2);
    assert_eq!(
        app2.hits.get("dd.model").unwrap().tooltip.as_deref(),
        Some(canonical.as_str()),
        "trigger hover shows the full merged model name"
    );
    // Popup lists the merged name and marks the current selection.
    let trigger = app2.hits.rect("dd.model").unwrap().center();
    click(&mut app2, &ctx2, trigger);
    let models = app2.catalog.models("掌阅 iReader");
    let sel = models.iter().position(|m| *m == canonical).unwrap();
    if sel < 8 {
        let e = app2
            .hits
            .get(&format!("dd.model.opt.{sel}"))
            .expect("selected model option");
        assert_eq!(e.label, canonical);
    }
    let dev_view = view::device_view(app2.device());
    assert_eq!(dev_view.resolution, "1440 × 1920");
    assert_eq!(dev_view.meta, "8 英寸 · 300 ppi");
    assert!(!dev_view.uncertain);

    // (c) Uncertain device: note/uncertain rows add height to the target card.
    let td3 = TempDir::new("uncertain");
    let (mut app3, ctx3) = new_app(&td3);
    let found = app3.catalog.brands.iter().find_map(|(brand, devs)| {
        devs.iter()
            .find(|d| !d.certain)
            .map(|d| (brand.clone(), d.model.clone()))
    });
    if let Some((brand, model)) = found {
        app3.set_brand(&brand);
        app3.set_model(&model);
        frame(&mut app3, &ctx3);
        frame(&mut app3, &ctx3);
        let dv = view::device_view(app3.device());
        assert!(dv.uncertain, "expected an uncertain device");
        assert_eq!(
            app3.hits.get("dd.model").unwrap().tooltip.as_deref(),
            Some(model.as_str())
        );
        // Target card grows by 16 (note, if shown) + 20 (uncertain warning).
        let expected_h = 216.0 + if dv.note.is_some() { 16.0 } else { 0.0 } + 20.0;
        let report = app3.layout.clone().unwrap();
        let target_h = report.inspector_cards[0].1.h;
        assert!(
            (target_h - expected_h).abs() < 0.01,
            "target card height {target_h}, expected {expected_h} (note={:?})",
            dv.note
        );
        // And the inspector still scrolls if needed instead of overflowing the screen.
        let insp = report.inspector;
        assert!(insp.y + insp.h <= WIN_H);
    }
}
