// Release builds are packaged as a windowed application (no console window);
// debug builds keep the console so `cargo run` / tests / diagnostics see
// stdout & stderr directly (node 34).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! `mrz-gui` binary: native window entry + headless `--selftest` (node 27) +
//! system integration (node 33: single instance, path arguments, window icon,
//! dark title bar) + single-file EXE packaging (node 34: windowed subsystem
//! in release, embedded PDFium via the `bundled-pdfium` cargo feature).
//!
//! No window is opened for `--selftest`, `--version` or `--help` (and a
//! second instance launched with paths never opens a window: it hands the
//! paths to the running instance's inbox and exits). Visible-window tests
//! require explicit user confirmation per the project plan §2.2.
//!
//! Measurement hook (not user-facing): `MRZ_GUI_HIDDEN=1` creates the real
//! window without showing it, so cold-start timing can be captured through
//! `MRZ_GUI_HITMAP_DUMP` without putting anything on screen.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use mrz_gui::app::GuiApp;
use mrz_gui::instance::{self, AlreadyRunning, InstanceLock};
use mrz_gui::launch::{parse_args, Launch};

const HELP: &str = "\
墨水屏阅读器点对点适配 · mrz-gui（原生界面）

USAGE:
    mrz-gui [--] [PATH ...]   启动原生窗口并加载文件/文件夹；若已有实例在运行，
                              把路径交给它并退出（单实例）
    mrz-gui --selftest        无窗口自检：字体回退 / 主题 token / 离屏渲染一帧
    mrz-gui --version         打印版本
    mrz-gui -h | --help       打印本帮助

SHORTCUTS (窗口内):
    Ctrl+O            添加文件          Ctrl+Shift+O   添加文件夹
    F5                预演扫描          Ctrl+Enter     开始处理
    Ctrl+,            外部工具          Ctrl+A         全选
    Delete            移除所选          Esc            取消编辑/关闭弹窗/收浮层/清选择

EXIT CODES:
    0  成功（--selftest 全部检查通过；或已把路径交给运行中的实例）
    1  启动失败、自检失败或无法把请求交给运行中的实例
    2  参数错误
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse_args(&args) {
        Launch::Selftest => {
            let outcome = mrz_gui::selftest::run();
            print!("{}", outcome.text);
            if outcome.ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Launch::Version => {
            println!("mrz-gui {}", mrz_core::APP_VERSION);
            ExitCode::SUCCESS
        }
        Launch::Help => {
            print!("{}", HELP);
            ExitCode::SUCCESS
        }
        Launch::Error(msg) => {
            eprintln!("{msg}");
            eprint!("{}", HELP);
            ExitCode::from(2)
        }
        Launch::Window { paths } => run_window(paths),
    }
}

fn run_window(paths: Vec<PathBuf>) -> ExitCode {
    // Single instance (node 33): hold the session mutex for the lifetime of
    // the function. A second launch writes its paths to the inbox and exits.
    let _lock = match InstanceLock::acquire(instance::MUTEX_NAME) {
        Ok(lock) => lock,
        Err(AlreadyRunning) => {
            let inbox = instance::default_inbox_dir();
            return match instance::write_open_request(&inbox, &paths) {
                Ok(_) => ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("已有实例在运行，但无法传递打开请求：{err}");
                    ExitCode::from(1)
                }
            };
        }
    };

    // QA/measurement hook (node 34): same real window + renderer, never shown.
    let hidden = std::env::var_os("MRZ_GUI_HIDDEN").is_some_and(|v| !v.is_empty());
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title(mrz_gui::window_chrome::WINDOW_TITLE)
        .with_icon(Arc::new(mrz_gui::icon::window_icon()))
        .with_inner_size([1284.0, 944.0])
        .with_min_inner_size([1040.0, 700.0])
        .with_app_id("mrz-gui");
    if hidden {
        // Never shown: hidden from creation, parked off-screen, and the
        // per-frame hook in `eframe::App::ui` re-hides it after eframe's
        // first-frame `set_visible(true)`.
        viewport = viewport
            .with_visible(false)
            .with_position([-32000.0, -32000.0]);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let inbox = instance::default_inbox_dir();
    let result = eframe::run_native(
        "mrz-gui",
        options,
        Box::new(move |cc| {
            let mut app =
                GuiApp::new(mrz_core::config_store::config_path()).with_open_inbox(inbox.clone());
            // eframe already installed the OS font provider (system_fonts).
            app.attach(&cc.egui_ctx, false);
            if !paths.is_empty() {
                // Command-line paths (file associations / drag onto exe) go
                // through the normal add flow (scan starts immediately).
                app.add_paths(&paths);
            }
            Ok(Box::new(app))
        }),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("无法启动界面：{err}");
            ExitCode::from(1)
        }
    }
}
