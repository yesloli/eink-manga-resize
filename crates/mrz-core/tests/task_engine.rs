//! Node 22: headless task engine event sequence / preflight / apply / stop.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use mrz_core::comic::Target;
use mrz_core::novel::{NovelTarget, MIN_SIDE};
use mrz_core::novel_scan::scan_novel;
use mrz_core::task_engine::{EngineConfig, Event, TaskEngine};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("mrz_node22_{}_{}_{}", std::process::id(), tag, n));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).expect("create temp dir");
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

fn copy_fixture(rel: &str, dir: &Path, name: &str) -> PathBuf {
    let dst = dir.join(name);
    fs::copy(repo_root().join(rel), &dst).unwrap_or_else(|e| panic!("copy {rel}: {e}"));
    dst
}

fn event_type(ev: &Event) -> &'static str {
    match ev {
        Event::Log { .. } => "log",
        Event::Files { .. } => "files",
        Event::ScanStart { .. } => "scan_start",
        Event::Scan { .. } => "scan",
        Event::Progress { .. } => "progress",
        Event::Sub { .. } => "sub",
        Event::ScanDone { .. } => "scan_done",
        Event::Done { .. } => "done",
    }
}

fn event_types(events: &[Event]) -> Vec<&'static str> {
    events.iter().map(event_type).collect()
}

fn done_event(events: &[Event]) -> Event {
    events
        .iter()
        .find(|e| matches!(e, Event::Done { .. }))
        .cloned()
        .expect("done event")
}

fn setup_comic_dir(tag: &str) -> (TempDir, Vec<PathBuf>) {
    let dir = TempDir::new(tag);
    let files = vec![
        copy_fixture(
            "fixtures/epubs/ep04_mixed_rules.epub",
            dir.path(),
            "01_book.epub",
        ),
        copy_fixture(
            "fixtures/epubs/ep10_comic_point.epub",
            dir.path(),
            "02_point.epub",
        ),
        copy_fixture(
            "fixtures/epubs/ep14_not_zip.epub",
            dir.path(),
            "03_bad.epub",
        ),
        copy_fixture(
            "fixtures/epubs/ep04_mixed_rules.epub",
            dir.path(),
            "04_book2.epub",
        ),
    ];
    (dir, files)
}

fn comic_engine() -> TaskEngine {
    // Deterministic: no external tools are needed for these fixtures.
    TaskEngine::new(EngineConfig::comic(Target::new(1440, 1920))).with_tools(None, None)
}

#[test]
fn scan_event_sequence_and_preflight() {
    let (dir, _files) = setup_comic_dir("scan");
    let mut engine = comic_engine();
    let add = engine.add_paths(&[dir.path().to_path_buf()]);
    assert!(add.ok);
    assert_eq!(add.added, 4);
    assert_eq!(add.need_calibre, 0);
    engine.wait_until_idle();
    let events = engine.drain_events();

    // add_paths log -> files event -> scan_start -> (scan, progress)* -> scan_done
    let types = event_types(&events);
    assert_eq!(types[0], "log");
    assert_eq!(types[1], "files");
    assert_eq!(types[2], "scan_start");
    assert_eq!(types.last(), Some(&"scan_done"));
    let expected_tail = vec![
        "scan",
        "progress",
        "scan",
        "progress",
        "scan",
        "progress",
        "scan",
        "progress",
        "scan_done",
    ];
    assert_eq!(&types[3..], expected_tail.as_slice());

    match &events[0] {
        Event::Log { msg, level } => {
            assert_eq!(msg, "加入 4 个文件（共 4 个），已含全部子目录");
            assert_eq!(level, "info");
        }
        _ => unreachable!(),
    }
    match &events[2] {
        Event::ScanStart { module, total } => {
            assert_eq!(module, "comic");
            assert_eq!(*total, 4);
        }
        _ => unreachable!(),
    }
    // Scan payloads in sorted file order.
    let mut idx = 3usize;
    let want = [
        ("01_book.epub", "需放大"),
        ("02_point.epub", "点对点"),
        ("03_bad.epub", "读取失败"),
        ("04_book2.epub", "需放大"),
    ];
    for (pos, (name, verdict)) in want.iter().enumerate() {
        match &events[idx] {
            Event::Scan { path, info } => {
                assert!(path.ends_with(name), "{path} ends with {name}");
                assert_eq!(info["verdict"].as_str().unwrap_or(""), *verdict);
                if *verdict == "读取失败" {
                    assert_eq!(info["err"].as_str().unwrap_or(""), "File is not a zip file");
                } else if *verdict == "需放大" {
                    assert_eq!(info["n_img"].as_u64(), Some(4));
                    assert_eq!(info["h_med"].as_u64(), Some(1000));
                }
            }
            other => panic!("expected scan event, got {other:?}"),
        }
        match &events[idx + 1] {
            Event::Progress { i, n, label } => {
                assert_eq!((*i, *n, label.as_str()), (pos + 1, 4, "正在扫描"));
            }
            other => panic!("expected progress event, got {other:?}"),
        }
        idx += 2;
    }
    match &events[idx] {
        Event::ScanDone { module } => assert_eq!(module, "comic"),
        other => panic!("expected scan_done, got {other:?}"),
    }
    let poll = engine.poll();
    assert!(poll.events.is_empty());
    assert!(!poll.busy);
    assert_eq!(poll.phase, "");

    // --- preflight (apply = false): logs only, no files written -----------
    let start = engine.start(false, false);
    assert!(start.ok, "start failed: {start:?}");
    engine.wait_until_idle();
    let events = engine.drain_events();
    match &events[0] {
        Event::Log { msg, level } => {
            assert_eq!(msg, "");
            assert_eq!(level, "info");
        }
        other => panic!("expected empty header log, got {other:?}"),
    }
    match &events[1] {
        Event::Log { msg, .. } => assert_eq!(
            msg,
            "── 预演扫描 ──  目标：等比撑满 1440×1920（不改动任何文件）"
        ),
        other => panic!("expected header log, got {other:?}"),
    }
    let logs: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            Event::Log { msg, .. } => Some(msg.as_str()),
            _ => None,
        })
        .collect();
    assert!(logs.contains(&"  [1/4] 01_book.epub  →  需处理（4 张，中位高 1000）"));
    assert!(logs.contains(&"  [2/4] 02_point.epub  →  已点对点，跳过"));
    assert!(logs.contains(&"  [3/4] 03_bad.epub  →  File is not a zip file"));
    assert!(logs.contains(&"  [4/4] 04_book2.epub  →  需处理（4 张，中位高 1000）"));
    let progress: Vec<(usize, usize, &str)> = events
        .iter()
        .filter_map(|e| match e {
            Event::Progress { i, n, label } => Some((*i, *n, label.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        progress,
        vec![
            (1, 4, "01_book.epub"),
            (2, 4, "02_point.epub"),
            (3, 4, "03_bad.epub"),
            (4, 4, "04_book2.epub"),
        ]
    );
    match done_event(&events) {
        Event::Done {
            done,
            skipped,
            failed,
            stopped,
            open_dir,
        } => {
            assert_eq!((done, skipped, failed, stopped), (2, 1, 1, false));
            assert_eq!(open_dir, dir.path().to_string_lossy());
        }
        _ => unreachable!(),
    }
    // No outputs created during preflight: only the 4 inputs exist.
    let names: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 4, "preflight wrote files: {names:?}");
}

#[test]
fn apply_creates_outputs_and_overwrite_rules() {
    fn custom_engine(out_dir: &Path, overwrite: bool) -> TaskEngine {
        let mut cfg = EngineConfig::comic(Target::new(1440, 1920));
        cfg.out_mode = "custom".to_owned();
        cfg.out_dir = out_dir.to_string_lossy().into_owned();
        cfg.overwrite = overwrite;
        TaskEngine::new(cfg).with_tools(None, None)
    }
    fn run_events(engine: &mut TaskEngine, src: &Path, apply: bool) -> Vec<Event> {
        assert!(engine.add_paths(&[src.to_path_buf()]).ok);
        engine.wait_until_idle();
        let _ = engine.drain_events();
        assert!(engine.start(apply, false).ok);
        engine.wait_until_idle();
        engine.drain_events()
    }
    fn logs_of(events: &[Event]) -> Vec<String> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::Log { msg, .. } => Some(msg.clone()),
                _ => None,
            })
            .collect()
    }

    let (dir, _files) = setup_comic_dir("apply");
    let out_td = TempDir::new("apply_out");
    let out_dir = out_td.path().join("out");
    let out1 = out_dir.join("01_book_1920高.epub");
    let out4 = out_dir.join("04_book2_1920高.epub");

    // First apply: processes 01 & 04, skips point, fails bad.
    let mut engine = custom_engine(&out_dir, false);
    let events = run_events(&mut engine, dir.path(), true);
    let logs = logs_of(&events);
    assert!(logs.contains(&"── 开始处理 ──  目标：等比撑满 1440×1920".to_owned()));
    assert!(logs
        .iter()
        .any(|l| l.contains("      ✓ 01_book_1920高.epub  完成  ")));
    assert!(logs
        .iter()
        .any(|l| l.contains("      ✓ 04_book2_1920高.epub  完成  ")));
    assert!(logs.contains(&"  [3/4] 03_bad.epub  →  File is not a zip file".to_owned()));
    assert!(!logs.iter().any(|l| l.contains("      ✓ 03_bad")));
    match done_event(&events) {
        Event::Done {
            done,
            skipped,
            failed,
            stopped,
            open_dir: got_open,
        } => {
            assert_eq!((done, skipped, failed, stopped), (2, 1, 1, false));
            assert_eq!(got_open, out_dir.to_string_lossy());
        }
        _ => unreachable!(),
    }
    assert!(out1.is_file() && out4.is_file());
    assert!(!out_dir.join("02_point_1920高.epub").exists());
    assert!(!out_dir.join("03_bad_1920高.epub").exists());
    for out in [&out1, &out4] {
        let names = mrz_core::zip_epub::read_entry_names(out).expect("valid output zip");
        assert_eq!(names.first().map(String::as_str), Some("mimetype"));
    }
    let leftovers: Vec<String> = fs::read_dir(&out_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("mrz_tmp"))
        .collect();
    assert!(leftovers.is_empty(), "temp leftovers: {leftovers:?}");

    // Second run with overwrite = false: existing outputs are skipped.
    let mut engine2 = custom_engine(&out_dir, false);
    let events = run_events(&mut engine2, dir.path(), true);
    let logs = logs_of(&events);
    assert!(logs
        .iter()
        .any(|l| l == "  [1/4] 01_book.epub  →  输出已存在，跳过（未勾选覆盖）"));
    assert!(logs
        .iter()
        .any(|l| l == "  [4/4] 04_book2.epub  →  输出已存在，跳过（未勾选覆盖）"));
    assert!(logs.iter().all(|l| !l.contains("      ✓")));
    match done_event(&events) {
        Event::Done {
            done,
            skipped,
            failed,
            ..
        } => assert_eq!((done, skipped, failed), (0, 3, 1)),
        _ => unreachable!(),
    }

    // Third run with overwrite = true: existing outputs are replaced.
    let mut engine3 = custom_engine(&out_dir, true);
    let events = run_events(&mut engine3, dir.path(), true);
    let logs = logs_of(&events);
    assert!(logs
        .iter()
        .any(|l| l.starts_with("  [1/4] 01_book.epub  →  覆盖已有输出（原 ")));
    assert!(logs
        .iter()
        .any(|l| l.contains("      ✓ 01_book_1920高.epub  完成  ") && l.ends_with("（已覆盖）")));
    match done_event(&events) {
        Event::Done {
            done,
            skipped,
            failed,
            ..
        } => assert_eq!((done, skipped, failed), (2, 1, 1)),
        _ => unreachable!(),
    }
}

#[test]
fn novel_scan_preflight_apply_and_idempotent_skip() {
    let dir = TempDir::new("novel");
    copy_fixture("fixtures/epubs/ep01_basic_novel.epub", dir.path(), "a.epub");
    copy_fixture("fixtures/epubs/ep12_no_images.epub", dir.path(), "b.epub");
    let target = NovelTarget::new(1440, 1920, 1300, true, 1);
    let mut engine = TaskEngine::new(EngineConfig::novel(target)).with_tools(None, None);
    let add = engine.add_paths(&[dir.path().to_path_buf()]);
    assert!(add.ok);
    assert_eq!(add.added, 2);
    engine.wait_until_idle();
    let events = engine.drain_events();
    let scans: Vec<(String, serde_json::Value)> = events
        .iter()
        .filter_map(|e| match e {
            Event::Scan { path, info } => Some((path.clone(), info.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(scans.len(), 2);
    assert!(scans[0].0.ends_with("a.epub"));
    assert_eq!(scans[0].1["path"].as_str(), Some(scans[0].0.as_str()));
    assert_eq!(scans[0].1["page"].as_u64(), Some(1));
    assert_eq!(scans[0].1["mixed"].as_u64(), Some(1));
    assert_eq!(scans[0].1["text"].as_u64(), Some(2));
    assert_eq!(scans[0].1["need"].as_u64(), Some(2));
    assert_eq!(scans[0].1["unrecognized"].as_u64(), Some(0));
    assert_eq!(scans[0].1["err"].as_str(), Some(""));
    assert!(scans[1].0.ends_with("b.epub"));
    assert_eq!(scans[1].1["need"].as_u64(), Some(0));
    assert_eq!(scans[1].1["text"].as_u64(), Some(1));

    // Preflight: need=2 and need=0 both count as "would process"/done.
    assert!(engine.start(false, false).ok);
    engine.wait_until_idle();
    let events = engine.drain_events();
    let logs: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            Event::Log { msg, .. } => Some(msg.clone()),
            _ => None,
        })
        .collect();
    assert!(logs.contains(
        &"── 预演扫描 ──  轻小说：屏幕 1440×1920，版心 1300，跨页顺时针 90°（不改动任何文件）"
            .to_owned()
    ));
    assert!(logs.contains(&"  [1/2] a.epub  →  需处理 2 张（插图页 1 / 混排 1）".to_owned()));
    assert!(logs.contains(&"  [2/2] b.epub  →  需处理 0 张（插图页 0 / 混排 0）".to_owned()));
    match done_event(&events) {
        Event::Done {
            done,
            skipped,
            failed,
            ..
        } => assert_eq!((done, skipped, failed), (2, 0, 0)),
        _ => unreachable!(),
    }
    assert!(!dir.path().join("a_1920屏.epub").exists());

    // Apply: a.epub is processed (1 unique image after dedupe in ep01? done from
    // Python baseline is checked dynamically), b.epub is skipped as need==0.
    assert!(engine.start(true, false).ok);
    engine.wait_until_idle();
    let events = engine.drain_events();
    let logs: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            Event::Log { msg, .. } => Some(msg.clone()),
            _ => None,
        })
        .collect();
    assert!(logs
        .contains(&"── 开始处理 ──  轻小说：屏幕 1440×1920，版心 1300，跨页顺时针 90°".to_owned()));
    assert!(logs.contains(&"  [2/2] b.epub  →  已适配，跳过".to_owned()));
    assert!(logs
        .iter()
        .any(|l| l.contains("      ✓ a_1920屏.epub  完成  ")));
    let out = dir.path().join("a_1920屏.epub");
    assert!(out.is_file());
    let out_scan = scan_novel(&out, &target);
    assert_eq!(out_scan.need, 0, "output should be fully fitted");

    // Second apply on the output directory: both files need == 0 -> skipped.
    let dir2 = TempDir::new("novel_idem");
    fs::copy(&out, dir2.path().join("a.epub")).unwrap();
    copy_fixture("fixtures/epubs/ep12_no_images.epub", dir2.path(), "b.epub");
    let mut engine2 = TaskEngine::new(EngineConfig::novel(target)).with_tools(None, None);
    engine2.add_paths(&[dir2.path().to_path_buf()]);
    engine2.wait_until_idle();
    let _ = engine2.drain_events();
    assert!(engine2.start(true, false).ok);
    engine2.wait_until_idle();
    let events = engine2.drain_events();
    match done_event(&events) {
        Event::Done {
            done,
            skipped,
            failed,
            ..
        } => assert_eq!((done, skipped, failed), (0, 2, 0)),
        _ => unreachable!(),
    }
}

#[test]
fn kf8_calibre_gate_and_config_errors() {
    let dir = TempDir::new("kf8gate");
    copy_fixture("fixtures/kf8/sample.mobi", dir.path(), "k.mobi");
    let target = NovelTarget::new(1440, 1920, 1300, true, 2);
    let mut engine = TaskEngine::new(EngineConfig::novel(target)).with_tools(None, None);
    let add = engine.add_paths(&[dir.path().to_path_buf()]);
    assert!(add.ok);
    assert_eq!(add.added, 1);
    assert_eq!(add.need_calibre, 1);
    engine.wait_until_idle();
    let events = engine.drain_events();
    let logs: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            Event::Log { msg, level } => {
                assert!(
                    level == "warn" || level == "info",
                    "unexpected level {level}"
                );
                Some(msg.clone())
            }
            _ => None,
        })
        .collect();
    assert!(logs.contains(&"检测到 1 个 MOBI / AZW3，但本机没找到 Calibre。".to_owned()));
    let scan = events
        .iter()
        .find_map(|e| match e {
            Event::Scan { info, .. } => Some(info.clone()),
            _ => None,
        })
        .expect("scan event");
    assert_eq!(scan["ext"].as_str(), Some(".mobi"));
    assert_eq!(scan["kind"].as_str(), Some("novel_kf8"));
    assert!(scan["need"].is_null());

    let blocked = engine.start(true, false);
    assert!(!blocked.ok);
    assert_eq!(blocked.error.as_deref(), Some("calibre"));
    assert_eq!(blocked.count, Some(1));
    assert!(!engine.is_busy());

    let start = engine.start(true, true);
    assert!(start.ok, "skip_kf8 start failed: {start:?}");
    engine.wait_until_idle();
    let events = engine.drain_events();
    let logs: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            Event::Log { msg, .. } => Some(msg.clone()),
            _ => None,
        })
        .collect();
    assert!(logs.contains(&"  [1/1] k.mobi  →  需要 Calibre，已跳过".to_owned()));
    match done_event(&events) {
        Event::Done {
            done,
            skipped,
            failed,
            ..
        } => assert_eq!((done, skipped, failed), (0, 1, 0)),
        _ => unreachable!(),
    }

    // Validation: empty file list.
    let mut empty = TaskEngine::new(EngineConfig::comic(Target::new(1440, 1920)));
    let res = empty.start(false, false);
    assert_eq!(res.error.as_deref(), Some("empty"));
    assert_eq!(res.message.as_deref(), Some("先添加文件。"));
    // Validation: custom output dir missing.
    let mut cfg = EngineConfig::comic(Target::new(1440, 1920));
    cfg.out_mode = "custom".to_owned();
    cfg.out_dir = "  ".to_owned();
    let mut eng = TaskEngine::new(cfg).with_tools(None, None);
    eng.add_paths(&[dir.path().to_path_buf()]);
    eng.wait_until_idle();
    let _ = eng.drain_events();
    let res = eng.start(false, true);
    assert_eq!(res.error.as_deref(), Some("config"));
    assert_eq!(res.message.as_deref(), Some("请选择输出目录。"));

    // Validation: novel column wider than screen (pre-clamp flag from config).
    let mut ncfg = EngineConfig::novel(NovelTarget::new(1000, 1400, 1000, true, 1));
    ncfg.novel_column_too_wide = true;
    let mut neng = TaskEngine::new(ncfg).with_tools(None, None);
    neng.add_paths(&[dir.path().to_path_buf()]);
    neng.wait_until_idle();
    let _ = neng.drain_events();
    let res = neng.start(false, false);
    assert_eq!(res.error.as_deref(), Some("config"));
    assert_eq!(res.message.as_deref(), Some("版心宽不能大于屏幕宽。"));
}

#[test]
fn stop_is_responsive_and_reports_stopped() {
    let dir = TempDir::new("stop");
    let out_dir = dir.path().join("out");
    for i in 0..24 {
        copy_fixture(
            "fixtures/epubs/ep04_mixed_rules.epub",
            dir.path(),
            &format!("b{i:02}.epub"),
        );
    }
    let mut cfg = EngineConfig::comic(Target::new(1440, 1920));
    cfg.out_mode = "custom".to_owned();
    cfg.out_dir = out_dir.to_string_lossy().into_owned();
    let mut engine = TaskEngine::new(cfg).with_tools(None, None);
    assert!(engine.add_paths(&[dir.path().to_path_buf()]).ok);
    engine.wait_until_idle();
    let _ = engine.drain_events();

    assert!(engine.start(true, false).ok);
    let mut collected: Vec<Event> = Vec::new();
    let mut stop_sent_at: Option<Instant> = None;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        std::thread::sleep(Duration::from_millis(1));
        let poll = engine.poll();
        let busy = poll.busy;
        collected.extend(poll.events);
        if stop_sent_at.is_none() {
            let started = collected.iter().any(|e| {
                matches!(
                    e,
                    Event::Log { msg, .. } if msg.starts_with("── 开始处理 ──")
                ) || matches!(e, Event::Progress { .. })
            });
            if started || !busy {
                // Reject a second start/add while the worker processes files.
                let busy_res = engine.start(false, false);
                if busy_res.ok {
                    // The worker might have finished already (very fast machine);
                    // then the stop test degrades to a normal completion check.
                    break;
                }
                assert_eq!(busy_res.error.as_deref(), Some("busy"));
                let add_res = engine.add_paths(&[dir.path().to_path_buf()]);
                assert!(!add_res.ok);
                assert_eq!(add_res.error.as_deref(), Some("busy"));
                engine.stop();
                stop_sent_at = Some(Instant::now());
                break;
            }
        }
        if Instant::now() > deadline {
            panic!("run did not start in time");
        }
    }
    engine.wait_until_idle();
    let stop_elapsed = stop_sent_at.map(|t| t.elapsed()).unwrap_or_default();
    collected.extend(engine.drain_events());
    let done = done_event(&collected);
    match done {
        Event::Done {
            done,
            skipped: _,
            failed,
            stopped,
            open_dir,
        } => {
            assert_eq!(failed, 0);
            assert_eq!(open_dir, out_dir.to_string_lossy());
            assert!(
                stop_elapsed < Duration::from_secs(5),
                "stop took {stop_elapsed:?}"
            );
            if stop_sent_at.is_some() {
                assert!(stopped, "done.stopped should be true after stop()");
                assert!(done < 24, "expected stop before all 24 files (done={done})");
            }
        }
        _ => unreachable!(),
    }
    // Outputs are either absent or valid zip files; no temp leftovers.
    if let Ok(rd) = fs::read_dir(&out_dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            assert!(!name.contains("mrz_tmp"), "temp leftover: {name}");
            if name.ends_with(".epub") {
                let names = mrz_core::zip_epub::read_entry_names(&entry.path())
                    .unwrap_or_else(|e| panic!("invalid output {name}: {e}"));
                assert_eq!(names.first().map(String::as_str), Some("mimetype"));
            }
        }
    }
}

#[test]
fn repeated_scan_and_preflight_events_are_stable() {
    fn signature(events: &[Event]) -> Vec<String> {
        events
            .iter()
            .map(|ev| match ev {
                Event::Log { msg, level } => format!("log:{level}:{msg}"),
                Event::Files { files } => {
                    let names: Vec<String> = files
                        .iter()
                        .map(|f| {
                            Path::new(f)
                                .file_name()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_default()
                        })
                        .collect();
                    format!("files:{names:?}")
                }
                Event::ScanStart { module, total } => format!("scan_start:{module}:{total}"),
                Event::Sub { a, b } => format!("sub:{a}:{b}"),
                Event::Scan { path, info } => format!(
                    "scan:{}:{}:{}",
                    Path::new(path)
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    info["verdict"].as_str().unwrap_or(""),
                    info["need"].as_u64().unwrap_or(0)
                ),
                Event::Progress { i, n, label } => format!("progress:{i}:{n}:{label}"),
                Event::ScanDone { module } => format!("scan_done:{module}"),
                Event::Done {
                    done,
                    skipped,
                    failed,
                    stopped,
                    ..
                } => format!("done:{done}:{skipped}:{failed}:{stopped}"),
            })
            .collect()
    }

    let mut previous: Option<Vec<String>> = None;
    for run in 0..3 {
        let dir = TempDir::new(&format!("repeat{run}"));
        copy_fixture(
            "fixtures/epubs/ep04_mixed_rules.epub",
            dir.path(),
            "01_book.epub",
        );
        copy_fixture(
            "fixtures/epubs/ep10_comic_point.epub",
            dir.path(),
            "02_point.epub",
        );
        let mut engine = comic_engine();
        assert!(engine.add_paths(&[dir.path().to_path_buf()]).ok);
        engine.wait_until_idle();
        let mut events = engine.drain_events();
        assert!(engine.start(false, false).ok);
        engine.wait_until_idle();
        events.extend(engine.drain_events());
        let sig = signature(&events);
        if let Some(prev) = &previous {
            assert_eq!(prev, &sig, "event sequence differs on run {run}");
        }
        previous = Some(sig);
    }
}

#[test]
fn helper_constants_are_consistent() {
    // Guard against accidentally loosening the shared threshold constants.
    assert_eq!(MIN_SIDE, 400);
}

/// Node 35 regression (found by the packaged-EXE visible smoke): the GUI polls
/// once per frame. A worker finishing between the poll's reads used to let the
/// UI observe `busy == false` without the session's terminal event, so it
/// stopped polling and stayed on "正在处理…" until the next input event woke
/// a frame. Invariant: whenever `poll()` returns `busy == false`, the terminal
/// event of that session (`ScanDone` for scans, `Done` for runs) was returned
/// by this poll or an earlier one.
#[test]
fn poll_never_reports_idle_before_the_terminal_event() {
    for round in 0..8 {
        let (dir, _files) = setup_comic_dir(&format!("poll_order_{round}"));
        let mut engine = comic_engine();
        assert!(engine.add_paths(&[dir.path().to_path_buf()]).ok);

        // Scan session.
        let mut saw_scan_done = false;
        loop {
            let poll = engine.poll();
            for ev in &poll.events {
                if matches!(ev, Event::ScanDone { .. }) {
                    saw_scan_done = true;
                }
            }
            if !poll.busy {
                assert!(saw_scan_done, "round {round}: idle scan without ScanDone");
                break;
            }
            std::hint::spin_loop();
        }

        // Preflight run session: idle must imply Done was seen.
        assert!(engine.start(false, false).ok);
        let mut saw_done = false;
        loop {
            let poll = engine.poll();
            for ev in &poll.events {
                if matches!(ev, Event::Done { .. }) {
                    saw_done = true;
                }
            }
            if !poll.busy {
                assert!(saw_done, "round {round}: idle run without Done");
                break;
            }
            std::hint::spin_loop();
        }

        // Explicit rescan session.
        assert!(engine.rescan().ok);
        let mut rescan_done = false;
        loop {
            let poll = engine.poll();
            for ev in &poll.events {
                if matches!(ev, Event::ScanDone { .. }) {
                    rescan_done = true;
                }
            }
            if !poll.busy {
                assert!(rescan_done, "round {round}: idle rescan without ScanDone");
                break;
            }
            std::hint::spin_loop();
        }
    }
}
