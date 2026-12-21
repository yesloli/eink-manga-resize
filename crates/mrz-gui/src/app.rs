//! Application state and frame entry for the native GUI (nodes 27–32).
//!
//! The render code is split so that everything except the actual winit window
//! can run headlessly: tests create an [`eframe::egui::Context`] and call
//! [`GuiApp::run_frame`], and `mrz-gui --selftest` runs the same path without
//! opening a window.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Ui};
use mrz_core::calib_page;
use mrz_core::calib_shot;
use mrz_core::catalog::{DynamicCatalog, DynamicDevice};
use mrz_core::comic::Target;
use mrz_core::config::Config;
use mrz_core::config_store::{self, ConfigState};
use mrz_core::env_tools::ToolEnv;
use mrz_core::error::MrzError;
use mrz_core::novel::NovelTarget;
use mrz_core::task_engine::{AddResult, EngineConfig, Event, TaskEngine};

use crate::dialogs::{DialogsHandle, FakeDialogs, SystemDialogs};
use crate::fonts::{self, FontInstall};
use crate::theme::{self, ThemeMode, Tokens};
use crate::ui::LayoutReport;
use crate::widgets::HitMap;

/// One line in the 运行日志 panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub time: String,
    pub level: String,
    pub msg: String,
}

/// Studio Calibre download page (env modal / Calibre-gate modal).
pub const CALIBRE_URL: &str = "https://calibre-ebook.com/download_windows";

/// Which numeric input is being edited inline (node 30 comic width/height,
/// node 31 novel screen width/height/column).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeField {
    Width,
    Height,
    NvWidth,
    NvHeight,
    NvCol,
}

impl SizeField {
    /// Hit-map id of the input rectangle (used for blur detection and dumps).
    pub fn hit_id(self) -> &'static str {
        match self {
            Self::Width => "input.width",
            Self::Height => "input.height",
            Self::NvWidth => "nv.input.w",
            Self::NvHeight => "nv.input.h",
            Self::NvCol => "nv.input.col",
        }
    }

    pub fn dump_name(self) -> &'static str {
        match self {
            Self::Width => "width",
            Self::Height => "height",
            Self::NvWidth => "nv_w",
            Self::NvHeight => "nv_h",
            Self::NvCol => "nv_col",
        }
    }
}

/// External tool whose configured path can be overridden in the env modal
/// (node 33: writes back to `cfg.ffmpeg` / `cfg.calibre`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    Ffmpeg,
    Calibre,
}

impl ToolKind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Ffmpeg => "ffmpeg",
            Self::Calibre => "calibre",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Ffmpeg => "ffmpeg",
            Self::Calibre => "Calibre",
        }
    }
    pub fn pick_title(self) -> &'static str {
        match self {
            Self::Ffmpeg => "选择 ffmpeg 可执行文件",
            Self::Calibre => "选择 Calibre 的 ebook-convert.exe",
        }
    }
}

/// Button style of a modal action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModalButton {
    Primary,
    Ghost,
    Danger,
}

/// One modal action button (`value` is passed back to [`GuiApp::modal_action`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ModalAction {
    pub label: String,
    pub value: String,
    pub kind: ModalButton,
}

/// What a modal is for; drives how action values are interpreted.
#[derive(Debug, Clone, PartialEq)]
pub enum ModalKind {
    /// Plain information dialog (any action / backdrop / Esc just closes it).
    Info,
    /// `清空列表？` confirmation (node 32).
    ConfirmClear,
    /// `原地覆盖源文件？` confirmation (node 32).
    ConfirmInplace,
    /// `处理 MOBI / AZW3 需要 Calibre` with 取消 / 打开下载页 / 跳过 (node 32).
    Calibre { apply: bool },
    /// External tools status + 重新检测 / 打开 Calibre 下载页 (node 32).
    Env,
}

/// One tool row inside the environment modal.
#[derive(Debug, Clone, PartialEq)]
pub struct EnvRow {
    pub name: String,
    pub ok: bool,
    pub path: String,
}

/// Modal dialog state (node 31 introduced the mechanism for calibration,
/// node 32 uses it for confirmations / Calibre / environment).
#[derive(Debug, Clone, PartialEq)]
pub struct Modal {
    pub title: String,
    /// Plain-text body paragraphs (wrapped by the renderer).
    pub body: Vec<String>,
    pub actions: Vec<ModalAction>,
    pub kind: ModalKind,
    /// Structured rows for [`ModalKind::Env`] (empty otherwise).
    pub env_rows: Vec<EnvRow>,
}

/// One transient toast (Studio bottom-centre toast stack).
#[derive(Debug, Clone, PartialEq)]
pub struct Toast {
    pub id: u64,
    pub message: String,
    /// `ok` | `warn` | `err` | `info`.
    pub level: String,
    pub created: Instant,
    pub ttl_ms: u64,
}

/// Calibration screenshot recognition result shown in the novel target card.
#[derive(Debug, Clone, PartialEq)]
pub struct CalibResult {
    pub head: String,
    pub warn: Option<String>,
    pub reason: Option<String>,
}

/// Test seam for `重新检测` (real apps probe [`ToolEnv::from_config`]).
pub type RedetectFn = Arc<dyn Fn(&Config) -> ToolEnv + Send + Sync>;

/// Test seam for opening a URL / folder in the OS shell (returns success).
pub type UrlOpener = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// Summary of the last `done` event (node 32 will render it in the footer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoneStats {
    pub done: usize,
    pub skipped: usize,
    pub failed: usize,
    pub stopped: bool,
    pub open_dir: String,
}

/// Local wall-clock time `HH:MM:SS` for log lines (kernel32 on Windows; the
/// GUI only targets Windows, other platforms get a zero placeholder).
#[cfg(windows)]
pub fn local_hms() -> String {
    #[repr(C)]
    struct SystemTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLocalTime(lp_system_time: *mut SystemTime);
    }
    let mut st = SystemTime {
        year: 0,
        month: 0,
        day_of_week: 0,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        milliseconds: 0,
    };
    // SAFETY: GetLocalTime only writes the SYSTEMTIME struct.
    unsafe { GetLocalTime(&mut st) };
    format!("{:02}:{:02}:{:02}", st.hour, st.minute, st.second)
}

#[cfg(not(windows))]
pub fn local_hms() -> String {
    "00:00:00".to_owned()
}

/// Python Studio `_target_from_cfg(cfg, "comic")`.
///
/// `mode == "auto"` uses the catalog device `(w, h)` when the brand/model
/// exists; otherwise (manual mode or unknown device) falls back to the manual
/// `width` x `height`.
pub fn comic_target_from_config(cfg: &Config, catalog: &DynamicCatalog) -> Target {
    if cfg.mode != "manual" {
        if let Some(devs) = catalog.devices(&cfg.brand) {
            if let Some(d) = devs.iter().find(|d| d.model == cfg.model) {
                return Target::new(d.w, d.h);
            }
        }
    }
    Target::new(cfg.width, cfg.height)
}

/// Python Studio `_target_from_cfg(cfg, "novel")`.
pub fn novel_target_from_config(cfg: &Config) -> NovelTarget {
    let rot_dir = if cfg.nv_rot == 2 { 2 } else { 1 };
    NovelTarget::new(cfg.nv_w, cfg.nv_h, cfg.nv_col, cfg.nv_rot_on, rot_dir)
}

/// Build the engine configuration from the persisted config (same fields as
/// Studio `start()` passes to the engine).
pub fn engine_config_from_config(cfg: &Config, catalog: &DynamicCatalog) -> EngineConfig {
    EngineConfig::from_config(
        cfg,
        comic_target_from_config(cfg, catalog),
        novel_target_from_config(cfg),
    )
}

/// The native GUI application state.
pub struct GuiApp {
    pub config_path: PathBuf,
    pub config_state: ConfigState,
    pub catalog: DynamicCatalog,
    pub engine: TaskEngine,
    pub tool_env: ToolEnv,
    pub theme: ThemeMode,
    pub font_report: Option<FontInstall>,
    pub logs: Vec<LogEntry>,
    /// Mirror of engine files (GUI order == engine order).
    pub files: Vec<String>,
    /// Mirror of engine scan infos keyed by absolute path.
    pub infos: HashMap<String, serde_json::Value>,
    /// Selected rows (click = single, Ctrl+click = toggle; node 29).
    pub selected: BTreeSet<String>,
    /// True while the engine's background scan worker is running.
    pub scanning: bool,
    /// Scan/progress counter `(i, n)` when available.
    pub progress: Option<(usize, usize)>,
    /// Result of the last processing `done` event.
    pub last_done: Option<DoneStats>,
    /// Log panel expanded/collapsed state.
    pub log_expanded: bool,
    /// Open dropdown id (`dd.brand`, `dd.model`, `dd.preset`, `dd.filter`).
    pub open_dropdown: Option<String>,
    /// True once the freshly opened popover has scrolled its selection into view.
    pub popup_scroll_applied: bool,
    /// Inline edit buffer for a numeric input (node 30 comic, node 31 novel).
    pub size_edit: Option<(SizeField, String)>,
    /// Inline edit buffer for the custom output directory (node 32).
    pub out_edit: Option<String>,
    /// Engine busy snapshot from the last poll (scan or run).
    pub busy: bool,
    /// Engine phase snapshot (`""` / `"scan"` / `"run"`).
    pub phase: String,
    /// Whether the last started run was a real apply (`true`) or preview (`false`).
    pub last_apply: bool,
    /// True after the user pressed 停止 until the run goes idle.
    pub stopping: bool,
    /// Image-level progress inside the current book (`sub` event, node 32).
    pub sub_progress: Option<(usize, usize)>,
    /// Pending debounced novel rescan (Studio `scheduleNovelRescan`, 650 ms).
    pub novel_rescan_deadline: Option<Instant>,
    /// Last screenshot calibration result shown in the novel card (node 31).
    pub calib_result: Option<CalibResult>,
    /// Active modal dialog, if any (node 31/32).
    pub modal: Option<Modal>,
    /// Active toasts, oldest first (max 4).
    pub toasts: Vec<Toast>,
    pub next_toast_id: u64,
    /// Tool re-detection seam (tests inject a fake environment).
    pub redetect_fn: RedetectFn,
    /// Shell-open seam (Calibre download page / output folder).
    pub url_opener: UrlOpener,
    /// Native file dialog provider (SystemDialogs in the app, FakeDialogs in tests).
    pub dialogs: DialogsHandle,
    /// True while files are being dragged over the window.
    pub drag_hover: bool,
    /// Anchor index for Shift+click range selection.
    pub selection_anchor: Option<usize>,
    /// Interactive regions recorded during the latest frame.
    pub hits: HitMap,
    /// Layout metrics of the latest frame.
    pub layout: Option<LayoutReport>,
    /// Directory polled for open requests handed off by a second instance
    /// (node 33; `None` in headless tests unless injected).
    pub open_inbox: Option<PathBuf>,
    /// Win32 HWND of the live window once resolved (node 33 title bar theming).
    pub window_hwnd: Option<isize>,
    /// Theme last pushed to DWM for the title bar (avoids redundant calls).
    pub applied_title_theme: Option<ThemeMode>,
    /// Taskbar progress helper (`ITaskbarList3`, node 35 extra). Created lazily
    /// on the UI thread once a real window exists.
    pub taskbar: Option<crate::taskbar::Taskbar>,
    /// Whether taskbar creation was attempted (avoids retrying each frame).
    pub taskbar_attempted: bool,
    /// Whether tray icon installation was attempted (avoids retrying).
    pub tray_attempted: bool,
}

impl GuiApp {
    /// Real app construction: load `%APPDATA%\MangaResize\config.json` and
    /// probe the environment (ffmpeg / Calibre / PDFium).
    pub fn new(config_path: PathBuf) -> Self {
        let state = config_store::load_config(&config_path);
        let tool_env = ToolEnv::from_config(&state.config);
        Self::from_parts(
            config_path,
            state,
            tool_env,
            Arc::new(SystemDialogs) as DialogsHandle,
        )
    }

    /// Test / selftest construction with an injected tool environment and a
    /// recording fake dialog provider (never opens a real dialog).
    pub fn new_headless(config_path: PathBuf, tool_env: ToolEnv) -> Self {
        let state = config_store::load_config(&config_path);
        Self::from_parts(
            config_path,
            state,
            tool_env,
            Arc::new(FakeDialogs::new()) as DialogsHandle,
        )
    }

    /// Replace the dialog provider (tests inject a shared `Arc<FakeDialogs>`).
    pub fn with_dialogs(mut self, dialogs: DialogsHandle) -> Self {
        self.dialogs = dialogs;
        self
    }

    /// Replace the `重新检测` tool probe (tests inject a deterministic env).
    pub fn with_redetect(mut self, f: RedetectFn) -> Self {
        self.redetect_fn = f;
        self
    }

    /// Replace the shell opener (tests record URLs/folders instead of
    /// launching a browser or Explorer).
    pub fn with_url_opener(mut self, f: UrlOpener) -> Self {
        self.url_opener = f;
        self
    }

    /// Poll `dir` for open requests from a second instance (node 33). The
    /// real binary injects `[instance::default_inbox_dir]`; tests inject a
    /// temp directory so they never touch `%LOCALAPPDATA%`.
    pub fn with_open_inbox(mut self, dir: PathBuf) -> Self {
        self.open_inbox = Some(dir);
        self
    }

    fn from_parts(
        config_path: PathBuf,
        state: ConfigState,
        tool_env: ToolEnv,
        dialogs: DialogsHandle,
    ) -> Self {
        let catalog = DynamicCatalog::with_custom(&state.config.custom_devices);
        let engine_cfg = engine_config_from_config(&state.config, &catalog);
        let engine = TaskEngine::new(engine_cfg);
        let mut app = Self {
            config_path,
            config_state: state,
            catalog,
            engine,
            tool_env,
            theme: ThemeMode::Light,
            font_report: None,
            logs: Vec::new(),
            files: Vec::new(),
            infos: HashMap::new(),
            selected: BTreeSet::new(),
            scanning: false,
            progress: None,
            last_done: None,
            log_expanded: true,
            open_dropdown: None,
            popup_scroll_applied: true,
            size_edit: None,
            out_edit: None,
            busy: false,
            phase: String::new(),
            last_apply: true,
            stopping: false,
            sub_progress: None,
            novel_rescan_deadline: None,
            calib_result: None,
            modal: None,
            toasts: Vec::new(),
            next_toast_id: 1,
            redetect_fn: Arc::new(|cfg: &Config| ToolEnv::from_config(cfg)),
            url_opener: Arc::new(|target: &str| shell_open(target)),
            dialogs,
            drag_hover: false,
            selection_anchor: None,
            hits: HitMap::default(),
            layout: None,
            open_inbox: None,
            window_hwnd: None,
            applied_title_theme: None,
            taskbar: None,
            taskbar_attempted: false,
            tray_attempted: false,
        };
        app.push_log(
            "info",
            format!(
                "{} · 原生界面 {}（引擎与经典界面共用设置）",
                mrz_core::APP_NAME,
                mrz_core::APP_VERSION
            ),
        );
        for l in app.tool_env.logs() {
            app.push_log(l.level, l.msg);
        }
        app
    }

    /// Append a log line with the current local time.
    pub fn push_log(&mut self, level: &str, msg: impl Into<String>) {
        self.logs.push(LogEntry {
            time: local_hms(),
            level: level.to_owned(),
            msg: msg.into(),
        });
    }

    /// Current palette.
    pub fn tokens(&self) -> Tokens {
        theme::tokens(self.theme)
    }

    /// Install fonts + theme on `ctx`. `add_system_provider` must be `true`
    /// only for standalone headless contexts (eframe adds the provider itself).
    pub fn attach(&mut self, ctx: &egui::Context, add_system_provider: bool) -> FontInstall {
        let report = fonts::install(ctx, add_system_provider);
        theme::apply_theme(ctx, self.theme);
        self.font_report = Some(report.clone());
        report
    }

    /// Switch theme (both style variants are pre-installed by `theme::apply_theme`).
    pub fn set_theme(&mut self, ctx: &egui::Context, mode: ThemeMode) {
        self.theme = mode;
        theme::apply_theme(ctx, mode);
    }

    /// Toggle light/dark.
    pub fn toggle_theme(&mut self, ctx: &egui::Context) {
        self.set_theme(ctx, self.theme.toggled());
    }

    /// Save the current config (atomic, node 23). Unknown keys are preserved.
    pub fn save_config(&self) -> Result<(), MrzError> {
        config_store::save_config(&self.config_path, &self.config_state).map_err(MrzError::from)
    }

    /// Save and log a readable error on failure (settings changes).
    pub fn save_config_quietly(&mut self) {
        if let Err(err) = self.save_config() {
            self.push_log("err", format!("保存设置失败：{err}"));
        }
    }

    /// The selected catalog device row (comic auto mode), if present.
    pub fn device(&self) -> Option<&DynamicDevice> {
        let cfg = &self.config_state.config;
        self.catalog
            .devices(&cfg.brand)?
            .iter()
            .find(|d| d.model == cfg.model)
    }

    /// Change the working module (`comic` / `novel`). Mirrors Studio: update
    /// config + engine, persist, and rescan all files (the scan payload differs
    /// per module).
    pub fn set_module(&mut self, module: &str) {
        let module = if module == "novel" { "novel" } else { "comic" };
        if self.config_state.config.module == module {
            return;
        }
        if self.busy_run() {
            // Studio `setModule`: refuse to switch modules mid-processing.
            self.push_toast("warn", "正在处理，等当前任务结束再切换模块", 3000);
            return;
        }
        self.config_state.config.module = module.to_owned();
        self.open_dropdown = None;
        self.size_edit = None;
        self.out_edit = None;
        self.novel_rescan_deadline = None;
        self.calib_result = None;
        self.last_done = None;
        self.sub_progress = None;
        self.sync_engine_config();
        self.save_config_quietly();
        if !self.files.is_empty() && !self.engine.is_busy() {
            // Studio `setModule`: cached infos are dropped so every row shows
            // 扫描中 until the rescan delivers the new module's payload.
            self.infos.clear();
            let _ = self.engine.rescan();
        }
    }

    // ------------------------------------------------------------------
    // Node 30: comic target panel actions (mirror Studio app.js handlers)
    // ------------------------------------------------------------------

    /// Open/close a dropdown popover by id (`dd.brand`, `dd.model`, ...).
    pub fn toggle_dropdown(&mut self, id: &str) {
        if self.open_dropdown.as_deref() == Some(id) {
            self.open_dropdown = None;
        } else {
            self.open_dropdown = Some(id.to_owned());
            self.popup_scroll_applied = false;
        }
    }

    /// Comic target changed (brand / model / mode / manual size / preset):
    /// update the engine target, refresh cached comic verdicts in place
    /// (Studio `update_comic_verdicts`, no rescan) and persist the config.
    fn on_comic_target_changed(&mut self) {
        let target = comic_target_from_config(&self.config_state.config, &self.catalog);
        self.sync_engine_config();
        if self.config_state.config.module == "comic" {
            let _ = self.engine.update_comic_verdicts(&target);
            self.infos = self.engine.infos();
        }
        self.save_config_quietly();
    }

    /// Brand dropdown changed: normalize to the first model of that brand
    /// (Studio `fillBrandModels(brand, "")`).
    pub fn set_brand(&mut self, brand: &str) {
        if !self.catalog.brands.iter().any(|(b, _)| b == brand) {
            return;
        }
        if self.config_state.config.brand == brand {
            self.open_dropdown = None;
            return;
        }
        self.config_state.config.brand = brand.to_owned();
        self.config_state.config.model = self
            .catalog
            .models(brand)
            .first()
            .map(|m| (*m).to_owned())
            .unwrap_or_default();
        self.open_dropdown = None;
        self.on_comic_target_changed();
    }

    /// Model dropdown changed (option text is the full merged model name).
    pub fn set_model(&mut self, model: &str) {
        let brand = self.config_state.config.brand.clone();
        if !self.catalog.models(&brand).contains(&model) {
            return;
        }
        self.open_dropdown = None;
        if self.config_state.config.model == model {
            return;
        }
        self.config_state.config.model = model.to_owned();
        self.on_comic_target_changed();
    }

    /// Target mode segment: `auto` (catalog device) / `manual` (width x height).
    pub fn set_mode(&mut self, mode: &str) {
        let mode = if mode == "manual" { "manual" } else { "auto" };
        self.open_dropdown = None;
        if self.config_state.config.mode == mode {
            return;
        }
        self.config_state.config.mode = mode.to_owned();
        self.on_comic_target_changed();
    }

    /// Manual width / height commit (`100..=20000` like Studio `readIntInput`).
    /// Only applicable in manual mode; returns true when a value was applied.
    pub fn set_manual_size(&mut self, width: Option<i64>, height: Option<i64>) -> bool {
        if self.config_state.config.mode != "manual" {
            return false;
        }
        let valid = |v: i64| (100..=20000).contains(&v);
        if let Some(w) = width {
            if !valid(w) {
                return false;
            }
        }
        if let Some(h) = height {
            if !valid(h) {
                return false;
            }
        }
        let mut changed = false;
        if let Some(w) = width {
            if self.config_state.config.width != w {
                self.config_state.config.width = w;
                changed = true;
            }
        }
        if let Some(h) = height {
            if self.config_state.config.height != h {
                self.config_state.config.height = h;
                changed = true;
            }
        }
        if changed {
            self.on_comic_target_changed();
        }
        true
    }

    /// Apply the quick-fill resolution preset `idx` (height -> width via the
    /// Studio formula `round(h * 0.375) * 2`), manual mode only.
    pub fn apply_preset(&mut self, idx: usize) -> bool {
        if self.config_state.config.mode != "manual" {
            return false;
        }
        let Some((_, h)) = crate::view::PRESETS.get(idx) else {
            return false;
        };
        let h = *h;
        let w = crate::view::preset_width(h);
        self.open_dropdown = None;
        self.config_state.config.width = w;
        self.config_state.config.height = h;
        self.on_comic_target_changed();
        true
    }

    /// Rotation switch: `rotate_spread` for comics, `nv_rot_on` for novels
    /// (Studio routes the shared 旋转 card by module).
    pub fn set_rotate_spread(&mut self, on: bool) {
        if self.config_state.config.module == "novel" {
            if self.config_state.config.nv_rot_on == on {
                return;
            }
            self.config_state.config.nv_rot_on = on;
            self.on_novel_target_changed();
            return;
        }
        if self.config_state.config.rotate_spread == on {
            return;
        }
        self.config_state.config.rotate_spread = on;
        self.sync_engine_config();
        self.save_config_quietly();
    }

    /// Rotation direction segment (`1` = clockwise, `2` = counter-clockwise,
    /// comic `rotate_dir` / novel `nv_rot`); ignored while the switch is off.
    pub fn set_rotate_dir(&mut self, dir: i64) {
        let d = if dir == 2 { 2 } else { 1 };
        if self.config_state.config.module == "novel" {
            if !self.config_state.config.nv_rot_on || self.config_state.config.nv_rot == d {
                return;
            }
            self.config_state.config.nv_rot = d;
            self.on_novel_target_changed();
            return;
        }
        if !self.config_state.config.rotate_spread || self.config_state.config.rotate_dir == d {
            return;
        }
        self.config_state.config.rotate_dir = d;
        self.sync_engine_config();
        self.save_config_quietly();
    }

    /// JPEG quality slider (clamped to 1..=8).
    pub fn set_quality(&mut self, quality: i64) {
        let q = quality.clamp(1, 8);
        if self.config_state.config.quality == q {
            return;
        }
        self.config_state.config.quality = q;
        self.sync_engine_config();
        self.save_config_quietly();
    }

    /// Resize filter dropdown (`spline|lanczos|bicubic|bilinear`).
    pub fn set_filter(&mut self, filter: &str) {
        if !crate::view::FILTERS.iter().any(|(k, _)| *k == filter) {
            return;
        }
        self.open_dropdown = None;
        if self.config_state.config.filter == filter {
            return;
        }
        self.config_state.config.filter = filter.to_owned();
        self.sync_engine_config();
        self.save_config_quietly();
    }

    /// Start inline editing of a numeric input (comic manual width/height or
    /// novel screen width/height/column).
    pub fn begin_size_edit(&mut self, field: SizeField) {
        let allowed = match field {
            SizeField::Width | SizeField::Height => self.config_state.config.mode == "manual",
            SizeField::NvWidth | SizeField::NvHeight | SizeField::NvCol => {
                self.config_state.config.module == "novel"
            }
        };
        if !allowed {
            return;
        }
        self.out_edit = None;
        // Start with an empty buffer (old value stays in place until typed).
        self.size_edit = Some((field, String::new()));
    }

    /// Handle keystrokes for the inline width/height editor. Returns true while
    /// an edit is active (global shortcuts are suppressed meanwhile).
    fn handle_size_edit(&mut self, ctx: &egui::Context) -> bool {
        let Some((field, mut buf)) = self.size_edit.clone() else {
            return false;
        };
        let mut commit = false;
        let mut cancel = false;
        let events = ctx.input(|i| i.events.clone());
        for ev in &events {
            match ev {
                egui::Event::Text(t) => {
                    for ch in t.chars() {
                        if ch.is_ascii_digit() && buf.len() < 5 {
                            buf.push(ch);
                        }
                    }
                }
                egui::Event::Key {
                    key: egui::Key::Backspace,
                    pressed: true,
                    ..
                } => {
                    buf.pop();
                }
                egui::Event::Key {
                    key: egui::Key::Enter,
                    pressed: true,
                    ..
                } => commit = true,
                egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    ..
                } => cancel = true,
                _ => {}
            }
        }
        // Pointer press outside the active input acts as blur -> commit/cancel.
        let pressed = ctx.input(|i| i.pointer.any_pressed());
        if pressed && !commit && !cancel {
            let pos = ctx.input(|i| i.pointer.interact_pos());
            let field_id = field.hit_id();
            let inside = pos
                .zip(self.hits.rect(field_id))
                .map(|(p, r)| r.expand(2.0).contains(p))
                .unwrap_or(false);
            if !inside {
                commit = true;
            }
        }
        if cancel {
            self.size_edit = None;
            return true;
        }
        if commit {
            if let Ok(v) = buf.parse::<i64>() {
                match field {
                    SizeField::Width => {
                        self.set_manual_size(Some(v), None);
                    }
                    SizeField::Height => {
                        self.set_manual_size(None, Some(v));
                    }
                    SizeField::NvWidth => {
                        self.set_novel_width(v);
                    }
                    SizeField::NvHeight => {
                        self.set_novel_height(v);
                    }
                    SizeField::NvCol => {
                        self.set_novel_col(v);
                    }
                }
            }
            self.size_edit = None;
            return true;
        }
        self.size_edit = Some((field, buf));
        true
    }

    /// Mirror engine file list/infos (after add/remove/rescan).
    pub fn refresh_from_engine(&mut self) {
        self.files = self.engine.files();
        self.infos = self.engine.infos();
    }

    fn handle_event(&mut self, ev: Event) {
        match ev {
            Event::Log { msg, level } => self.push_log(&level, msg),
            Event::Files { files } => {
                self.files = files;
                let known: BTreeSet<&String> = self.files.iter().collect();
                self.selected.retain(|p| known.contains(p));
                if self.files.is_empty() {
                    self.last_done = None;
                }
            }
            Event::ScanStart { total, .. } => {
                self.scanning = true;
                self.progress = Some((0, total));
                self.sub_progress = None;
                self.last_done = None;
            }
            Event::Scan { path, info } => {
                self.infos.insert(path, info);
            }
            Event::Progress { i, n, label } => {
                self.progress = Some((i, n));
                if !label.is_empty() && label != "正在扫描" {
                    // Studio resets image-level progress when a book starts/finishes.
                    self.sub_progress = None;
                }
            }
            Event::Sub { a, b } => {
                self.sub_progress = Some((a, b));
            }
            Event::ScanDone { .. } => {
                self.scanning = false;
                self.progress = None;
                self.sub_progress = None;
            }
            Event::Done {
                done,
                skipped,
                failed,
                stopped,
                open_dir,
            } => {
                self.last_done = Some(DoneStats {
                    done,
                    skipped,
                    failed,
                    stopped,
                    open_dir,
                });
                self.busy = false;
                self.phase.clear();
                self.stopping = false;
                self.progress = None;
                self.sub_progress = None;
                if stopped {
                    let s = crate::view::DoneSummary {
                        done,
                        skipped,
                        failed,
                        stopped,
                    };
                    let (text, _) = crate::view::done_status_text(&s);
                    self.push_toast("warn", text, 3600);
                } else if failed > 0 {
                    self.push_toast(
                        "warn",
                        format!("处理结束，有 {failed} 个文件失败，详见日志"),
                        4200,
                    );
                } else {
                    self.push_toast(
                        "ok",
                        format!("处理完成：成功 {done} 个，跳过 {skipped} 个"),
                        3200,
                    );
                }
                // Node 35 extra: tray balloon when the window is in the
                // background (foreground already gets the toast above).
                if let Some(hwnd) = self.window_hwnd {
                    let level = if stopped {
                        crate::tray::Level::Warn
                    } else if failed > 0 {
                        crate::tray::Level::Err
                    } else {
                        crate::tray::Level::Ok
                    };
                    let title = if stopped {
                        if self.last_apply {
                            "处理已停止"
                        } else {
                            "预演已停止"
                        }
                    } else if failed > 0 {
                        "处理结束，有文件失败"
                    } else if self.last_apply {
                        "处理完成"
                    } else {
                        "预演完成"
                    };
                    let body = if stopped {
                        format!("成功 {done} · 跳过 {skipped} · 失败 {failed}")
                    } else {
                        format!("成功 {done} 个，跳过 {skipped} 个，失败 {failed} 个")
                    };
                    crate::tray::notify_if_away(hwnd, level, title, &body);
                }
            }
        }
    }

    /// Drain queued engine events into GUI state (call once per frame).
    pub fn pump_events(&mut self) -> usize {
        let poll = self.engine.poll();
        let count = poll.events.len();
        self.busy = poll.busy;
        self.phase = poll.phase.clone();
        let mut ended_run = false;
        for ev in poll.events {
            if matches!(ev, Event::Done { .. }) {
                ended_run = true;
            }
            self.handle_event(ev);
        }
        if ended_run {
            self.busy = false;
            self.phase.clear();
        }
        self.scanning = self.busy && self.phase == "scan";
        if !self.busy {
            self.stopping = false;
            self.sub_progress = None;
            self.progress = None;
        }
        count
    }

    /// Block until the engine worker finishes, pumping events (tests / sync).
    pub fn wait_idle(&mut self) {
        let mut spins = 0usize;
        loop {
            self.pump_events();
            if !self.engine.is_busy() {
                break;
            }
            spins += 1;
            if spins > 6000 {
                // Safety valve for tests: never hang the UI test suite.
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        self.pump_events();
        self.scanning = false;
        self.refresh_from_engine();
    }

    /// Add paths through the engine (collection + async scan); returns the
    /// engine's `AddResult` like Studio `add_paths`. Also updates `last_dir`
    /// and persists the config on success (Studio does `save_cfg(cfg)`).
    pub fn add_paths(&mut self, paths: &[PathBuf]) -> AddResult {
        let res = self.engine.add_paths(paths);
        if res.ok {
            self.files = self.engine.files();
            self.scanning = true;
            self.update_last_dir(paths);
            self.save_config_quietly();
            // Studio `addPaths`: hint / no-new-files / missing-Calibre toasts.
            if let Some(hint) = &res.hint {
                let hint = hint.clone();
                self.push_toast("warn", hint, 4800);
            } else if res.added == 0 {
                self.push_toast("info", "没有新增文件", 2800);
            }
            if res.need_calibre > 0 {
                self.push_toast(
                    "warn",
                    format!(
                        "列表里有 {} 个 MOBI / AZW3，但本机未安装 Calibre",
                        res.need_calibre
                    ),
                    4500,
                );
            }
        } else {
            let msg = res.message.clone().unwrap_or_else(|| "添加失败".to_owned());
            self.push_toast("warn", msg, 3600);
        }
        res
    }

    /// Studio `add_paths`: `last_dir` becomes the last directory or file's
    /// parent directory among the added paths.
    pub fn update_last_dir(&mut self, paths: &[PathBuf]) {
        for p in paths {
            if p.is_dir() {
                self.config_state.config.last_dir = p.to_string_lossy().into_owned();
            } else if p.is_file() {
                if let Some(parent) = p.parent() {
                    self.config_state.config.last_dir = parent.to_string_lossy().into_owned();
                }
            }
        }
    }

    fn busy_run(&self) -> bool {
        self.engine.is_busy() && self.engine.phase() == "run"
    }

    /// 添加文件 button: pick files via the injected dialog provider and add.
    pub fn on_add_files(&mut self) {
        if self.busy_run() {
            self.push_log("warn", "正在处理，等当前任务结束再添加".to_owned());
            return;
        }
        let start = self.config_state.config.last_dir.clone();
        let paths = self.dialogs.pick_files(&start);
        if paths.is_empty() {
            return;
        }
        let res = self.add_paths(&paths);
        if !res.ok {
            let msg = res.message.unwrap_or_else(|| "添加失败".to_owned());
            self.push_log("warn", msg);
        }
    }

    /// 添加文件夹 button: pick a folder via the injected dialog provider.
    pub fn on_add_folder(&mut self) {
        if self.busy_run() {
            self.push_log("warn", "正在处理，等当前任务结束再添加".to_owned());
            return;
        }
        let start = self.config_state.config.last_dir.clone();
        let Some(dir) = self.dialogs.pick_folder(&start) else {
            return;
        };
        let res = self.add_paths(&[dir]);
        if !res.ok {
            let msg = res.message.unwrap_or_else(|| "添加失败".to_owned());
            self.push_log("warn", msg);
        }
    }

    /// Number of currently selected rows.
    pub fn selected_count(&self) -> usize {
        self.selected.len()
    }

    /// Select / toggle / range-select row `idx` (plain click, Ctrl+click,
    /// Shift+click) mirroring common file-list semantics.
    pub fn select_row(&mut self, idx: usize, ctrl: bool, shift: bool) {
        let Some(path) = self.files.get(idx).cloned() else {
            return;
        };
        if shift {
            if let Some(anchor) = self.selection_anchor {
                let (a, b) = if anchor <= idx {
                    (anchor, idx)
                } else {
                    (idx, anchor)
                };
                self.selected = self.files[a..=b].iter().cloned().collect();
                return;
            }
        }
        if ctrl {
            if !self.selected.remove(&path) {
                self.selected.insert(path);
            }
        } else {
            self.selected.clear();
            self.selected.insert(path);
        }
        self.selection_anchor = Some(idx);
    }

    /// Select by path (used by row click handling in `ui.rs`).
    pub fn click_row(&mut self, path: &str, ctrl: bool, shift: bool) {
        if let Some(idx) = self.files.iter().position(|p| p == path) {
            self.select_row(idx, ctrl, shift);
        }
    }

    pub fn select_all(&mut self) {
        self.selected = self.files.iter().cloned().collect();
    }

    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.selection_anchor = None;
    }

    /// Remove the given paths from the list (never touches files on disk).
    /// Returns false when refused (processing run active) or nothing matched.
    pub fn remove_files(&mut self, paths: &[String]) -> bool {
        if paths.is_empty() {
            return false;
        }
        match self.engine.remove_files(paths) {
            Some(files) => {
                let before = self.files.len();
                self.files = files;
                self.infos = self.engine.infos();
                self.last_done = None;
                let set: BTreeSet<&str> = paths.iter().map(String::as_str).collect();
                self.selected.retain(|p| !set.contains(p.as_str()));
                self.selection_anchor = None;
                let actual = before.saturating_sub(self.files.len());
                self.push_log(
                    "muted",
                    format!("已移除 {} 个文件（共 {} 个）", actual, self.files.len()),
                );
                true
            }
            None => {
                self.push_log("warn", "正在处理，暂不能移除".to_owned());
                false
            }
        }
    }

    /// Remove all selected rows.
    pub fn remove_selected(&mut self) -> bool {
        let sel: Vec<String> = self
            .files
            .iter()
            .filter(|p| self.selected.contains(*p))
            .cloned()
            .collect();
        self.remove_files(&sel)
    }

    /// 清空 button: ask for confirmation first (Studio `confirmAction`, node 32).
    /// Returns true when the confirmation modal was opened.
    pub fn clear_all(&mut self) -> bool {
        if self.files.is_empty() {
            return false;
        }
        if self.busy_run() {
            self.push_toast("warn", "正在处理，等当前任务结束再清空", 2800);
            return false;
        }
        let n = self.files.len();
        self.open_modal(Modal {
            title: "清空列表？".to_owned(),
            body: vec![format!(
                "将移除列表里的 {n} 个文件，不会删除磁盘上的任何文件。"
            )],
            actions: vec![
                ModalAction {
                    label: "取消".to_owned(),
                    value: "cancel".to_owned(),
                    kind: ModalButton::Ghost,
                },
                ModalAction {
                    label: "清空".to_owned(),
                    value: "ok".to_owned(),
                    kind: ModalButton::Danger,
                },
            ],
            kind: ModalKind::ConfirmClear,
            env_rows: Vec::new(),
        });
        true
    }

    /// Perform the confirmed clear (keeps files on disk).
    pub fn clear_all_now(&mut self) -> bool {
        if self.files.is_empty() {
            return false;
        }
        let n = self.files.len();
        match self.engine.clear_files() {
            Some(_) => {
                self.files.clear();
                self.infos.clear();
                self.selected.clear();
                self.selection_anchor = None;
                self.last_done = None;
                self.progress = None;
                self.sub_progress = None;
                self.calib_result = None;
                self.push_log(
                    "muted",
                    format!("已清空列表（{n} 个文件，仅清列表，不删除磁盘文件）"),
                );
                self.push_toast("info", "列表已清空", 2800);
                true
            }
            None => {
                self.push_toast("warn", "正在处理，等当前任务结束再清空", 2800);
                false
            }
        }
    }

    /// Process drag&drop + keyboard shortcuts (Ctrl+A / Esc / Delete).
    fn handle_input(&mut self, ctx: &egui::Context) {
        let (dropped, hovering, del, esc, ctrl_a, open_files, open_folder, preview, apply, env) =
            ctx.input(|i| {
                let cmd = i.modifiers.command;
                let shift = i.modifiers.shift;
                (
                    i.raw.dropped_files.clone(),
                    !i.raw.hovered_files.is_empty(),
                    i.key_pressed(egui::Key::Delete),
                    i.key_pressed(egui::Key::Escape),
                    cmd && i.key_pressed(egui::Key::A),
                    cmd && !shift && i.key_pressed(egui::Key::O),
                    cmd && shift && i.key_pressed(egui::Key::O),
                    i.key_pressed(egui::Key::F5),
                    cmd && i.key_pressed(egui::Key::Enter),
                    cmd && i.key_pressed(egui::Key::Comma),
                )
            });
        self.drag_hover = hovering;
        if self.modal.is_some() {
            // Modals swallow list shortcuts and drops; Esc dismisses.
            self.drag_hover = false;
            if esc {
                self.modal_dismiss();
            }
            return;
        }
        if !dropped.is_empty() {
            let paths: Vec<PathBuf> = dropped.iter().map(|f| f.path().to_path_buf()).collect();
            let res = self.add_paths(&paths);
            if !res.ok {
                let msg = res.message.unwrap_or_else(|| "添加失败".to_owned());
                self.push_log("warn", msg);
            }
        }
        if self.handle_size_edit(ctx) {
            return;
        }
        if self.handle_out_edit(ctx) {
            return;
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if ctrl_a {
            self.select_all();
        }
        if esc {
            self.clear_selection();
            self.open_dropdown = None;
        }
        if del && !self.selected.is_empty() {
            self.remove_selected();
        }
        // Node 33 shortcuts (same guards as the buttons; add/preview/apply
        // have their own busy rules inside the handlers).
        if open_files {
            self.on_add_files();
        }
        if open_folder {
            self.on_add_folder();
        }
        if preview {
            self.on_preview();
        }
        if apply {
            self.on_apply();
        }
        if env {
            self.open_env_modal();
        }
    }

    /// Render one frame (handles input/dropped files, timers, queued events).
    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.poll_open_requests(&ctx);
        self.handle_input(&ctx);
        self.tick_timers(Instant::now());
        self.pump_events();
        crate::ui::show(self, ui);
        // Node 35: also keep polling while `self.busy` is true. A frame whose
        // `pump_events` saw `busy == true` may reach this check after the
        // worker already finished; without the extra poll its terminal event
        // (`Done`/`ScanDone`) would wait for the next input event.
        if self.engine.is_busy() || self.busy || self.scanning {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
        if !self.toasts.is_empty() || self.novel_rescan_deadline.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// Run one headless egui pass of the whole UI. Returns the full output
    /// (shapes etc.) for tests / selftest. Texture deltas (font atlas uploads)
    /// are discarded because headless callers have no GPU uploader.
    pub fn run_frame(&mut self, ctx: &egui::Context, input: egui::RawInput) -> egui::FullOutput {
        let mut out = ctx.run_ui(input, |ui| self.show(ui));
        out.textures_delta.clear();
        out
    }
}

// ---------------------------------------------------------------------------
// Nodes 31-32: novel panel, calibration, output options, task control,
// modals, toasts and environment modal
// ---------------------------------------------------------------------------

impl GuiApp {
    /// Rebuild the engine configuration from the persisted config (module,
    /// targets, filter/quality, rotation, output options, scan subdirs).
    pub fn sync_engine_config(&mut self) {
        let cfg = engine_config_from_config(&self.config_state.config, &self.catalog);
        *self.engine.config_mut() = cfg;
    }

    // ---------------- node 31: novel target panel ----------------

    /// Studio `onNovelTargetChanged`: sync engine + save, then debounce a
    /// rescan (650 ms) when a novel list is loaded and `col <= w`.
    fn on_novel_target_changed(&mut self) {
        self.sync_engine_config();
        self.save_config_quietly();
        let cfg = &self.config_state.config;
        if cfg.module == "novel" && !self.files.is_empty() && cfg.nv_col <= cfg.nv_w {
            self.novel_rescan_deadline = Some(Instant::now() + Duration::from_millis(650));
        } else {
            self.novel_rescan_deadline = None;
        }
    }

    /// Novel screen width (`200..=20000`); invalid values are ignored.
    pub fn set_novel_width(&mut self, v: i64) -> bool {
        if !(200..=20000).contains(&v) {
            return false;
        }
        if self.config_state.config.nv_w != v {
            self.config_state.config.nv_w = v;
            self.on_novel_target_changed();
        }
        true
    }

    /// Novel screen height (`200..=20000`); invalid values are ignored.
    pub fn set_novel_height(&mut self, v: i64) -> bool {
        if !(200..=20000).contains(&v) {
            return false;
        }
        if self.config_state.config.nv_h != v {
            self.config_state.config.nv_h = v;
            self.on_novel_target_changed();
        }
        true
    }

    /// Novel column width (`1..=20000`, may exceed the screen width to show
    /// the warning; Studio does not clamp the number input).
    pub fn set_novel_col(&mut self, v: i64) -> bool {
        if !(1..=20000).contains(&v) {
            return false;
        }
        if self.config_state.config.nv_col != v {
            self.config_state.config.nv_col = v;
            self.on_novel_target_changed();
        }
        true
    }

    /// Column slider: clamped to `200..=max(200, nv_w)` like Studio `nvColRange`.
    pub fn set_novel_col_slider(&mut self, v: i64) -> bool {
        let max_col = self.config_state.config.nv_w.max(200);
        let v = v.clamp(200, max_col);
        if self.config_state.config.nv_col != v {
            self.config_state.config.nv_col = v;
            self.on_novel_target_changed();
        }
        true
    }

    /// Timers driven by `show()` (toast expiry + debounced novel rescan);
    /// tests call this with an explicit `now` for deterministic behaviour.
    pub fn tick_timers(&mut self, now: Instant) {
        self.purge_toasts(now);
        if let Some(dl) = self.novel_rescan_deadline {
            if now >= dl {
                self.novel_rescan_deadline = None;
                let cfg = &self.config_state.config;
                if cfg.module == "novel"
                    && !self.files.is_empty()
                    && cfg.nv_col <= cfg.nv_w
                    && !self.engine.is_busy()
                {
                    let _ = self.engine.rescan();
                }
            }
        }
    }

    // ---------------- node 31: calibration ----------------

    /// `生成标定测试页`: save dialog -> `calib_page::build_test_epub` -> modal.
    pub fn on_gen_test_page(&mut self) {
        if self.engine.is_busy() || self.busy {
            self.push_toast("warn", "正在忙，稍后再试", 2800);
            return;
        }
        let start = self.config_state.config.last_dir.clone();
        let Some(mut path) = self.dialogs.save_file(&start, calib_page::TEST_EPUB_NAME) else {
            return;
        };
        if !path.to_string_lossy().to_lowercase().ends_with(".epub") {
            let mut os = path.into_os_string();
            os.push(".epub");
            path = PathBuf::from(os);
        }
        let r = calib_page::build_test_epub(&path);
        if r.ok {
            self.push_log(
                "ok",
                format!("已生成标定测试页：{}（{:.1} KB）", r.path, r.size_kb),
            );
            let mut body = vec!["已保存到：".to_owned(), r.path.clone()];
            body.extend(
                calib_page::guide()
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(str::to_owned),
            );
            self.open_modal(Modal {
                title: format!("标定测试页已生成（{:.1} KB）", r.size_kb),
                body,
                actions: vec![ModalAction {
                    label: "知道了".to_owned(),
                    value: "ok".to_owned(),
                    kind: ModalButton::Primary,
                }],
                kind: ModalKind::Info,
                env_rows: Vec::new(),
            });
        } else {
            let msg = if r.msg.is_empty() {
                "生成失败".to_owned()
            } else {
                r.msg.clone()
            };
            self.push_log("err", msg.clone());
            self.push_toast("err", msg, 4200);
        }
    }

    /// `从截图识别`: image picker -> `calib_shot::analyze_shot` -> fill
    /// `nv_w / nv_h / nv_col`, show the result box + toast, schedule rescan.
    pub fn on_pick_shot(&mut self) {
        if self.engine.is_busy() || self.busy {
            self.push_toast("warn", "正在忙，稍后再试", 2800);
            return;
        }
        let start = self.config_state.config.last_dir.clone();
        let Some(path) = self.dialogs.pick_image(&start) else {
            return;
        };
        let r = calib_shot::analyze_shot(&path);
        if !r.ok {
            let reason = if r.reason.trim().is_empty() {
                "截图里找不到标定色块。".to_owned()
            } else {
                r.reason.clone()
            };
            self.push_log("warn", format!("截图识别失败：{reason}"));
            self.open_modal(Modal {
                title: "没能识别这张截图".to_owned(),
                body: vec![
                    reason,
                    format!(
                        "请确认截的是阅读器里打开「{}」后的整页画面，而不是把色块图当图片打开。",
                        calib_page::TEST_EPUB_NAME
                    ),
                ],
                actions: vec![ModalAction {
                    label: "知道了".to_owned(),
                    value: "ok".to_owned(),
                    kind: ModalButton::Primary,
                }],
                kind: ModalKind::Info,
                env_rows: Vec::new(),
            });
            return;
        }
        let cfg = &self.config_state.config;
        let w = r
            .screen
            .map(|(w, _)| w as i64)
            .filter(|v| *v > 0)
            .unwrap_or(cfg.nv_w);
        let h = r
            .screen
            .map(|(_, h)| h as i64)
            .filter(|v| *v > 0)
            .unwrap_or(cfg.nv_h);
        let col = r
            .column
            .map(i64::from)
            .filter(|v| *v > 0)
            .unwrap_or(cfg.nv_col);
        let ratio = r
            .ratio
            .unwrap_or_else(|| if w > 0 { col as f64 / w as f64 } else { 0.0 });
        let pct = ratio * 100.0;
        self.config_state.config.nv_w = w;
        self.config_state.config.nv_h = h;
        self.config_state.config.nv_col = col;
        let warn = if r.warn.trim().is_empty() {
            None
        } else {
            Some(r.warn.clone())
        };
        let reason = if r.reason.trim().is_empty() {
            None
        } else {
            Some(r.reason.clone())
        };
        self.calib_result = Some(CalibResult {
            head: format!("已识别：屏幕 {w}×{h}，版心 {col} px（占屏宽 {pct:.1}%）"),
            warn: warn.clone(),
            reason,
        });
        self.push_log(
            "ok",
            format!("截图识别：屏幕 {w}×{h}，版心 {col}（{pct:.1}%）"),
        );
        let lvl = if warn.is_some() { "warn" } else { "ok" };
        self.push_toast(lvl, format!("已识别并填入：{w}×{h}，版心 {col}"), 3600);
        self.on_novel_target_changed();
    }

    // ---------------- node 32: output options ----------------

    pub fn set_out_mode(&mut self, mode: &str) {
        let m = match mode {
            "custom" => "custom",
            "inplace" => "inplace",
            _ => "same",
        };
        self.open_dropdown = None;
        if self.config_state.config.out_mode == m {
            return;
        }
        self.config_state.config.out_mode = m.to_owned();
        if m != "custom" {
            self.out_edit = None;
        }
        self.sync_engine_config();
        self.save_config_quietly();
    }

    pub fn set_out_dir(&mut self, dir: &str) {
        if self.config_state.config.out_dir == dir {
            return;
        }
        self.config_state.config.out_dir = dir.to_owned();
        self.sync_engine_config();
        self.save_config_quietly();
    }

    pub fn set_overwrite(&mut self, on: bool) {
        if self.config_state.config.overwrite == on {
            return;
        }
        self.config_state.config.overwrite = on;
        self.sync_engine_config();
        self.save_config_quietly();
    }

    pub fn set_scan_subdirs(&mut self, on: bool) {
        if self.config_state.config.scan_subdirs == on {
            return;
        }
        self.config_state.config.scan_subdirs = on;
        self.sync_engine_config();
        self.save_config_quietly();
    }

    /// Click on the custom output directory input (starts inline text edit).
    pub fn begin_out_dir_edit(&mut self) {
        if self.config_state.config.out_mode != "custom" {
            return;
        }
        self.size_edit = None;
        self.out_edit = Some(String::new());
    }

    fn commit_out_dir_edit(&mut self) {
        let Some(buf) = self.out_edit.take() else {
            return;
        };
        let t = buf.trim();
        if !t.is_empty() {
            self.set_out_dir(t);
        }
    }

    /// Inline editing for the output directory path. Returns true while active.
    fn handle_out_edit(&mut self, ctx: &egui::Context) -> bool {
        let Some(mut buf) = self.out_edit.clone() else {
            return false;
        };
        let mut commit = false;
        let mut cancel = false;
        let events = ctx.input(|i| i.events.clone());
        for ev in &events {
            match ev {
                egui::Event::Text(t) => {
                    for ch in t.chars() {
                        if !ch.is_control() {
                            buf.push(ch);
                        }
                    }
                }
                egui::Event::Key {
                    key: egui::Key::Backspace,
                    pressed: true,
                    ..
                } => {
                    buf.pop();
                }
                egui::Event::Key {
                    key: egui::Key::Enter,
                    pressed: true,
                    ..
                } => commit = true,
                egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    ..
                } => cancel = true,
                _ => {}
            }
        }
        let pressed = ctx.input(|i| i.pointer.any_pressed());
        if pressed && !commit && !cancel {
            let pos = ctx.input(|i| i.pointer.interact_pos());
            let inside = pos
                .zip(self.hits.rect("input.out_dir"))
                .map(|(p, r)| r.expand(2.0).contains(p))
                .unwrap_or(false);
            if !inside {
                commit = true;
            }
        }
        if cancel {
            self.out_edit = None;
            return true;
        }
        if commit {
            self.out_edit = Some(buf);
            self.commit_out_dir_edit();
            return true;
        }
        self.out_edit = Some(buf);
        true
    }

    /// `选择` next to the custom output directory: folder dialog -> `out_dir`.
    pub fn on_pick_out_dir(&mut self) {
        let start = self.config_state.config.last_dir.clone();
        let Some(dir) = self.dialogs.pick_folder(&start) else {
            return;
        };
        let p = dir.to_string_lossy().into_owned();
        self.set_out_dir(&p);
    }

    // ---------------- node 31/32: modals & toasts ----------------

    pub fn push_toast(&mut self, level: &str, msg: impl Into<String>, ttl_ms: u64) {
        let id = self.next_toast_id;
        self.next_toast_id += 1;
        self.toasts.push(Toast {
            id,
            message: msg.into(),
            level: level.to_owned(),
            created: Instant::now(),
            ttl_ms,
        });
        while self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn purge_toasts(&mut self, now: Instant) {
        self.toasts
            .retain(|t| now.saturating_duration_since(t.created).as_millis() < t.ttl_ms as u128);
    }

    pub fn open_modal(&mut self, modal: Modal) {
        self.open_dropdown = None;
        self.size_edit = None;
        self.out_edit = None;
        self.modal = Some(modal);
    }

    /// Backdrop click / Esc: closes the modal treating it as cancel.
    pub fn modal_dismiss(&mut self) {
        self.modal = None;
    }

    /// Execute the clicked modal action (`value` comes from [`ModalAction`]).
    pub fn modal_action(&mut self, value: &str) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        match modal.kind {
            ModalKind::Info => {}
            ModalKind::ConfirmClear => {
                if value == "ok" {
                    self.clear_all_now();
                }
            }
            ModalKind::ConfirmInplace => {
                if value == "ok" {
                    self.launch_engine(true, false);
                }
            }
            ModalKind::Calibre { apply } => match value {
                "download" => self.open_calibre_url(),
                "skip" => self.do_start(apply, true),
                _ => {}
            },
            ModalKind::Env => match value {
                "redetect" => {
                    self.redetect_tools();
                    self.push_toast("info", "已重新检测外部工具", 2800);
                    self.open_env_modal();
                }
                "calibre" => self.open_calibre_url(),
                _ => {}
            },
        }
    }

    /// `外部工具` modal (env pill click): status rows + 重新检测 + Calibre URL.
    pub fn open_env_modal(&mut self) {
        let env = &self.tool_env;
        let rows = vec![
            EnvRow {
                name: "ffmpeg".to_owned(),
                ok: !env.ffmpeg.is_empty(),
                path: if env.ffmpeg.is_empty() {
                    "未找到 · 自动退回 Pillow 缩放".to_owned()
                } else {
                    env.ffmpeg.clone()
                },
            },
            EnvRow {
                name: "Calibre".to_owned(),
                ok: !env.calibre.is_empty(),
                path: if env.calibre.is_empty() {
                    "未找到 · MOBI / AZW3 无法处理".to_owned()
                } else {
                    env.calibre.clone()
                },
            },
            EnvRow {
                name: "PDF 组件".to_owned(),
                ok: env.pdf,
                path: if env.pdf {
                    "PDFium 已就绪".to_owned()
                } else {
                    "未找到 · PDF 无法处理".to_owned()
                },
            },
        ];
        let mut actions = vec![
            ModalAction {
                label: "关闭".to_owned(),
                value: "close".to_owned(),
                kind: ModalButton::Ghost,
            },
            ModalAction {
                label: "重新检测".to_owned(),
                value: "redetect".to_owned(),
                kind: ModalButton::Ghost,
            },
        ];
        if self.tool_env.calibre.is_empty() {
            actions.push(ModalAction {
                label: "打开 Calibre 下载页".to_owned(),
                value: "calibre".to_owned(),
                kind: ModalButton::Primary,
            });
        }
        self.open_modal(Modal {
            title: "外部工具".to_owned(),
            body: vec![
                "ffmpeg 与 Calibre 为可选组件：缺少 ffmpeg 时自动用 Pillow 缩放；缺少 Calibre 时 MOBI / AZW3 会被跳过。安装后点「重新检测」即时生效，不必重启。".to_owned(),
            ],
            actions,
            kind: ModalKind::Env,
            env_rows: rows,
        });
    }

    fn redetect_tools(&mut self) {
        let env = (self.redetect_fn)(&self.config_state.config);
        for l in env.logs() {
            self.push_log(l.level, l.msg);
        }
        self.tool_env = env;
        let ff = if self.tool_env.ffmpeg.is_empty() {
            None
        } else {
            Some(self.tool_env.ffmpeg.clone())
        };
        let cal = if self.tool_env.calibre.is_empty() {
            None
        } else {
            Some(self.tool_env.calibre.clone())
        };
        self.engine.set_resolved_tools(ff, cal);
    }

    // ---------------- node 32: task control ----------------

    /// Footer model built from the current GUI/engine state.
    pub fn footer_model(&self) -> crate::view::FooterModel {
        let module = self.config_state.config.module.as_str();
        let stats = crate::view::compute_stats(
            &self.files,
            &self.infos,
            module,
            self.tool_env.calibre.is_empty(),
        );
        let done = self.last_done.as_ref().map(|d| crate::view::DoneSummary {
            done: d.done,
            skipped: d.skipped,
            failed: d.failed,
            stopped: d.stopped,
        });
        crate::view::footer_model(
            &stats,
            !self.files.is_empty(),
            module,
            self.busy,
            &self.phase,
            self.stopping,
            self.last_apply,
            self.progress,
            self.sub_progress,
            done.as_ref(),
        )
    }

    /// `预演扫描` button.
    pub fn on_preview(&mut self) {
        self.do_start(false, false);
    }

    /// `开始处理` button.
    pub fn on_apply(&mut self) {
        self.do_start(true, false);
    }

    /// Studio `doStart(apply, skipKf8)`: pre-checks + save + inplace confirm +
    /// Calibre gate (`skip_kf8` is used after the user chooses 跳过).
    pub fn do_start(&mut self, apply: bool, skip_kf8: bool) {
        if self.engine.is_busy() || self.busy {
            return;
        }
        if self.files.is_empty() {
            self.push_toast("warn", "先添加要处理的文件", 2800);
            return;
        }
        let (module, mode, nv_col, nv_w, out_mode, out_dir) = {
            let c = &self.config_state.config;
            (
                c.module.clone(),
                c.mode.clone(),
                c.nv_col,
                c.nv_w,
                c.out_mode.clone(),
                c.out_dir.clone(),
            )
        };
        if module == "novel" {
            if nv_col > nv_w {
                self.push_toast("warn", "版心宽不能大于屏幕宽，先调整一下", 2800);
                return;
            }
        } else if mode == "auto" && self.device().is_none() {
            self.push_toast("warn", "请先选择阅读器型号", 2800);
            return;
        }
        if out_mode == "custom" && out_dir.trim().is_empty() {
            self.push_toast("warn", "请选择输出目录", 2800);
            return;
        }
        self.save_config_quietly();
        if apply && out_mode == "inplace" {
            let n = self.files.len();
            self.open_modal(Modal {
                title: "原地覆盖源文件？".to_owned(),
                body: vec![
                    format!("将直接替换列表里的 {n} 个源文件，原始内容不可恢复。"),
                    "已经是目标尺寸的插图会自动跳过，不会被改写。".to_owned(),
                ],
                actions: vec![
                    ModalAction {
                        label: "取消".to_owned(),
                        value: "cancel".to_owned(),
                        kind: ModalButton::Ghost,
                    },
                    ModalAction {
                        label: "确认覆盖".to_owned(),
                        value: "ok".to_owned(),
                        kind: ModalButton::Danger,
                    },
                ],
                kind: ModalKind::ConfirmInplace,
                env_rows: Vec::new(),
            });
            return;
        }
        self.launch_engine(apply, skip_kf8);
    }

    /// Start the engine worker and map its immediate result (Calibre gate →
    /// modal, other errors → toast).
    fn launch_engine(&mut self, apply: bool, skip_kf8: bool) {
        self.last_apply = apply;
        self.last_done = None;
        self.sub_progress = None;
        self.progress = Some((0, self.files.len()));
        self.stopping = false;
        let res = self.engine.start(apply, skip_kf8);
        if !res.ok {
            let err = res.error.clone().unwrap_or_default();
            if err == "calibre" {
                let count = res.count.unwrap_or(0);
                self.open_modal(Modal {
                    title: "处理 MOBI / AZW3 需要 Calibre".to_owned(),
                    body: vec![
                        format!("列表里有 {count} 个 MOBI / AZW3 文件。这两种格式的正文是压缩流，直接改二进制会破坏目录索引，需要 Calibre 的 ebook-convert 做「转 EPUB → 处理 → 转回原格式」的往返。"),
                        "本机暂时没找到 Calibre。它是免费开源软件，装好后会自动识别，不需要额外配置。".to_owned(),
                    ],
                    actions: vec![
                        ModalAction {
                            label: "取消".to_owned(),
                            value: "cancel".to_owned(),
                            kind: ModalButton::Ghost,
                        },
                        ModalAction {
                            label: "打开下载页".to_owned(),
                            value: "download".to_owned(),
                            kind: ModalButton::Ghost,
                        },
                        ModalAction {
                            label: "跳过这些文件，先处理其他".to_owned(),
                            value: "skip".to_owned(),
                            kind: ModalButton::Primary,
                        },
                    ],
                    kind: ModalKind::Calibre { apply },
                    env_rows: Vec::new(),
                });
                return;
            }
            let msg = res.message.unwrap_or_else(|| "无法开始处理".to_owned());
            self.push_toast("warn", msg, 4000);
            self.progress = None;
            return;
        }
        self.busy = true;
        self.phase = "run".to_owned();
    }

    /// `停止` button: request cancellation; the worker stops before the next
    /// file/batch and emits `done { stopped: true }`.
    pub fn on_stop(&mut self) {
        if !(self.busy || self.engine.is_busy()) {
            return;
        }
        self.engine.stop();
        self.stopping = true;
    }

    // ---------------- node 33: system integration ----------------

    /// Push the active theme to the Win10 title bar (no-op until an HWND is
    /// known / on non-Windows). Logs once per theme change if DWM rejects it.
    pub fn sync_window_chrome(&mut self, hwnd: Option<isize>) {
        if let Some(h) = hwnd {
            if self.window_hwnd != Some(h) {
                self.window_hwnd = Some(h);
                self.applied_title_theme = None;
            }
        }
        if let Some(h) = self.window_hwnd {
            if self.applied_title_theme != Some(self.theme) {
                let ok = crate::window_chrome::apply_theme(h, self.theme);
                self.applied_title_theme = Some(self.theme);
                if !ok {
                    self.push_log(
                        "muted",
                        "标题栏深色适配不可用（系统版本不支持或窗口句柄无效）。",
                    );
                }
            }
        }
    }

    /// Node 35 extra: taskbar progress bar + tray icon for the real window.
    /// Runs on the UI thread after each frame; no-op for headless tests and
    /// hidden QA runs (`MRZ_GUI_HIDDEN=1`).
    pub fn sync_shell(&mut self, hwnd: Option<isize>) {
        // Hidden QA runs skip the shell integration (no tray flash / no
        // taskbar button); `MRZ_GUI_TRAY_TEST=1` forces it for a hidden
        // functional check of the tray/COM plumbing.
        let force = std::env::var_os("MRZ_GUI_TRAY_TEST").is_some_and(|v| !v.is_empty());
        if crate::window_chrome::hidden_hook_active() && !force {
            return;
        }
        let Some(hwnd) = hwnd else {
            return;
        };
        if !self.tray_attempted {
            self.tray_attempted = true;
            if crate::tray::install(hwnd) {
                self.push_log("info", "托盘图标已就绪（左键唤出窗口，右键菜单可退出）");
            } else {
                self.push_log("muted", "托盘图标未能添加（资源管理器可能未运行）");
            }
        }
        if !self.taskbar_attempted {
            self.taskbar_attempted = true;
            self.taskbar = crate::taskbar::Taskbar::new();
            if self.taskbar.is_some() {
                self.push_log("info", "任务栏进度已就绪");
            } else {
                self.push_log("muted", "任务栏进度不可用（当前会话不支持 ITaskbarList3）");
            }
        }
        let update = crate::taskbar::plan(
            self.busy,
            &self.phase,
            self.stopping,
            self.progress,
            self.sub_progress,
        );
        if let Some(bar) = self.taskbar.as_mut() {
            bar.apply(hwnd, update);
        }
    }

    /// Drain the second-instance inbox: load any handed-off paths through the
    /// normal add flow and bring the window to the front. Returns true when
    /// at least one request was handled.
    pub fn poll_open_requests(&mut self, ctx: &egui::Context) -> bool {
        let Some(dir) = self.open_inbox.clone() else {
            return false;
        };
        let reqs = crate::instance::take_requests(&dir);
        if reqs.is_empty() {
            return false;
        }
        for paths in &reqs {
            if paths.is_empty() {
                self.push_log("info", "收到另一实例的唤醒请求");
            } else {
                self.push_log(
                    "info",
                    format!("收到另一实例打开请求：{} 个路径", paths.len()),
                );
                self.add_paths(paths);
            }
        }
        // Bring the running window back to the foreground (Studio-like).
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        true
    }

    /// Configured tool override (`cfg.ffmpeg` / `cfg.calibre`), if non-empty.
    pub fn tool_override(&self, kind: ToolKind) -> Option<&str> {
        let raw = match kind {
            ToolKind::Ffmpeg => &self.config_state.config.ffmpeg,
            ToolKind::Calibre => &self.config_state.config.calibre,
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }

    /// Set or clear a tool path override: writes `cfg.ffmpeg` / `cfg.calibre`,
    /// persists the config, re-probes tools (which updates `tool_env` + the
    /// engine) and refreshes the env modal. Empty path = auto-detect.
    /// Returns true when the config value changed.
    pub fn set_tool_override(&mut self, kind: ToolKind, path: Option<&str>) -> bool {
        let val = path.unwrap_or("").trim().to_owned();
        let changed = match kind {
            ToolKind::Ffmpeg => {
                let changed = self.config_state.config.ffmpeg != val;
                self.config_state.config.ffmpeg = val.clone();
                changed
            }
            ToolKind::Calibre => {
                let changed = self.config_state.config.calibre != val;
                self.config_state.config.calibre = val.clone();
                changed
            }
        };
        if !changed {
            return false;
        }
        self.save_config_quietly();
        self.redetect_tools();
        if val.is_empty() {
            let msg = format!("已恢复 {} 自动检测", kind.label());
            self.push_log("info", msg.clone());
            self.push_toast("info", msg, 2800);
        } else {
            let msg = format!("已设置 {} 路径：{val}", kind.label());
            self.push_log("info", msg);
            self.push_toast("info", format!("已更新 {} 路径", kind.label()), 2800);
        }
        // Refresh the env modal when the change came from its own rows.
        if self.modal.as_ref().map(|m| &m.kind) == Some(&ModalKind::Env) {
            self.open_env_modal();
        }
        true
    }

    /// Env modal row `选择…`: pick an executable via the injected dialog
    /// provider and store it as the tool override.
    pub fn pick_tool_path(&mut self, kind: ToolKind) {
        let start = self.config_state.config.last_dir.clone();
        let Some(path) = self.dialogs.pick_executable(&start, kind.pick_title()) else {
            return;
        };
        let value = path.to_string_lossy().into_owned();
        let _ = self.set_tool_override(kind, Some(&value));
    }

    /// Env modal row `自动`: clear the override and re-probe.
    pub fn clear_tool_override(&mut self, kind: ToolKind) {
        if self.tool_override(kind).is_some() {
            let _ = self.set_tool_override(kind, None);
        }
    }

    fn open_calibre_url(&mut self) {
        let opened = (self.url_opener)(CALIBRE_URL);
        self.push_log("info", format!("已打开 Calibre 下载页：{CALIBRE_URL}"));
        if opened {
            self.push_toast("info", "已在浏览器打开 Calibre 下载页", 2800);
        } else {
            self.push_toast(
                "warn",
                format!("无法自动打开浏览器，请手动访问：{CALIBRE_URL}"),
                4200,
            );
        }
    }

    /// Footer `打开输出文件夹` link (shown after a run with `open_dir`).
    pub fn open_output_dir(&mut self) {
        let Some(dir) = self
            .last_done
            .as_ref()
            .map(|d| d.open_dir.clone())
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        if !(self.url_opener)(&dir) {
            self.push_log("err", format!("打开输出文件夹失败：{dir}"));
        }
    }
}

#[cfg(windows)]
fn shell_open(target: &str) -> bool {
    use std::ffi::{c_void, OsStr};
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> *mut c_void;
    }
    let wide = |s: &str| -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    };
    let op = wide("open");
    let file = wide(target);
    // SAFETY: both UTF-16 buffers are NUL-terminated and live across the call.
    let r = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    (r as usize) > 32
}

#[cfg(not(windows))]
fn shell_open(_target: &str) -> bool {
    false
}

impl eframe::App for GuiApp {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        // Node 33: adapt the native Win10 title bar to the active theme.
        let hwnd = crate::window_chrome::window_hwnd(frame);
        self.sync_window_chrome(hwnd);
        // Node 34 QA/measurement hook: keep the window hidden even after
        // eframe's first-frame `set_visible(true)`.
        if crate::window_chrome::hidden_hook_active() {
            match self.window_hwnd {
                Some(h) => {
                    if !crate::window_chrome::hide_window(h) {
                        ui.ctx().request_repaint();
                    }
                }
                None => ui.ctx().request_repaint(),
            }
        }
        self.show(ui);
        self.sync_shell(hwnd);
    }
}

impl Drop for GuiApp {
    fn drop(&mut self) {
        crate::tray::shutdown();
    }
}
