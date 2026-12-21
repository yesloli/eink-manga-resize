//! `mrz-cli` — command-line front end.
//!
//! - Node 1: `--help` / `--version` / `--selftest [REPORT]`.
//! - Node 22: `drive` headless engine driver (`--apply` processes; otherwise
//!   preflight only), events as text or one JSON object per line.
//! - Node 25: the user-facing loop `scan` (JSON on stdout, no writes),
//!   `preview` (preflight, no output files) and `apply` (processes and writes
//!   outputs), all backed by `TaskEngine`. Exit codes: 0 success, 1 runtime or
//!   partial failure, 2 invalid arguments / missing `--yes` confirmation.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use mrz_core::comic::Target;
use mrz_core::file_ops;
use mrz_core::novel::NovelTarget;
use mrz_core::selftest;
use mrz_core::task_engine::{EngineConfig, Event, TaskEngine};
use serde_json::{json, Value};

const USAGE: &str = "\
墨水屏阅读器点对点适配 · mrz-cli

USAGE:
    mrz-cli scan [OPTIONS] <FILE_OR_DIR>...
    mrz-cli preview [OPTIONS] <FILE_OR_DIR>...
    mrz-cli apply [OPTIONS] <FILE_OR_DIR>...
    mrz-cli drive [OPTIONS] <FILE_OR_DIR>...
    mrz-cli --selftest [REPORT_FILE]
    mrz-cli --version
    mrz-cli --help

SUBCOMMANDS:
    scan     扫描文件并在 stdout 输出一个 JSON 文档（不写任何文件）
    preview  预演：扫描并汇总「需处理 / 跳过 / 失败」（不写输出文件）
    apply    处理并写出输出文件（--out-mode 决定位置；原地覆盖须 --yes）
    drive    无头引擎驱动；默认预演，加 --apply 才写文件（节点 22 保底接口）

OPTIONS (all subcommands):
    --module comic|novel        Mode (default comic)
    --screen WxH                Screen size (default 1440x1920)
    --column N                  Novel column width (default 1300)
    --no-rotate                 Novel: disable spread rotation
    --rotate-dir 1|2            Spread direction: 1=clockwise, 2=counter-clockwise
                                (novel default 2; comic default 1)
    --rotate-spread             Comic: rotate wide spreads
    --no-subdirs                Do not scan directories recursively
    --json                      preview/apply/drive: one JSON event per line
                                (scan always prints JSON)
    --ffmpeg PATH               Explicit ffmpeg path (default auto-detect)
    --calibre PATH              Explicit Calibre ebook-convert path
    --no-ffmpeg                 Force ffmpeg missing (tests)
    --no-calibre                Force Calibre missing (tests)

OPTIONS (preview / apply / drive):
    --out-mode same|custom|inplace  Output destination mode (default same)
    --out-dir DIR               Output directory for --out-mode custom
    --overwrite                 Overwrite existing outputs
    --filter NAME               Comic filter spline|lanczos|bicubic|bilinear
    --quality N                 Comic JPEG quality 1..8 (default 2)
    --skip-kf8                  Skip MOBI/AZW3 when Calibre is missing

OPTIONS (drive only):
    --apply                     Process and write outputs (default: preflight)

OPTIONS (apply only):
    --yes                       Confirm --out-mode inplace (rewrites sources)

SCAN JSON:
    {\"schema\":1,\"module\":\"comic\",\"target\":\"...\",\"count\":2,\"failed\":0,
     \"ok\":true,\"error\":\"\",\"message\":\"\",\"warnings\":[],
     \"files\":[{\"path\":\"...\",\"info\":{...}}]}
    `info` is the engine scan result (same fields as `drive --json`); fields
    follow the Python scan dicts (comic: n_img/h_med/h_min/h_max/w_med/chars/
    kind/verdict/err; novel: page/mixed/text/need/unrecognized/err; KF8 has
    need=null and kind=\"novel_kf8\").
    `warnings` lists collection diagnostics (missing path, unreadable
    directory); it is empty for normal runs.

EXIT CODES:
    0  success
       scan: at least one supported file found, every scan info has err == \"\"
       preview/apply/drive: run completed with failed == 0 and not stopped
       --selftest: every check passed and the report was written
    1  runtime or partial failure
       scan: no supported files found (error=\"empty\") or some scan err non-empty
       preview/apply/drive: add/start validation error, failed > 0, or stopped
       --selftest: a check failed or the report could not be written
    2  invalid arguments (unknown option, bad value, missing paths, or
       apply --out-mode inplace without --yes)
";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Command {
    Scan,
    Preview,
    Apply,
    Drive,
}

impl Command {
    fn name(self) -> &'static str {
        match self {
            Command::Scan => "scan",
            Command::Preview => "preview",
            Command::Apply => "apply",
            Command::Drive => "drive",
        }
    }
}

struct Parsed {
    module: String,
    out_mode: String,
    out_dir: String,
    overwrite: bool,
    filter: String,
    quality: i64,
    screen_w: i64,
    screen_h: i64,
    column: i64,
    column_set: bool,
    novel_rot_on: bool,
    novel_rot_dir: i64,
    comic_rotate_spread: bool,
    comic_rotate_dir: i64,
    scan_subdirs: bool,
    skip_kf8: bool,
    json: bool,
    apply_flag: bool,
    yes: bool,
    ffmpeg: Option<String>,
    calibre: Option<String>,
    no_ffmpeg: bool,
    no_calibre: bool,
    paths: Vec<PathBuf>,
}

impl Parsed {
    fn new() -> Self {
        Self {
            module: "comic".to_owned(),
            out_mode: "same".to_owned(),
            out_dir: String::new(),
            overwrite: false,
            filter: "spline".to_owned(),
            quality: 2,
            screen_w: 1440,
            screen_h: 1920,
            column: 1300,
            column_set: false,
            novel_rot_on: true,
            novel_rot_dir: 2,
            comic_rotate_spread: false,
            comic_rotate_dir: 1,
            scan_subdirs: true,
            skip_kf8: false,
            json: false,
            apply_flag: false,
            yes: false,
            ffmpeg: None,
            calibre: None,
            no_ffmpeg: false,
            no_calibre: false,
            paths: Vec::new(),
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let Some(first) = args.first() else {
        eprint!("{}", USAGE);
        return ExitCode::from(2);
    };

    match first.as_str() {
        "--selftest" => cmd_selftest(&args[1..]),
        "scan" => cmd_scan(&args[1..]),
        "preview" => cmd_run(Command::Preview, &args[1..]),
        "apply" => cmd_run(Command::Apply, &args[1..]),
        "drive" => cmd_run(Command::Drive, &args[1..]),
        "--version" => {
            println!("mrz-cli {}", mrz_core::APP_VERSION);
            ExitCode::SUCCESS
        }
        "--help" | "-h" => {
            print!("{}", USAGE);
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("unknown argument: {}", other);
            eprint!("{}", USAGE);
            ExitCode::from(2)
        }
    }
}

fn cmd_selftest(rest: &[String]) -> ExitCode {
    if rest.len() > 1 {
        eprintln!("--selftest accepts at most one REPORT_FILE argument");
        return ExitCode::from(2);
    }

    let report = selftest::run();
    let text = report.render_text();

    if let Some(path) = rest.first() {
        let path = Path::new(path);
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(err) = std::fs::create_dir_all(parent) {
                    eprintln!(
                        "failed to create report directory {}: {}",
                        parent.display(),
                        err
                    );
                    return ExitCode::from(1);
                }
            }
        }
        if let Err(err) = std::fs::write(path, text.as_bytes()) {
            eprintln!("failed to write report {}: {}", path.display(), err);
            return ExitCode::from(1);
        }
        println!("selftest report written to {}", path.display());
        println!(
            "result: {} passed, {} failed",
            report.passed(),
            report.failed()
        );
    } else {
        print!("{}", text);
    }

    if report.ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn parse_screen(s: &str) -> Result<(i64, i64), String> {
    let low = s.to_lowercase();
    let (a, b) = low
        .split_once('x')
        .or_else(|| low.split_once('*'))
        .ok_or_else(|| format!("invalid screen size (want WxH): {s}"))?;
    let w: i64 = a
        .parse()
        .map_err(|_| format!("invalid screen width: {s}"))?;
    let h: i64 = b
        .parse()
        .map_err(|_| format!("invalid screen height: {s}"))?;
    if w <= 0 || h <= 0 {
        return Err(format!("screen size must be positive: {s}"));
    }
    Ok((w, h))
}

fn parse_opts(cmd: Command, rest: &[String]) -> Result<Parsed, String> {
    let mut p = Parsed::new();
    let processing = cmd != Command::Scan;
    let mut i = 0usize;
    while i < rest.len() {
        let arg = rest[i].as_str();
        let need_val = |i: &mut usize, name: &str| -> Result<String, String> {
            *i += 1;
            rest.get(*i)
                .cloned()
                .ok_or_else(|| format!("{name} requires a value"))
        };
        let parse_res: Result<(), String> = (|| {
            match arg {
                "--module" => p.module = need_val(&mut i, "--module")?,
                "--apply" => {
                    if cmd != Command::Drive {
                        return Err(
                            "--apply is only valid with drive (use the apply subcommand)"
                                .to_owned(),
                        );
                    }
                    p.apply_flag = true;
                }
                "--yes" => {
                    if cmd != Command::Apply {
                        return Err("--yes is only valid with apply".to_owned());
                    }
                    p.yes = true;
                }
                "--out-mode" => {
                    if !processing {
                        return Err(format!("{arg} is not valid with scan"));
                    }
                    p.out_mode = need_val(&mut i, "--out-mode")?;
                }
                "--out-dir" => {
                    if !processing {
                        return Err(format!("{arg} is not valid with scan"));
                    }
                    p.out_dir = need_val(&mut i, "--out-dir")?;
                }
                "--overwrite" => {
                    if !processing {
                        return Err(format!("{arg} is not valid with scan"));
                    }
                    p.overwrite = true;
                }
                "--filter" => {
                    if !processing {
                        return Err(format!("{arg} is not valid with scan"));
                    }
                    p.filter = need_val(&mut i, "--filter")?;
                }
                "--quality" => {
                    if !processing {
                        return Err(format!("{arg} is not valid with scan"));
                    }
                    let v = need_val(&mut i, "--quality")?;
                    p.quality = v.parse().map_err(|_| format!("invalid --quality: {v}"))?;
                }
                "--skip-kf8" => {
                    if !processing {
                        return Err(format!("{arg} is not valid with scan"));
                    }
                    p.skip_kf8 = true;
                }
                "--json" => p.json = true,
                "--screen" => {
                    let v = need_val(&mut i, "--screen")?;
                    let (w, h) = parse_screen(&v)?;
                    p.screen_w = w;
                    p.screen_h = h;
                }
                "--column" => {
                    let v = need_val(&mut i, "--column")?;
                    p.column = v.parse().map_err(|_| format!("invalid --column: {v}"))?;
                    p.column_set = true;
                }
                "--no-rotate" => p.novel_rot_on = false,
                "--rotate-dir" => {
                    let v = need_val(&mut i, "--rotate-dir")?;
                    let n: i64 = v
                        .parse()
                        .map_err(|_| format!("invalid --rotate-dir: {v}"))?;
                    p.novel_rot_dir = n;
                    p.comic_rotate_dir = n;
                }
                "--rotate-spread" => p.comic_rotate_spread = true,
                "--no-subdirs" => p.scan_subdirs = false,
                "--ffmpeg" => p.ffmpeg = Some(need_val(&mut i, "--ffmpeg")?),
                "--calibre" => p.calibre = Some(need_val(&mut i, "--calibre")?),
                "--no-ffmpeg" => p.no_ffmpeg = true,
                "--no-calibre" => p.no_calibre = true,
                "--help" | "-h" => {
                    print!("{}", USAGE);
                    std::process::exit(0);
                }
                other if other.starts_with("--") => {
                    return Err(format!("unknown option: {other}"));
                }
                other => p.paths.push(PathBuf::from(other)),
            }
            Ok(())
        })();
        parse_res?;
        i += 1;
    }
    Ok(p)
}

fn usage_error(msg: &str) -> ExitCode {
    eprintln!("{msg}");
    eprint!("{}", USAGE);
    ExitCode::from(2)
}

fn validate(cmd: Command, p: &Parsed) -> Result<(), String> {
    if !matches!(p.module.as_str(), "comic" | "novel") {
        return Err("--module must be comic or novel".to_owned());
    }
    if cmd != Command::Scan && !matches!(p.out_mode.as_str(), "same" | "custom" | "inplace") {
        return Err("--out-mode must be same, custom or inplace".to_owned());
    }
    if p.paths.is_empty() {
        return Err(format!(
            "{} requires at least one FILE_OR_DIR argument",
            cmd.name()
        ));
    }
    Ok(())
}

fn targets(p: &Parsed) -> (Target, NovelTarget) {
    (
        Target::new(p.screen_w, p.screen_h),
        NovelTarget::new(
            p.screen_w,
            p.screen_h,
            p.column,
            p.novel_rot_on,
            p.novel_rot_dir,
        ),
    )
}

fn build_engine(p: &Parsed) -> TaskEngine {
    let (comic_target, novel_target) = targets(p);
    let mut cfg = if p.module == "novel" {
        EngineConfig::novel(novel_target)
    } else {
        EngineConfig::comic(comic_target)
    };
    cfg.filter = p.filter.clone();
    cfg.quality = p.quality;
    cfg.overwrite = p.overwrite;
    cfg.rotate_spread = p.comic_rotate_spread;
    cfg.rotate_dir = p.comic_rotate_dir;
    cfg.scan_subdirs = p.scan_subdirs;
    cfg.out_mode = p.out_mode.clone();
    cfg.out_dir = p.out_dir.clone();
    cfg.ffmpeg = p.ffmpeg.clone();
    cfg.calibre = p.calibre.clone();
    if p.module == "novel" && p.column_set && p.column > p.screen_w {
        cfg.novel_column_too_wide = true;
    }

    let mut engine = TaskEngine::new(cfg);
    if p.no_ffmpeg || p.no_calibre {
        let ff = if p.no_ffmpeg {
            None
        } else {
            engine.resolved_ffmpeg().map(str::to_owned)
        };
        let cal = if p.no_calibre {
            None
        } else {
            engine.resolved_calibre().map(str::to_owned)
        };
        engine = engine.with_tools(ff, cal);
    }
    engine
}

fn render_scan_doc(
    module: &str,
    target: &str,
    entries: &[Value],
    failed: usize,
    error: &str,
    message: &str,
    warnings: &[String],
) -> String {
    let ok = error.is_empty() && failed == 0 && !entries.is_empty();
    let doc = json!({
        "schema": 1,
        "module": module,
        "target": target,
        "count": entries.len(),
        "failed": failed,
        "ok": ok,
        "error": error,
        "message": message,
        "warnings": warnings,
        "files": entries,
    });
    serde_json::to_string_pretty(&doc).unwrap_or_else(|_| "{}".to_owned())
}

fn cmd_scan(rest: &[String]) -> ExitCode {
    let p = match parse_opts(Command::Scan, rest) {
        Ok(p) => p,
        Err(e) => return usage_error(&e),
    };
    if let Err(e) = validate(Command::Scan, &p) {
        eprintln!("{e}");
        return ExitCode::from(2);
    }

    let (comic_target, novel_target) = targets(&p);
    let target_label = if p.module == "novel" {
        novel_target.label()
    } else {
        comic_target.label()
    };

    let mut engine = build_engine(&p);
    let add = engine.add_paths(&p.paths);
    if !add.ok {
        let error = add.error.clone().unwrap_or_else(|| "error".to_owned());
        let message = add.message.clone().unwrap_or_default();
        println!(
            "{}",
            render_scan_doc(
                &p.module,
                &target_label,
                &[],
                0,
                &error,
                &message,
                &add.warnings
            )
        );
        return ExitCode::from(1);
    }
    let warnings = add.warnings;
    engine.wait_until_idle();

    let files = engine.files();
    let infos = engine.infos();
    let mut entries: Vec<Value> = Vec::with_capacity(files.len());
    let mut failed = 0usize;
    for f in &files {
        let info = infos
            .get(f)
            .cloned()
            .unwrap_or_else(|| json!({"file": f, "path": f, "err": "读取失败"}));
        let err = info.get("err").and_then(Value::as_str).unwrap_or("");
        if !err.is_empty() {
            failed += 1;
        }
        entries.push(json!({"path": f, "info": info}));
    }

    let empty = files.is_empty();
    let (error, message) = if empty {
        (
            "empty",
            format!(
                "没有找到支持的文件（{}）",
                file_ops::SUPPORTED_EXT.join("、")
            ),
        )
    } else {
        ("", String::new())
    };
    println!(
        "{}",
        render_scan_doc(
            &p.module,
            &target_label,
            &entries,
            failed,
            error,
            &message,
            &warnings
        )
    );
    if !empty && failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn cmd_run(cmd: Command, rest: &[String]) -> ExitCode {
    let p = match parse_opts(cmd, rest) {
        Ok(p) => p,
        Err(e) => return usage_error(&e),
    };
    if let Err(e) = validate(cmd, &p) {
        eprintln!("{e}");
        return ExitCode::from(2);
    }
    if cmd == Command::Apply && file_ops::needs_inplace_confirm(true, &p.out_mode) && !p.yes {
        eprintln!("原地覆盖会直接改写源文件，原始内容不可恢复；确认请加 --yes。");
        return ExitCode::from(2);
    }

    let apply = match cmd {
        Command::Drive => p.apply_flag,
        Command::Preview => false,
        Command::Apply => true,
        Command::Scan => unreachable!("scan is handled by cmd_scan"),
    };
    let json_mode = p.json;
    let mut engine = build_engine(&p);

    let print_events = |events: Vec<Event>, require_done: bool| -> bool {
        let mut saw_done = false;
        let mut failed = 0usize;
        for ev in events {
            if json_mode {
                println!(
                    "{}",
                    serde_json::to_string(&ev).unwrap_or_else(|_| "{}".to_owned())
                );
            } else {
                match &ev {
                    Event::Log { msg, level } => println!("[{level}] {msg}"),
                    Event::Files { files } => println!("文件列表：{} 个", files.len()),
                    Event::ScanStart { module, total } => {
                        println!("开始扫描（{module}）：{total} 个文件")
                    }
                    Event::Scan { path, info } => {
                        let name = Path::new(path)
                            .file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.clone());
                        let err = info.get("err").and_then(|v| v.as_str()).unwrap_or("");
                        if !err.is_empty() {
                            println!("扫描 {name}：{err}");
                        } else if info.get("verdict").is_some() {
                            println!(
                                "扫描 {name}：{}（{} 张，中位高 {}）",
                                info.get("verdict").and_then(|v| v.as_str()).unwrap_or(""),
                                info.get("n_img").and_then(|v| v.as_u64()).unwrap_or(0),
                                info.get("h_med").and_then(|v| v.as_u64()).unwrap_or(0)
                            );
                        } else {
                            let need = match info.get("need") {
                                Some(serde_json::Value::Null) | None => "需 Calibre".to_owned(),
                                Some(v) => format!("需处理 {}", v.as_u64().unwrap_or(0)),
                            };
                            println!(
                                "扫描 {name}：{need}（插图页 {} / 混排 {} / 未识别 {}）",
                                info.get("page").and_then(|v| v.as_u64()).unwrap_or(0),
                                info.get("mixed").and_then(|v| v.as_u64()).unwrap_or(0),
                                info.get("unrecognized")
                                    .and_then(|v| v.as_u64())
                                    .unwrap_or(0)
                            );
                        }
                    }
                    Event::Progress { .. } | Event::Sub { .. } => {}
                    Event::ScanDone { module } => println!("扫描结束（{module}）"),
                    Event::Done {
                        done,
                        skipped,
                        failed: f,
                        stopped,
                        ..
                    } => {
                        println!(
                            "完成：成功 {done}，跳过 {skipped}，失败 {f}{}",
                            if *stopped { "（已停止）" } else { "" }
                        );
                        saw_done = true;
                        failed = *f;
                    }
                }
            }
            if let Event::Done { failed: f, .. } = &ev {
                saw_done = true;
                failed = *f;
            }
        }
        if saw_done {
            failed == 0
        } else if require_done {
            // A completed run always ends with `done`; its absence means the
            // worker died abnormally. Never report that as success.
            let msg = "处理线程未正常结束（没有收到完成事件）";
            if json_mode {
                println!("{}", json!({"type": "internal_error", "message": msg}));
            } else {
                eprintln!("内部错误：{msg}。");
            }
            false
        } else {
            true
        }
    };

    let add = engine.add_paths(&p.paths);
    if !add.ok {
        let msg = add.message.unwrap_or_else(|| "add_paths failed".to_owned());
        if json_mode {
            println!("{}", json!({"type": "error", "message": msg}));
        } else {
            eprintln!("{msg}");
        }
        return ExitCode::from(1);
    }
    engine.wait_until_idle();
    let _ = print_events(engine.drain_events(), false);

    let start = engine.start(apply, p.skip_kf8);
    if !start.ok {
        let err = start.error.unwrap_or_else(|| "error".to_owned());
        let msg = start.message.unwrap_or_default();
        if json_mode {
            println!(
                "{}",
                json!({"type": "start_error", "error": err, "message": msg, "count": start.count})
            );
        } else {
            eprintln!("start failed ({err}): {msg}");
        }
        return ExitCode::from(1);
    }
    engine.wait_until_idle();
    let ok = print_events(engine.drain_events(), true);
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
