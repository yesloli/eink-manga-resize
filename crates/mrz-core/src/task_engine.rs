//! Headless task engine and event model (node 22).
//!
//! Mirrors the worker side of `MangaResize/studio/backend.py` without any UI:
//! - event queue (`log` / `files` / `scan_start` / `scan` / `progress` /
//!   `scan_done` / `done`) polled by the caller (`poll()`, Studio-style limit
//!   of 500 events per call, plus `drain_events()` for headless drivers/tests);
//! - one background worker thread per active phase; scanning splits files
//!   into batches of at most `workers` (clamped to 2) threads and then emits
//!   `scan`/`progress` events in deterministic file order; processing runs on
//!   the worker thread (like the Python backend) and delegates image work to
//!   the existing 2-thread-clamped processors;
//! - cancellation flag (`stop()`): checked before every file and between scan
//!   batches; a file already being processed finishes normally (same as the
//!   Python UIs), then `done { stopped: true }` is emitted;
//! - error aggregation: `done` carries `done/skipped/failed/stopped/open_dir`
//!   and every failure is also logged at level `err` (`✗ …` / `读取失败…`);
//! - busy/phase validation returns the exact Studio error objects
//!   (`busy` / `empty` / `config` / `calibre` with `count`), including the
//!   KF8/Calibre gate (`Kf8Gate`) and the custom output directory checks;
//! - pending rescan requests are coalesced (`rescan_pending` / `dirty_rescan`)
//!   and executed before the worker goes idle, exactly like Studio's
//!   `_finish_run` -> `rescan()` flow.
//!
//! Not in this node: image-level progress callbacks (`sub` events), GUI
//! dialogs (node 30-32), full CLI subcommands (node 25; the `mrz-cli drive`
//! command is the node-22 headless driver).

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::comic::{Options, Target};
use crate::comic_scan;
use crate::config::Config;
use crate::config_store;
use crate::env_tools;
use crate::epub_process::OutputPlan;
use crate::error::MrzError;
use crate::file_ops::{self, out_name_novel, plan_output, plan_output_novel};
use crate::html_util::basename;
use crate::kf8_process::{is_kf8_path, kf8_gate, Kf8Gate, KF8_EXT};
use crate::novel::NovelTarget;
use crate::novel_process;
use crate::novel_scan;
use crate::pipeline;

/// Event types emitted by the engine. JSON shape matches Studio's events
/// (`{"type": "log", "msg": "...", "level": "info"}` etc.).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Log {
        msg: String,
        level: String,
    },
    Files {
        files: Vec<String>,
    },
    ScanStart {
        module: String,
        total: usize,
    },
    Scan {
        path: String,
        info: Value,
    },
    Progress {
        i: usize,
        n: usize,
        label: String,
    },
    /// Image-level progress inside the current file (node 32; Studio `sub`).
    Sub {
        a: usize,
        b: usize,
    },
    ScanDone {
        module: String,
    },
    Done {
        done: usize,
        skipped: usize,
        failed: usize,
        stopped: bool,
        open_dir: String,
    },
}

/// Engine configuration (targets and processing/output options).
#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub module: String,
    pub comic_target: Target,
    pub novel_target: NovelTarget,
    /// True when the raw config had `nv_col > nv_w` before clamping (Studio
    /// `start` rejects that with `版心宽不能大于屏幕宽。`).
    pub novel_column_too_wide: bool,
    pub filter: String,
    pub quality: i64,
    pub overwrite: bool,
    pub rotate_spread: bool,
    pub rotate_dir: i64,
    pub scan_subdirs: bool,
    pub out_mode: String,
    pub out_dir: String,
    /// Configured tool paths (empty = auto-detect, like `cfg.ffmpeg`).
    pub ffmpeg: Option<String>,
    pub calibre: Option<String>,
    /// Worker thread budget; clamped to 1..=2 everywhere.
    pub workers: usize,
}

impl EngineConfig {
    /// Comic defaults (Studio `DEFAULT_CFG` + comic target).
    pub fn comic(target: Target) -> Self {
        Self {
            module: "comic".to_owned(),
            comic_target: target,
            novel_target: NovelTarget::new(1440, 1920, 1300, true, 2),
            novel_column_too_wide: false,
            filter: "spline".to_owned(),
            quality: 2,
            overwrite: false,
            rotate_spread: false,
            rotate_dir: 1,
            scan_subdirs: true,
            out_mode: "same".to_owned(),
            out_dir: String::new(),
            ffmpeg: None,
            calibre: None,
            workers: 2,
        }
    }

    /// Novel defaults (Studio `DEFAULT_CFG` + novel target).
    pub fn novel(target: NovelTarget) -> Self {
        Self {
            module: "novel".to_owned(),
            comic_target: Target::new(1440, 1920),
            novel_target: target,
            novel_column_too_wide: false,
            filter: "spline".to_owned(),
            quality: 2,
            overwrite: false,
            rotate_spread: false,
            rotate_dir: 1,
            scan_subdirs: true,
            out_mode: "same".to_owned(),
            out_dir: String::new(),
            ffmpeg: None,
            calibre: None,
            workers: 2,
        }
    }

    /// Build from the persisted config (node 23) with caller-resolved targets.
    pub fn from_config(cfg: &Config, comic_target: Target, novel_target: NovelTarget) -> Self {
        Self {
            module: if cfg.module == "novel" {
                "novel".to_owned()
            } else {
                "comic".to_owned()
            },
            comic_target,
            novel_target,
            novel_column_too_wide: cfg.nv_col > cfg.nv_w,
            filter: cfg.filter.clone(),
            quality: cfg.quality,
            overwrite: cfg.overwrite,
            rotate_spread: cfg.rotate_spread,
            rotate_dir: cfg.rotate_dir,
            scan_subdirs: cfg.scan_subdirs,
            out_mode: cfg.out_mode.clone(),
            out_dir: cfg.out_dir.clone(),
            ffmpeg: Some(cfg.ffmpeg.clone()),
            calibre: Some(cfg.calibre.clone()),
            workers: 2,
        }
    }

    fn worker_threads(&self) -> usize {
        self.workers.clamp(1, 2)
    }
}

/// Result of `poll()` (drains at most 500 events, Studio behaviour).
#[derive(Debug, Clone, PartialEq)]
pub struct PollResult {
    pub events: Vec<Event>,
    pub busy: bool,
    pub phase: String,
}

/// Result of `add_paths()` (Studio API shape).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AddResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub added: usize,
    pub files: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    pub need_calibre: usize,
    /// Non-fatal collection diagnostics (missing paths / unreadable
    /// directories). Empty for normal runs and omitted from Studio-shaped
    /// serialization; CLI `scan` exposes it as `warnings`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Result of `rescan()`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RescanResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queued: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub empty: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Result of `start()`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StartResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
}

impl StartResult {
    fn ok() -> Self {
        Self {
            ok: true,
            error: None,
            message: None,
            count: None,
        }
    }
    fn err(error: &str, message: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(error.to_owned()),
            message: Some(message.into()),
            count: None,
        }
    }
}

struct Shared {
    files: Vec<String>,
    infos: HashMap<String, Value>,
    busy: bool,
    phase: &'static str,
    rescan_pending: bool,
    dirty_rescan: HashSet<String>,
    calibre_warned: bool,
}

/// Headless engine; all state transitions are synchronous API calls and the
/// actual work happens on one background worker thread.
pub struct TaskEngine {
    cfg: EngineConfig,
    ffmpeg: Option<String>,
    calibre: Option<String>,
    shared: Arc<Mutex<Shared>>,
    events: Arc<Mutex<VecDeque<Event>>>,
    cancel: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl TaskEngine {
    /// Create an engine; tool paths from `cfg.ffmpeg` / `cfg.calibre` are
    /// resolved now exactly like Studio `StudioApi.__init__`
    /// (`core.find_ffmpeg(cfg.ffmpeg or None)` / `core.find_calibre(...)`).
    pub fn new(cfg: EngineConfig) -> Self {
        let explicit_ff = cfg.ffmpeg.as_deref().filter(|s| !s.is_empty());
        let explicit_cal = cfg.calibre.as_deref().filter(|s| !s.is_empty());
        let ffmpeg = env_tools::find_ffmpeg(explicit_ff);
        let calibre = env_tools::find_calibre(explicit_cal);
        Self::with_resolved(cfg, ffmpeg, calibre)
    }

    /// Override the resolved tool paths (tests simulate a machine without
    /// ffmpeg/Calibre with `(None, None)`).
    pub fn with_tools(mut self, ffmpeg: Option<String>, calibre: Option<String>) -> Self {
        self.set_resolved_tools(ffmpeg, calibre);
        self
    }

    /// Replace the resolved tool paths in place (GUI "重新检测", node 32).
    pub fn set_resolved_tools(&mut self, ffmpeg: Option<String>, calibre: Option<String>) {
        self.ffmpeg = ffmpeg.filter(|s| !s.is_empty());
        self.calibre = calibre.filter(|s| !s.is_empty());
        if self.calibre.is_none() {
            // A new tool state gets a fresh "Calibre missing" warning.
            if let Ok(mut sh) = self.shared.lock() {
                sh.calibre_warned = false;
            }
        }
    }

    fn with_resolved(cfg: EngineConfig, ffmpeg: Option<String>, calibre: Option<String>) -> Self {
        Self {
            cfg,
            ffmpeg: ffmpeg.filter(|s| !s.is_empty()),
            calibre: calibre.filter(|s| !s.is_empty()),
            shared: Arc::new(Mutex::new(Shared {
                files: Vec::new(),
                infos: HashMap::new(),
                busy: false,
                phase: "",
                rescan_pending: false,
                dirty_rescan: HashSet::new(),
                calibre_warned: false,
            })),
            events: Arc::new(Mutex::new(VecDeque::new())),
            cancel: Arc::new(AtomicBool::new(false)),
            worker: None,
        }
    }

    pub fn config(&self) -> &EngineConfig {
        &self.cfg
    }

    pub fn config_mut(&mut self) -> &mut EngineConfig {
        &mut self.cfg
    }

    pub fn resolved_ffmpeg(&self) -> Option<&str> {
        self.ffmpeg.as_deref()
    }

    pub fn resolved_calibre(&self) -> Option<&str> {
        self.calibre.as_deref()
    }

    fn emit(&self, ev: Event) {
        if let Ok(mut q) = self.events.lock() {
            q.push_back(ev);
        }
    }

    fn log(&self, msg: &str, level: &str) {
        self.emit(Event::Log {
            msg: msg.to_owned(),
            level: level.to_owned(),
        });
    }

    /// Studio `poll()`: drain up to 500 queued events plus busy/phase flags.
    pub fn poll(&mut self) -> PollResult {
        // Node 35: read `busy` BEFORE draining events. Workers queue their
        // terminal event (`Done` / `ScanDone`) before clearing `busy`, so a
        // poll that observes `busy == false` is guaranteed to see that event
        // in the same batch. The old order (events first) could miss both
        // when the worker finished in between, leaving the GUI stuck on
        // "正在处理…" until the next input event woke a frame.
        let (busy, phase) = match self.shared.lock() {
            Ok(sh) => (sh.busy, sh.phase.to_owned()),
            Err(_) => (false, String::new()),
        };
        let events = self.take_events(500);
        PollResult {
            events,
            busy,
            phase,
        }
    }

    fn take_events(&self, limit: usize) -> Vec<Event> {
        let mut out = Vec::new();
        if let Ok(mut q) = self.events.lock() {
            while out.len() < limit {
                match q.pop_front() {
                    Some(ev) => out.push(ev),
                    None => break,
                }
            }
        }
        out
    }

    /// Drain every queued event (headless drivers/tests; `poll` keeps the
    /// Studio 500-event cap).
    pub fn drain_events(&self) -> Vec<Event> {
        let mut out = Vec::new();
        if let Ok(mut q) = self.events.lock() {
            while let Some(ev) = q.pop_front() {
                out.push(ev);
            }
        }
        out
    }

    pub fn is_busy(&self) -> bool {
        self.shared.lock().map(|s| s.busy).unwrap_or(false)
    }

    pub fn phase(&self) -> String {
        self.shared
            .lock()
            .map(|s| s.phase.to_owned())
            .unwrap_or_default()
    }

    pub fn files(&self) -> Vec<String> {
        self.shared
            .lock()
            .map(|s| s.files.clone())
            .unwrap_or_default()
    }

    pub fn infos(&self) -> HashMap<String, Value> {
        self.shared
            .lock()
            .map(|s| s.infos.clone())
            .unwrap_or_default()
    }

    /// Block until the current worker (including any pending rescan it runs)
    /// has finished.
    pub fn wait_until_idle(&mut self) {
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        // The worker always clears `busy` before its thread exits; keep a
        // defensive reset so a panicking worker cannot leave the engine stuck.
        if let Ok(mut sh) = self.shared.lock() {
            if sh.busy {
                sh.busy = false;
                sh.phase = "";
            }
        }
    }

    fn spawn_worker<F>(&mut self, f: F)
    where
        F: FnOnce() + Send + 'static,
    {
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        let shared = Arc::clone(&self.shared);
        let events = Arc::clone(&self.events);
        let module = self.cfg.module.clone();
        self.worker = Some(thread::spawn(move || {
            // Node 26: a panicking worker must never leave the engine busy or
            // end the run silently. Emit a readable `err` log plus the
            // terminal event (`ScanDone` for scan phase, `Done{failed:1}` for
            // a run) before the thread exits so CLI/GUI report failure.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
            if let Err(payload) = result {
                let err = MrzError::from_panic(payload.as_ref());
                let phase = match shared.lock() {
                    Ok(sh) => sh.phase,
                    Err(_) => "run",
                };
                // Queue the terminal event BEFORE clearing `busy` (node 35,
                // see `poll()`): an observer of `busy == false` must be able
                // to see the end of this session.
                if let Ok(mut q) = events.lock() {
                    q.push_back(Event::Log {
                        msg: err.to_string(),
                        level: "err".to_owned(),
                    });
                    if phase == "scan" {
                        q.push_back(Event::ScanDone { module });
                    } else {
                        q.push_back(Event::Done {
                            done: 0,
                            skipped: 0,
                            failed: 1,
                            stopped: false,
                            open_dir: String::new(),
                        });
                    }
                }
                if let Ok(mut sh) = shared.lock() {
                    sh.busy = false;
                    sh.phase = "";
                }
            }
        }));
    }

    fn parts(&self) -> WorkerParts {
        WorkerParts {
            cfg: self.cfg.clone(),
            shared: Arc::clone(&self.shared),
            events: Arc::clone(&self.events),
            cancel: Arc::clone(&self.cancel),
        }
    }

    /// Python `StudioApi.add_paths`: collect supported files (recursive per
    /// `scan_subdirs`), append new ones, emit `files`, warn about KF8 without
    /// Calibre, and start a rescan when something was added.
    pub fn add_paths(&mut self, paths: &[PathBuf]) -> AddResult {
        {
            let sh = match self.shared.lock() {
                Ok(sh) => sh,
                Err(_) => return busy_add_result(),
            };
            if sh.busy && sh.phase == "run" {
                return AddResult {
                    ok: false,
                    error: Some("busy".to_owned()),
                    message: Some("正在处理，等当前任务结束再添加".to_owned()),
                    added: 0,
                    files: sh.files.clone(),
                    hint: None,
                    need_calibre: 0,
                    warnings: Vec::new(),
                };
            }
        }
        let recursive = self.cfg.scan_subdirs;
        let (found, mut warnings) = file_ops::collect_with_warnings(paths, recursive);
        for w in &warnings {
            self.log(w, "warn");
        }
        if found.is_empty() {
            let msg = format!(
                "没有找到支持的文件（{}）",
                file_ops::SUPPORTED_EXT.join("、")
            );
            self.log(&msg, "warn");
            let mut hint: Option<String> = None;
            if !recursive && paths.iter().any(|p| file_ops::dir_has_subdir(p)) {
                let text =
                    "这些目录下面还有子目录——打开「添加文件夹包含子目录」后再加一次。".to_owned();
                self.log(&text, "warn");
                warnings.push(text.clone());
                hint = Some(text);
            }
            let files = self.files();
            return AddResult {
                ok: true,
                error: None,
                message: None,
                added: 0,
                files,
                hint,
                need_calibre: 0,
                warnings,
            };
        }

        let (added, total, changed, need_kf8, warn_calibre, files) = {
            let mut sh = self.shared.lock().expect("engine lock");
            let mut added = 0usize;
            for f in &found {
                let s = f.to_string_lossy().into_owned();
                if !sh.files.iter().any(|x| x == &s) {
                    sh.files.push(s);
                    added += 1;
                }
            }
            let changed = added > 0;
            let total = sh.files.len();
            if changed && sh.phase == "scan" {
                sh.rescan_pending = true;
            }
            let need_kf8 = if self.calibre.is_none() {
                sh.files
                    .iter()
                    .filter(|f| is_kf8_path(Path::new(f.as_str())))
                    .count()
            } else {
                0
            };
            let warn_calibre = need_kf8 > 0 && !sh.calibre_warned;
            if warn_calibre {
                sh.calibre_warned = true;
            }
            (
                added,
                total,
                changed,
                need_kf8,
                warn_calibre,
                sh.files.clone(),
            )
        };

        let mut hint: Option<String> = None;
        if changed {
            if recursive {
                self.log(
                    &format!("加入 {} 个文件（共 {} 个），已含全部子目录", added, total),
                    "info",
                );
            } else {
                self.log(&format!("加入 {} 个文件（共 {} 个）", added, total), "info");
                if paths.iter().any(|p| file_ops::dir_has_subdir(p)) {
                    let text = "只扫了当前这一层，子目录里的文件没加进来。打开「添加文件夹包含子目录」可全部加入。".to_owned();
                    self.log(&text, "warn");
                    hint = Some(text);
                }
            }
        } else {
            self.log(&format!("没有新增文件（共 {} 个）", total), "muted");
        }
        if warn_calibre {
            self.log(
                &format!("检测到 {} 个 MOBI / AZW3，但本机没找到 Calibre。", need_kf8),
                "warn",
            );
        }
        self.emit(Event::Files {
            files: files.clone(),
        });
        if changed {
            let _ = self.rescan();
        }
        AddResult {
            ok: true,
            error: None,
            message: None,
            added,
            files,
            hint,
            need_calibre: if warn_calibre { need_kf8 } else { 0 },
            warnings,
        }
    }

    /// Python `StudioApi.update_comic_verdicts` (node 30): when only the
    /// comic target changed, recompute every cached comic verdict in place
    /// from the scanned medians instead of re-reading the archives.
    /// Returns the number of infos whose verdict was recomputed.
    pub fn update_comic_verdicts(&mut self, target: &Target) -> usize {
        use crate::comic::{verdict_of, VerdictInfo};
        let Ok(mut sh) = self.shared.lock() else {
            return 0;
        };
        let mut updated = 0usize;
        for info in sh.infos.values_mut() {
            let Some(obj) = info.as_object_mut() else {
                continue;
            };
            let err = obj.get("err").and_then(Value::as_str).unwrap_or("");
            let new_verdict: Option<String> = if !err.is_empty() {
                Some("读取失败".to_owned())
            } else if obj.get("kind").and_then(Value::as_str) == Some("text") {
                Some("文字版".to_owned())
            } else {
                let n_img = obj.get("n_img").and_then(Value::as_u64).unwrap_or(0);
                let h_med = obj.get("h_med").and_then(Value::as_i64);
                match (n_img > 0, h_med) {
                    (true, Some(h)) => {
                        let w = obj.get("w_med").and_then(Value::as_i64).unwrap_or(0);
                        let kind = obj.get("kind").and_then(Value::as_str).unwrap_or("");
                        let vi = VerdictInfo::new(kind, n_img as u32, w, h);
                        Some(verdict_of(&vi, target).to_owned())
                    }
                    // Studio: `v = info.get("verdict", "")` (unchanged).
                    _ => None,
                }
            };
            if let Some(v) = new_verdict {
                obj.insert("verdict".to_owned(), Value::String(v));
                updated += 1;
            }
        }
        updated
    }

    /// Remove files from the list (Studio `StudioApi.remove_file`; the GUI
    /// passes all selected paths). Returns the remaining file list, or `None`
    /// when a processing run is active (Studio refuses removal while busy).
    pub fn remove_files(&mut self, paths: &[String]) -> Option<Vec<String>> {
        let mut sh = self.shared.lock().ok()?;
        if sh.busy && sh.phase == "run" {
            return None;
        }
        let remove: HashSet<&str> = paths.iter().map(String::as_str).collect();
        if remove.is_empty() {
            return Some(sh.files.clone());
        }
        sh.files.retain(|f| !remove.contains(f.as_str()));
        for p in &remove {
            sh.infos.remove(*p);
            sh.dirty_rescan.remove(*p);
        }
        Some(sh.files.clone())
    }

    /// Clear the whole file list (Studio `StudioApi.clear_files`). Returns the
    /// (empty) list, or `None` while a processing run is active.
    pub fn clear_files(&mut self) -> Option<Vec<String>> {
        let mut sh = self.shared.lock().ok()?;
        if sh.busy && sh.phase == "run" {
            return None;
        }
        sh.files.clear();
        sh.infos.clear();
        sh.dirty_rescan.clear();
        sh.rescan_pending = false;
        Some(sh.files.clone())
    }

    /// Python `StudioApi.rescan`.
    pub fn rescan(&mut self) -> RescanResult {
        {
            let mut sh = match self.shared.lock() {
                Ok(sh) => sh,
                Err(_) => {
                    return RescanResult {
                        ok: false,
                        started: None,
                        queued: None,
                        empty: None,
                        error: Some("lock".to_owned()),
                        message: None,
                    }
                }
            };
            if sh.files.is_empty() {
                return RescanResult {
                    ok: true,
                    started: None,
                    queued: None,
                    empty: Some(true),
                    error: None,
                    message: None,
                };
            }
            if sh.busy {
                if sh.phase == "scan" {
                    sh.rescan_pending = true;
                    return RescanResult {
                        ok: true,
                        started: None,
                        queued: Some(true),
                        empty: None,
                        error: None,
                        message: None,
                    };
                }
                return RescanResult {
                    ok: false,
                    started: None,
                    queued: None,
                    empty: None,
                    error: Some("busy".to_owned()),
                    message: Some("正在处理，任务结束后会自动重新扫描".to_owned()),
                };
            }
            sh.busy = true;
            sh.phase = "scan";
            sh.rescan_pending = false;
        }
        self.cancel.store(false, Ordering::SeqCst);
        let parts = self.parts();
        self.spawn_worker(move || scan_session(&parts));
        RescanResult {
            ok: true,
            started: Some(true),
            queued: None,
            empty: None,
            error: None,
            message: None,
        }
    }

    /// Python `StudioApi.start`: validate busy/empty/config/Calibre gate and
    /// start either a preflight (`apply = false`, no files written) or a real
    /// processing run (`apply = true`).
    pub fn start(&mut self, apply: bool, skip_kf8: bool) -> StartResult {
        let (module, files) = {
            let sh = match self.shared.lock() {
                Ok(sh) => sh,
                Err(_) => return StartResult::err("lock", "引擎状态不可用"),
            };
            if sh.busy {
                return StartResult::err("busy", "正在忙，等当前任务结束再试");
            }
            if sh.files.is_empty() {
                return StartResult::err("empty", "先添加文件。");
            }
            (self.cfg.module.clone(), sh.files.clone())
        };

        if module == "novel" && self.cfg.novel_column_too_wide {
            return StartResult::err("config", "版心宽不能大于屏幕宽。");
        }

        let paths: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
        let gate = kf8_gate(&paths, self.calibre.is_some(), skip_kf8);
        let skip_set: HashSet<String> = match gate {
            Kf8Gate::NeedsCalibre { count } => {
                return StartResult {
                    ok: false,
                    error: Some("calibre".to_owned()),
                    message: None,
                    count: Some(count),
                };
            }
            Kf8Gate::SkipKf8 { files } => files
                .into_iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
            Kf8Gate::Proceed => HashSet::new(),
        };

        let out_mode = self.cfg.out_mode.clone();
        let out_dir: Option<String> = if out_mode == "custom" {
            let d = self.cfg.out_dir.trim().to_owned();
            if d.is_empty() {
                return StartResult::err("config", "请选择输出目录。");
            }
            if let Err(e) = fs::create_dir_all(&d) {
                return StartResult::err("config", format!("输出目录不可用：{e}"));
            }
            Some(d)
        } else {
            None
        };

        let opts = if module == "novel" {
            let mut o = Options::new("spline", 2);
            o.overwrite = self.cfg.overwrite;
            o.ffmpeg = self.ffmpeg.clone();
            o.calibre = self.calibre.clone();
            o.workers = self.cfg.worker_threads();
            o
        } else {
            let mut o = Options::new(&self.cfg.filter, self.cfg.quality)
                .with_rotate(self.cfg.rotate_spread, self.cfg.rotate_dir);
            o.overwrite = self.cfg.overwrite;
            o.ffmpeg = self.ffmpeg.clone();
            o.calibre = self.calibre.clone();
            o.workers = self.cfg.worker_threads();
            o
        };

        {
            let mut sh = match self.shared.lock() {
                Ok(sh) => sh,
                Err(_) => return StartResult::err("lock", "引擎状态不可用"),
            };
            sh.busy = true;
            sh.phase = "run";
            sh.dirty_rescan.clear();
        }
        self.cancel.store(false, Ordering::SeqCst);
        let parts = self.parts();
        let args = RunArgs {
            module,
            apply,
            out_dir,
            skip_set,
            opts,
        };
        self.spawn_worker(move || run_session(&parts, args));
        StartResult::ok()
    }

    /// Request cancellation; the worker checks before the next file/batch.
    pub fn stop(&mut self) -> bool {
        self.cancel.store(true, Ordering::SeqCst);
        true
    }
}

impl Drop for TaskEngine {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn busy_add_result() -> AddResult {
    AddResult {
        ok: false,
        error: Some("busy".to_owned()),
        message: Some("正在处理，等当前任务结束再添加".to_owned()),
        added: 0,
        files: Vec::new(),
        hint: None,
        need_calibre: 0,
        warnings: Vec::new(),
    }
}

struct WorkerParts {
    cfg: EngineConfig,
    shared: Arc<Mutex<Shared>>,
    events: Arc<Mutex<VecDeque<Event>>>,
    cancel: Arc<AtomicBool>,
}

impl WorkerParts {
    fn emit(&self, ev: Event) {
        if let Ok(mut q) = self.events.lock() {
            q.push_back(ev);
        }
    }

    fn log(&self, msg: &str, level: &str) {
        self.emit(Event::Log {
            msg: msg.to_owned(),
            level: level.to_owned(),
        });
    }

    fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    fn scan_one(&self, path: &str) -> Value {
        scan_one(&self.cfg, path)
    }
}

fn scan_one(cfg: &EngineConfig, path: &str) -> Value {
    if cfg.module != "novel" {
        let info = comic_scan::scan(Path::new(path), Some(&cfg.comic_target));
        return serde_json::to_value(info)
            .unwrap_or_else(|_| json!({"file": path, "err": "读取失败"}));
    }
    let p = Path::new(path);
    let ext = pipeline::file_ext_lower(p);
    let size_mb = fs::metadata(p)
        .map(|m| m.len() as f64 / 1_048_576.0)
        .unwrap_or(0.0);
    let name = basename(path).to_owned();
    let mut base = json!({
        "path": path,
        "name": name,
        "ext": ext.clone(),
        "size_mb": size_mb,
        "page": 0,
        "mixed": 0,
        "need": 0,
        "unrecognized": 0,
        "err": ""
    });
    if KF8_EXT.contains(&ext.as_str()) {
        base["need"] = Value::Null;
        base["kind"] = json!("novel_kf8");
        return base;
    }
    if ext != ".epub" {
        base["need"] = Value::Null;
        base["err"] = json!("轻小说模式只处理 EPUB / MOBI / AZW3");
        return base;
    }
    let info = novel_scan::scan_novel(p, &cfg.novel_target);
    json!({
        "path": path,
        "name": info.name,
        "ext": info.ext,
        "size_mb": info.size_mb,
        "page": info.page,
        "mixed": info.mixed,
        "text": info.text,
        "need": info.need,
        "unrecognized": info.unrecognized,
        "err": info.err,
    })
}

/// One scan pass (mirrors `StudioApi._scan_worker` up to `scan_done`): files
/// are scanned in deterministic chunks of `workers` (<= 2) helper threads and
/// emitted in file order.
fn scan_loop(parts: &WorkerParts) {
    let module = parts.cfg.module.clone();
    let files: Vec<String> = match parts.shared.lock() {
        Ok(sh) => sh.files.clone(),
        Err(_) => return,
    };
    let n = files.len();
    parts.emit(Event::ScanStart {
        module: module.clone(),
        total: n,
    });
    let batch = parts.cfg.worker_threads();
    let mut idx = 0usize;
    while idx < n {
        if parts.is_cancelled() {
            break;
        }
        let end = (idx + batch).min(n);
        let active: Vec<(usize, String)> = (idx..end)
            .filter_map(|k| {
                let f = files[k].clone();
                let alive = parts
                    .shared
                    .lock()
                    .map(|sh| sh.files.iter().any(|x| x == &f))
                    .unwrap_or(false);
                alive.then_some((k, f))
            })
            .collect();
        let results: Vec<(usize, String, Value)> = if active.len() <= 1 {
            active
                .into_iter()
                .map(|(k, f)| {
                    let info = parts.scan_one(&f);
                    (k, f, info)
                })
                .collect()
        } else {
            thread::scope(|scope| {
                let handles: Vec<_> = active
                    .iter()
                    .map(|(k, f)| {
                        let k = *k;
                        let f = f.clone();
                        scope.spawn(move || {
                            let info = parts.scan_one(&f);
                            (k, f, info)
                        })
                    })
                    .collect();
                handles.into_iter().filter_map(|h| h.join().ok()).collect()
            })
        };
        for (k, f, info) in results {
            let alive = {
                match parts.shared.lock() {
                    Ok(mut sh) => {
                        if sh.files.iter().any(|x| x == &f) {
                            sh.infos.insert(f.clone(), info.clone());
                            true
                        } else {
                            false
                        }
                    }
                    Err(_) => false,
                }
            };
            if !alive {
                continue;
            }
            parts.emit(Event::Scan {
                path: f.clone(),
                info,
            });
            parts.emit(Event::Progress {
                i: k + 1,
                n,
                label: "正在扫描".to_owned(),
            });
        }
        idx = end;
    }
    parts.emit(Event::ScanDone { module });
}

/// Scan session: one or more scan passes when a rescan was requested while
/// scanning; marks the engine idle at the end.
fn scan_session(parts: &WorkerParts) {
    loop {
        scan_loop(parts);
        let (again, stop) = {
            let mut sh = match parts.shared.lock() {
                Ok(sh) => sh,
                Err(_) => return,
            };
            let stop = parts.is_cancelled();
            let again = sh.rescan_pending && !stop;
            sh.rescan_pending = false;
            if !again {
                sh.busy = false;
                sh.phase = "";
            }
            (again, stop)
        };
        let _ = stop;
        if !again {
            return;
        }
    }
}

struct RunArgs {
    module: String,
    apply: bool,
    out_dir: Option<String>,
    skip_set: HashSet<String>,
    opts: Options,
}

fn run_session(parts: &WorkerParts, args: RunArgs) {
    // Node 32: forward image-level ticks from processors as `sub` events.
    let events = parts.events.clone();
    let (done, skipped, failed, open_dir) = crate::progress::with_sink(
        move |a, b| {
            if let Ok(mut q) = events.lock() {
                q.push_back(Event::Sub { a, b });
            }
        },
        || {
            if args.module == "novel" {
                run_novel(parts, &args)
            } else {
                run_comic(parts, &args)
            }
        },
    );
    let stopped = parts.is_cancelled();
    // Node 35: keep `busy` true while deciding/emitting, and clear it only
    // AFTER `Done` is queued (see `poll()`). A pending rescan keeps it true
    // and continues in this same worker thread.
    let pending = match parts.shared.lock() {
        Ok(mut sh) => {
            let pending = (sh.rescan_pending || !sh.dirty_rescan.is_empty()) && !stopped;
            sh.rescan_pending = false;
            sh.dirty_rescan.clear();
            if pending {
                sh.busy = true;
                sh.phase = "scan";
            }
            pending
        }
        Err(_) => false,
    };
    // Studio emits `done` inside `_finish_run` before any pending rescan.
    parts.emit(Event::Done {
        done,
        skipped,
        failed,
        stopped,
        open_dir,
    });
    if pending {
        // Equivalent to Studio's `_finish_run` -> `rescan()` (ScanStart follows
        // Done); run the scan in this same worker thread.
        loop {
            scan_loop(parts);
            let again = match parts.shared.lock() {
                Ok(mut sh) => {
                    let again = sh.rescan_pending && !parts.is_cancelled();
                    sh.rescan_pending = false;
                    if !again {
                        sh.busy = false;
                        sh.phase = "";
                    }
                    again
                }
                Err(_) => false,
            };
            if !again {
                break;
            }
        }
    } else if let Ok(mut sh) = parts.shared.lock() {
        sh.busy = false;
        sh.phase = "";
    }
}

fn parent_dir_string(path: &str) -> String {
    Path::new(path)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn old_size_text(path: &Path) -> String {
    match fs::metadata(path) {
        Ok(meta) => {
            let sz = meta.len();
            if sz >= 1_048_576 {
                format!("{:.1} MB", sz as f64 / 1_048_576.0)
            } else {
                format!("{} KB", (sz / 1024).max(1))
            }
        }
        Err(_) => "大小未知".to_owned(),
    }
}

fn progress_event(i: usize, n: usize, label: &str) -> Event {
    Event::Progress {
        i,
        n,
        label: label.to_owned(),
    }
}

fn info_str<'a>(info: &'a Value, key: &str) -> &'a str {
    info.get(key).and_then(Value::as_str).unwrap_or("")
}

fn info_u64(info: &Value, key: &str) -> u64 {
    info.get(key).and_then(Value::as_u64).unwrap_or(0)
}

#[allow(clippy::too_many_arguments)]
fn run_comic(parts: &WorkerParts, args: &RunArgs) -> (usize, usize, usize, String) {
    let mut done = 0usize;
    let mut skipped = 0usize;
    let mut failed = 0usize;
    let cfg = &parts.cfg;
    let files: Vec<String> = parts
        .shared
        .lock()
        .map(|sh| sh.files.clone())
        .unwrap_or_default();
    let total = files.len();
    let inplace = cfg.out_mode == "inplace";
    let open_dir = if inplace {
        String::new()
    } else {
        args.out_dir.clone().unwrap_or_else(|| {
            files
                .first()
                .map(|f| parent_dir_string(f))
                .unwrap_or_default()
        })
    };

    parts.log("", "info");
    parts.log(
        &format!(
            "── {} ──  目标：{}{}",
            if args.apply {
                "开始处理"
            } else {
                "预演扫描"
            },
            cfg.comic_target.label(),
            if args.apply {
                ""
            } else {
                "（不改动任何文件）"
            }
        ),
        "info",
    );

    for (idx, src) in files.iter().enumerate() {
        let i = idx + 1;
        if parts.is_cancelled() {
            parts.log("已停止。", "warn");
            break;
        }
        let name = basename(src).to_owned();
        if args.skip_set.contains(src) {
            parts.log(
                &format!("  [{i}/{total}] {name}  →  需要 Calibre，已跳过"),
                "warn",
            );
            skipped += 1;
            parts.emit(progress_event(i, total, &name));
            continue;
        }
        let info = {
            let cached = parts
                .shared
                .lock()
                .ok()
                .and_then(|sh| sh.infos.get(src).cloned());
            cached.unwrap_or_else(|| parts.scan_one(src))
        };
        let err = info_str(&info, "err");
        if !err.is_empty() {
            parts.log(&format!("  [{i}/{total}] {name}  →  {err}"), "err");
            failed += 1;
            parts.emit(progress_event(i, total, &name));
            continue;
        }
        let verdict = info_str(&info, "verdict");
        if verdict == "文字版" {
            parts.log(&format!("  [{i}/{total}] {name}  →  文字版，跳过"), "muted");
            skipped += 1;
            parts.emit(progress_event(i, total, &name));
            continue;
        }
        if verdict == "点对点" {
            parts.log(
                &format!("  [{i}/{total}] {name}  →  已点对点，跳过"),
                "muted",
            );
            skipped += 1;
            parts.emit(progress_event(i, total, &name));
            continue;
        }
        if !args.apply {
            parts.log(
                &format!(
                    "  [{i}/{total}] {name}  →  需处理（{} 张，中位高 {}）",
                    info_u64(&info, "n_img"),
                    info_u64(&info, "h_med")
                ),
                "ok",
            );
            done += 1;
            parts.emit(progress_event(i, total, &name));
            continue;
        }

        let plan = plan_output(
            Path::new(src),
            &cfg.comic_target,
            &cfg.out_mode,
            args.out_dir.as_deref().unwrap_or(""),
            cfg.overwrite,
        );
        let (dst, overwriting) = match plan {
            Err(msg) => {
                parts.log(&format!("  [{i}/{total}] {name}  →  {msg}"), "err");
                failed += 1;
                parts.emit(progress_event(i, total, &name));
                continue;
            }
            Ok(OutputPlan::SkipExists { .. }) => {
                parts.log(
                    &format!("  [{i}/{total}] {name}  →  输出已存在，跳过（未勾选覆盖）"),
                    "warn",
                );
                skipped += 1;
                parts.emit(progress_event(i, total, &name));
                continue;
            }
            Ok(OutputPlan::Occupied { message, .. }) => {
                parts.log(&format!("  [{i}/{total}] {name}  →  {message}"), "err");
                failed += 1;
                parts.emit(progress_event(i, total, &name));
                continue;
            }
            Ok(OutputPlan::Write { dst, overwriting }) => (dst, overwriting),
        };
        let overwritten_output = !inplace && overwriting;
        if inplace {
            parts.log(
                &format!("  [{i}/{total}] {name}  →  原地覆盖源文件"),
                "warn",
            );
        } else if overwritten_output {
            parts.log(
                &format!(
                    "  [{i}/{total}] {name}  →  覆盖已有输出（原 {}）",
                    old_size_text(&dst)
                ),
                "warn",
            );
        }
        parts.log(&format!("  [{i}/{total}] {name}"), "info");
        let res = {
            let mut log_cb = |m: &str| {
                let msg = if m.starts_with("  ") {
                    m.to_owned()
                } else {
                    format!("  {m}")
                };
                parts.log(&msg, "info");
            };
            pipeline::process_file(
                Path::new(src),
                &dst,
                &cfg.comic_target,
                &args.opts,
                &mut log_cb,
            )
        };
        if res.ok {
            parts.log(
                &format!(
                    "      ✓ {}  {}  {:.1} MB{}",
                    basename(&dst.to_string_lossy()),
                    res.msg,
                    res.size_mb,
                    if overwritten_output {
                        "（已覆盖）"
                    } else {
                        ""
                    }
                ),
                "ok",
            );
            done += 1;
            if inplace {
                if let Ok(mut sh) = parts.shared.lock() {
                    sh.dirty_rescan.insert(src.clone());
                }
            }
        } else {
            parts.log(&format!("      ✗ {}", res.msg), "err");
            failed += 1;
        }
        parts.emit(progress_event(i, total, &name));
    }
    (done, skipped, failed, open_dir)
}

fn run_novel(parts: &WorkerParts, args: &RunArgs) -> (usize, usize, usize, String) {
    let mut done = 0usize;
    let mut skipped = 0usize;
    let mut failed = 0usize;
    let cfg = &parts.cfg;
    let files: Vec<String> = parts
        .shared
        .lock()
        .map(|sh| sh.files.clone())
        .unwrap_or_default();
    let total = files.len();
    let inplace = cfg.out_mode == "inplace";
    let open_dir = if inplace {
        String::new()
    } else {
        args.out_dir.clone().unwrap_or_else(|| {
            files
                .first()
                .map(|f| parent_dir_string(f))
                .unwrap_or_default()
        })
    };

    parts.log("", "info");
    parts.log(
        &format!(
            "── {} ──  轻小说：{}{}",
            if args.apply {
                "开始处理"
            } else {
                "预演扫描"
            },
            cfg.novel_target.label(),
            if args.apply {
                ""
            } else {
                "（不改动任何文件）"
            }
        ),
        "info",
    );

    for (idx, src) in files.iter().enumerate() {
        let i = idx + 1;
        if parts.is_cancelled() {
            parts.log("已停止。", "warn");
            break;
        }
        let name = basename(src).to_owned();
        let info = parts
            .shared
            .lock()
            .ok()
            .and_then(|sh| sh.infos.get(src).cloned())
            .unwrap_or(Value::Null);
        let need_val = info.get("need");
        let need_zero = need_val.and_then(Value::as_i64) == Some(0);
        let need_none = need_val.is_none() || need_val.map(Value::is_null).unwrap_or(true);
        let err = info_str(&info, "err");

        // Node 26: a corrupted / unreadable book keeps `need == 0` from the
        // scan defaults, so the scan error must be checked before the
        // "already adapted" skip (Python Studio skips corrupt books as
        // `已适配，跳过`; Rust reports them as failed with the readable error).
        if args.apply && need_zero && err.is_empty() {
            parts.log(&format!("  [{i}/{total}] {name}  →  已适配，跳过"), "muted");
            skipped += 1;
            parts.emit(progress_event(i, total, &name));
            continue;
        }
        if args.skip_set.contains(src) {
            parts.log(
                &format!("  [{i}/{total}] {name}  →  需要 Calibre，已跳过"),
                "warn",
            );
            skipped += 1;
            parts.emit(progress_event(i, total, &name));
            continue;
        }
        if !err.is_empty() {
            parts.log(&format!("  [{i}/{total}] {name}  →  {err}"), "err");
            failed += 1;
            parts.emit(progress_event(i, total, &name));
            continue;
        }
        if !args.apply {
            if need_none {
                parts.log(
                    &format!("  [{i}/{total}] {name}  →  需 Calibre 转换后处理"),
                    "warn",
                );
            } else {
                parts.log(
                    &format!(
                        "  [{i}/{total}] {name}  →  需处理 {} 张（插图页 {} / 混排 {}）",
                        info_u64(&info, "need"),
                        info_u64(&info, "page"),
                        info_u64(&info, "mixed")
                    ),
                    "ok",
                );
            }
            done += 1;
            parts.emit(progress_event(i, total, &name));
            continue;
        }

        let plan = plan_output_novel(
            Path::new(src),
            &cfg.novel_target,
            &cfg.out_mode,
            args.out_dir.as_deref().unwrap_or(""),
            cfg.overwrite,
        );
        let (dst, overwriting) = match plan {
            Err(msg) => {
                parts.log(&format!("  [{i}/{total}] {name}  →  {msg}"), "err");
                failed += 1;
                parts.emit(progress_event(i, total, &name));
                continue;
            }
            Ok(OutputPlan::SkipExists { .. }) => {
                parts.log(
                    &format!("  [{i}/{total}] {name}  →  输出已存在，跳过（未勾选覆盖）"),
                    "warn",
                );
                skipped += 1;
                parts.emit(progress_event(i, total, &name));
                continue;
            }
            Ok(OutputPlan::Occupied { message, .. }) => {
                parts.log(&format!("  [{i}/{total}] {name}  →  {message}"), "err");
                failed += 1;
                parts.emit(progress_event(i, total, &name));
                continue;
            }
            Ok(OutputPlan::Write { dst, overwriting }) => (dst, overwriting),
        };
        let overwritten_output = !inplace && overwriting;
        if inplace {
            parts.log(
                &format!("  [{i}/{total}] {name}  →  原地覆盖源文件"),
                "warn",
            );
        } else if overwritten_output {
            parts.log(
                &format!(
                    "  [{i}/{total}] {name}  →  覆盖已有输出（原 {}）",
                    old_size_text(&dst)
                ),
                "warn",
            );
        }
        parts.log(&format!("  [{i}/{total}] {name}"), "info");
        let res = {
            let mut log_cb = |m: &str| {
                let msg = if m.starts_with("  ") {
                    m.to_owned()
                } else {
                    format!("  {m}")
                };
                parts.log(&msg, "info");
            };
            novel_process::process_novel(
                Path::new(src),
                &dst,
                &cfg.novel_target,
                &args.opts,
                &mut log_cb,
            )
        };
        if res.ok {
            parts.log(
                &format!(
                    "      ✓ {}  {}  {:.1} MB{}",
                    basename(&dst.to_string_lossy()),
                    res.msg,
                    res.size_mb,
                    if overwritten_output {
                        "（已覆盖）"
                    } else {
                        ""
                    }
                ),
                "ok",
            );
            done += 1;
            if inplace {
                if let Ok(mut sh) = parts.shared.lock() {
                    sh.dirty_rescan.insert(src.clone());
                }
            }
        } else {
            parts.log(&format!("      ✗ {}", res.msg), "err");
            failed += 1;
        }
        parts.emit(progress_event(i, total, &name));
    }
    (done, skipped, failed, open_dir)
}

/// Helper used by tests/UI: the comic basename of an out path (`out_name` wrapper).
pub fn preview_out_name(src: &Path, target: &Target) -> String {
    crate::file_ops::out_name(src, target)
}

/// Helper: novel output basename preview.
pub fn preview_out_name_novel(src: &Path, target: &NovelTarget) -> String {
    out_name_novel(src, target)
}

/// Re-exported so callers building an engine from persisted config don't need
/// to import `config_store` separately.
pub fn sanitize_settings(raw: &Value, base: &Config) -> Config {
    config_store::sanitize_cfg(raw, base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_json_shapes_match_studio() {
        let log = serde_json::to_value(Event::Log {
            msg: "x".to_owned(),
            level: "info".to_owned(),
        })
        .unwrap();
        assert_eq!(log, json!({"type": "log", "msg": "x", "level": "info"}));
        let done = serde_json::to_value(Event::Done {
            done: 1,
            skipped: 2,
            failed: 3,
            stopped: false,
            open_dir: "D:/x".to_owned(),
        })
        .unwrap();
        assert_eq!(
            done,
            json!({
                "type": "done", "done": 1, "skipped": 2, "failed": 3,
                "stopped": false, "open_dir": "D:/x"
            })
        );
    }

    #[test]
    fn worker_panic_is_reported_as_readable_error_and_never_sticks_busy() {
        let cfg = EngineConfig::comic(Target::new(1440, 1920));
        let mut engine = TaskEngine::new(cfg);
        engine.spawn_worker(|| panic!("模拟处理线程崩溃"));
        engine.wait_until_idle();
        let events = engine.drain_events();
        assert_eq!(events.len(), 2, "events={events:?}");
        match &events[0] {
            Event::Log { msg, level } => {
                assert_eq!(level, "err");
                assert!(msg.starts_with("内部错误："), "{msg}");
                assert!(msg.contains("模拟处理线程崩溃"), "{msg}");
            }
            other => panic!("expected err log first, got {other:?}"),
        }
        match &events[1] {
            Event::Done {
                done,
                skipped,
                failed,
                stopped,
                ..
            } => assert_eq!((*done, *skipped, *failed, *stopped), (0, 0, 1, false)),
            other => panic!("expected done second, got {other:?}"),
        }
        assert!(
            !engine.poll().busy,
            "engine must be idle after a worker panic"
        );
        assert!(engine.poll().events.is_empty());
    }

    #[test]
    fn list_removal_and_clear_follow_studio_busy_rules() {
        let cfg = EngineConfig::comic(Target::new(1440, 1920));
        let mut engine = TaskEngine::new(cfg);
        // Seed the list directly (no worker needed for list bookkeeping).
        {
            let mut sh = engine.shared.lock().unwrap();
            sh.files = vec![
                "D:/a.epub".to_owned(),
                "D:/b.epub".to_owned(),
                "D:/c.epub".to_owned(),
            ];
            sh.infos.insert(
                "D:/b.epub".to_owned(),
                json!({"file": "D:/b.epub", "verdict": "需放大"}),
            );
            sh.dirty_rescan.insert("D:/b.epub".to_owned());
        }
        // Busy in a processing run -> refused (None).
        {
            let mut sh = engine.shared.lock().unwrap();
            sh.busy = true;
            sh.phase = "run";
        }
        assert!(engine.remove_files(&["D:/b.epub".to_owned()]).is_none());
        assert!(engine.clear_files().is_none());
        assert_eq!(engine.files().len(), 3);
        // Busy scanning -> removal allowed (Studio only blocks the run phase).
        {
            let mut sh = engine.shared.lock().unwrap();
            sh.phase = "scan";
        }
        let left = engine.remove_files(&["D:/b.epub".to_owned()]).unwrap();
        assert_eq!(left, vec!["D:/a.epub".to_owned(), "D:/c.epub".to_owned()]);
        assert!(!engine.infos().contains_key("D:/b.epub"));
        // Unknown paths are ignored; empty request is a no-op returning the list.
        assert_eq!(
            engine.remove_files(&["D:/nope.epub".to_owned()]),
            Some(left.clone())
        );
        assert_eq!(engine.remove_files(&[]), Some(left));
        {
            let mut sh = engine.shared.lock().unwrap();
            sh.busy = false;
            sh.phase = "";
        }
        assert_eq!(engine.clear_files(), Some(Vec::<String>::new()));
        assert!(engine.files().is_empty());
        assert!(engine.infos().is_empty());
    }

    #[test]
    fn update_comic_verdicts_recomputes_from_cached_medians_without_rescan() {
        let mut engine = TaskEngine::new(EngineConfig::comic(Target::new(1440, 1920)));
        {
            let mut sh = engine.shared.lock().unwrap();
            sh.files = vec![
                "D:/book.epub".to_owned(),
                "D:/text.epub".to_owned(),
                "D:/bad.epub".to_owned(),
            ];
            sh.infos.insert(
                "D:/book.epub".to_owned(),
                json!({"file": "D:/book.epub", "n_img": 4, "w_med": 1440, "h_med": 1920, "kind": "comic", "verdict": "需放大", "err": ""}),
            );
            sh.infos.insert(
                "D:/text.epub".to_owned(),
                json!({"file": "D:/text.epub", "n_img": 0, "w_med": 0, "h_med": 0, "kind": "text", "verdict": "需放大", "err": ""}),
            );
            sh.infos.insert(
                "D:/bad.epub".to_owned(),
                json!({"file": "D:/bad.epub", "n_img": 0, "w_med": 0, "h_med": 0, "kind": "", "verdict": "点对点", "err": "File is not a zip file"}),
            );
        }
        // Target 1440x1920: medians already 1440x1920 -> 点对点.
        assert_eq!(engine.update_comic_verdicts(&Target::new(1440, 1920)), 3);
        let infos = engine.infos();
        assert_eq!(infos["D:/book.epub"]["verdict"], "点对点");
        assert_eq!(infos["D:/text.epub"]["verdict"], "文字版");
        assert_eq!(infos["D:/bad.epub"]["verdict"], "读取失败");
        // Smaller target -> the same medians need shrinking.
        assert_eq!(engine.update_comic_verdicts(&Target::new(1000, 1400)), 3);
        let infos = engine.infos();
        assert_eq!(infos["D:/book.epub"]["verdict"], "需缩小");
        // Larger target -> needs upscaling.
        assert_eq!(engine.update_comic_verdicts(&Target::new(2880, 3840)), 3);
        assert_eq!(engine.infos()["D:/book.epub"]["verdict"], "需放大");
    }
}
