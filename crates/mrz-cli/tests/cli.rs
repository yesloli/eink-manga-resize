//! Node 25: `mrz-cli scan / preview / apply` closed-loop tests.
//!
//! Parity assertions reuse the Python-generated baselines:
//! - `fixtures/manifest.json` (`expected.comic` / `expected.novel` scan fields);
//! - `tools/oracle/baselines/epub_rewrite.json` (ep04 default case);
//! - `tools/oracle/baselines/novel_rewrite.json` (ep05 default case, rot_dir 1).
//!
//! `full_closed_loop_run_record` also writes the saved run record when
//! `MRZ_CLI_RECORD` is set (relative paths resolve against the repo root).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use mrz_core::zip_epub::EpubBook;
use serde_json::Value;
use sha2::{Digest, Sha256};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("mrz_node25_{}_{}_{}", std::process::id(), tag, n));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Only the single temp directory created above.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_mrz-cli")
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn run(cwd: &Path, args: &[&str]) -> Run {
    let out = Command::new(bin())
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("run mrz-cli");
    Run {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).expect("read json")).expect("json")
}

fn manifest() -> Value {
    read_json(&repo_root().join("fixtures/manifest.json"))
}

fn baseline(name: &str) -> Value {
    read_json(&repo_root().join("tools/oracle/baselines").join(name))
}

fn copy_epub_fixtures(m: &Value, dst: &Path, only: &[&str]) {
    fs::create_dir_all(dst).expect("create fixture dir");
    for e in m["epubs"].as_array().expect("epubs") {
        let id = e["id"].as_str().expect("id");
        if !only.is_empty() && !only.contains(&id) {
            continue;
        }
        let rel = e["path"].as_str().expect("path");
        let src = repo_root().join(rel);
        let name = Path::new(rel).file_name().expect("file name");
        fs::copy(&src, dst.join(name)).expect("copy fixture");
    }
}

fn scan_entry<'a>(doc: &'a Value, file_name: &str) -> &'a Value {
    doc["files"]
        .as_array()
        .expect("files array")
        .iter()
        .find(|f| {
            f["path"]
                .as_str()
                .and_then(|p| Path::new(p).file_name())
                .and_then(|n| n.to_str())
                == Some(file_name)
        })
        .unwrap_or_else(|| panic!("no scan entry for {file_name} in {doc}"))
        .get("info")
        .expect("info")
}

fn ndjson(stdout: &str) -> Vec<Value> {
    stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("bad JSON line {l}: {e}")))
        .collect()
}

fn done_event(events: &[Value]) -> &Value {
    events
        .iter()
        .rev()
        .find(|e| e["type"] == "done")
        .expect("done event")
}

fn epub_case<'a>(bl: &'a Value, id: &str, case: &str) -> &'a Value {
    let book = bl["epubs"]
        .as_array()
        .expect("epubs")
        .iter()
        .find(|e| e["id"].as_str() == Some(id))
        .unwrap_or_else(|| panic!("baseline missing book {id}"));
    book.get("cases")
        .and_then(|cases| cases.get(case))
        .unwrap_or_else(|| panic!("baseline missing case {id}/{case}"))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut s = String::with_capacity(digest.len() * 2);
    for b in digest.iter() {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn is_text_entry(name: &str) -> bool {
    let low = name.to_lowercase();
    low.ends_with(".xhtml")
        || low.ends_with(".html")
        || low.ends_with(".htm")
        || low.ends_with(".css")
}

/// Sorted entry names + sha256 of every XHTML/HTML/CSS entry of an EPUB.
fn zip_summary(path: &Path) -> (Vec<String>, BTreeMap<String, String>) {
    let mut book = EpubBook::open(path).expect("open output epub");
    let mut names = book.entry_names().expect("entry names");
    names.sort();
    let mut text = BTreeMap::new();
    for name in &names {
        if is_text_entry(name) {
            let data = book.read(name).expect("read entry");
            text.insert(name.clone(), sha256_hex(&data));
        }
    }
    (names, text)
}

fn assert_baseline_case(case: &Value, produced: &Path, label: &str) {
    assert_eq!(case["ok"], true, "{label} baseline ok");
    let (entries, text) = zip_summary(produced);
    let mut expected: Vec<String> = case["entries"]
        .as_array()
        .expect("baseline entries")
        .iter()
        .map(|v| v.as_str().expect("entry name").to_owned())
        .collect();
    expected.sort();
    assert_eq!(entries, expected, "{label} output entries");
    let exp_text = case["text_sha256"].as_object().expect("text_sha256");
    assert_eq!(text.len(), exp_text.len(), "{label} text entry count");
    for (name, sha) in exp_text {
        assert_eq!(
            text.get(name).map(String::as_str),
            sha.as_str(),
            "{label} text sha256 of {name}"
        );
    }
}

/// Every baseline log line (image counts / rewrite counts) must appear, in
/// order, as an exact `log` event message of the CLI run.
fn assert_baseline_logs(events: &[Value], case: &Value, label: &str) {
    let logs: Vec<&str> = events
        .iter()
        .filter(|e| e["type"] == "log")
        .filter_map(|e| e["msg"].as_str())
        .collect();
    let mut pos = 0usize;
    for want in case["logs"].as_array().expect("baseline logs") {
        let want = want.as_str().expect("log text");
        let found = logs[pos..]
            .iter()
            .position(|m| *m == want)
            .unwrap_or_else(|| panic!("{label}: missing baseline log {want:?} in {logs:?}"));
        pos += found + 1;
    }
}

#[test]
fn help_and_usage_contract() {
    let td = TempDir::new("help");
    let out = run(td.path(), &["--help"]);
    assert_eq!(out.code, Some(0));
    for word in [
        "scan",
        "preview",
        "apply",
        "drive",
        "--selftest",
        "--yes",
        "SCAN JSON",
        "EXIT CODES",
    ] {
        assert!(out.stdout.contains(word), "help missing {word}");
    }
    let out = run(td.path(), &["--version"]);
    assert_eq!(out.code, Some(0));
    assert!(out.stdout.starts_with("mrz-cli "), "version={}", out.stdout);

    for sub in ["scan", "preview", "apply", "drive"] {
        let out = run(td.path(), &[sub, "--help"]);
        assert_eq!(out.code, Some(0), "sub={sub}");
        assert!(out.stdout.contains("USAGE"), "sub={sub}");
    }

    for args in [
        vec!["bogus"],
        vec!["scan", "--nope", "x"],
        vec!["scan"],
        vec!["preview"],
        vec!["apply"],
        vec!["scan", "--out-mode", "same", "x"],
        vec!["scan", "--skip-kf8", "x"],
        vec!["preview", "--apply", "x"],
        vec!["drive", "--yes", "x"],
        vec!["preview", "--yes", "x"],
        vec!["scan", "--module", "music", "x"],
        vec!["preview", "--out-mode", "bogus", "x"],
        vec!["scan", "--screen", "0x10", "x"],
    ] {
        let out = run(td.path(), &args);
        assert_eq!(
            out.code,
            Some(2),
            "args={args:?} stdout={} stderr={}",
            out.stdout,
            out.stderr
        );
    }
}

#[test]
fn scan_comic_fixtures_match_python_manifest() {
    let m = manifest();
    let td = TempDir::new("scan_comic");
    let all = td.path().join("all");
    copy_epub_fixtures(&m, &all, &[]);

    let out = run(td.path(), &["scan", "--module", "comic", "all"]);
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(doc["schema"], 1);
    assert_eq!(doc["module"], "comic");
    assert_eq!(doc["target"], "等比撑满 1440×1920");
    assert_eq!(doc["count"], 15);
    assert_eq!(doc["failed"], 4);
    assert_eq!(doc["ok"], false);
    assert_eq!(doc["error"], "");
    assert_eq!(doc["message"], "");
    let files = doc["files"].as_array().expect("files");
    assert_eq!(files.len(), 15);

    // Collected paths are absolute and sorted by code point (collect order).
    let paths: Vec<&str> = files
        .iter()
        .map(|f| f["path"].as_str().expect("path"))
        .collect();
    assert!(paths.iter().all(|p| Path::new(p).is_absolute()));
    let mut sorted = paths.clone();
    sorted.sort();
    assert_eq!(paths, sorted);

    for e in m["epubs"].as_array().expect("epubs") {
        let id = e["id"].as_str().expect("id");
        let name = format!("{id}.epub");
        let info = scan_entry(&doc, &name);
        let exp = &e["expected"]["comic"];
        for key in [
            "n_img", "h_med", "h_min", "h_max", "w_med", "chars", "kind", "verdict", "err",
        ] {
            assert_eq!(&info[key], &exp[key], "{id} field {key}: info={info}");
        }
        assert_eq!(info["name"].as_str(), Some(name.as_str()));
        assert_eq!(info["ext"].as_str(), Some(".epub"));
    }

    // Only readable fixtures: exit 0, ok true.
    let good = td.path().join("good");
    copy_epub_fixtures(
        &m,
        &good,
        &["ep01_basic_novel", "ep04_mixed_rules", "ep10_comic_point"],
    );
    let out = run(td.path(), &["scan", "--module", "comic", "good"]);
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(doc["count"], 3);
    assert_eq!(doc["failed"], 0);
    assert_eq!(doc["ok"], true);

    // Nothing collected: error "empty", exit 1, still valid JSON.
    fs::create_dir_all(td.path().join("empty")).unwrap();
    let out = run(td.path(), &["scan", "empty"]);
    assert_eq!(out.code, Some(1));
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(doc["count"], 0);
    assert_eq!(doc["ok"], false);
    assert_eq!(doc["error"], "empty");
    assert!(doc["message"]
        .as_str()
        .unwrap()
        .contains("没有找到支持的文件"));
}

#[test]
fn scan_novel_fixtures_match_python_manifest() {
    let m = manifest();
    let td = TempDir::new("scan_novel");
    let all = td.path().join("all");
    copy_epub_fixtures(&m, &all, &[]);

    let out = run(td.path(), &["scan", "--module", "novel", "all"]);
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(doc["schema"], 1);
    assert_eq!(doc["module"], "novel");
    assert_eq!(doc["target"], "屏幕 1440×1920，版心 1300，跨页逆时针 90°");
    assert_eq!(doc["count"], 15);
    assert_eq!(doc["failed"], 2);
    assert_eq!(doc["ok"], false);
    assert_eq!(doc["error"], "");

    for e in m["epubs"].as_array().expect("epubs") {
        let id = e["id"].as_str().expect("id");
        let name = format!("{id}.epub");
        let info = scan_entry(&doc, &name);
        let exp = &e["expected"]["novel"];
        for key in ["page", "mixed", "text", "need", "unrecognized", "err"] {
            assert_eq!(&info[key], &exp[key], "{id} field {key}: info={info}");
        }
        assert_eq!(info["name"].as_str(), Some(name.as_str()));
        assert_eq!(info["ext"].as_str(), Some(".epub"));
    }

    let good = td.path().join("good");
    copy_epub_fixtures(
        &m,
        &good,
        &["ep01_basic_novel", "ep04_mixed_rules", "ep05_case_percent"],
    );
    let out = run(td.path(), &["scan", "--module", "novel", "good"]);
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(doc["count"], 3);
    assert_eq!(doc["failed"], 0);
    assert_eq!(doc["ok"], true);
}

#[test]
fn preview_writes_no_files_and_reports_counts() {
    let m = manifest();
    let td = TempDir::new("preview");
    let src = td.path().join("in");
    copy_epub_fixtures(&m, &src, &["ep04_mixed_rules", "ep10_comic_point"]);
    let before = fs::read_dir(&src).unwrap().count();

    let out = run(
        td.path(),
        &[
            "preview",
            "--module",
            "comic",
            "--no-ffmpeg",
            "--no-calibre",
            "in",
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    assert!(
        out.stdout
            .contains("── 预演扫描 ──  目标：等比撑满 1440×1920（不改动任何文件）"),
        "{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("完成：成功 1，跳过 1，失败 0"),
        "{}",
        out.stdout
    );
    assert_eq!(fs::read_dir(&src).unwrap().count(), before);
    let leftover: Vec<String> = fs::read_dir(td.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        leftover,
        vec!["in".to_owned()],
        "preview wrote unexpected entries"
    );

    // JSON mode: one event per line, done={done:1, skipped:1, failed:0}.
    let out = run(
        td.path(),
        &[
            "preview",
            "--module",
            "comic",
            "--json",
            "--no-ffmpeg",
            "--no-calibre",
            "in",
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let types: Vec<&str> = events
        .iter()
        .map(|e| e["type"].as_str().unwrap_or(""))
        .collect();
    for needed in [
        "files",
        "scan_start",
        "scan",
        "scan_done",
        "progress",
        "done",
    ] {
        assert!(types.contains(&needed), "missing {needed} in {types:?}");
    }
    let done = done_event(&events);
    assert_eq!(done["done"], 1);
    assert_eq!(done["skipped"], 1);
    assert_eq!(done["failed"], 0);
    assert_eq!(done["stopped"], false);
    assert_eq!(fs::read_dir(&src).unwrap().count(), before);

    // Existing custom output directory stays empty after preview.
    let outdir = td.path().join("out");
    fs::create_dir_all(&outdir).unwrap();
    let out = run(
        td.path(),
        &[
            "preview",
            "--module",
            "comic",
            "--out-mode",
            "custom",
            "--out-dir",
            "out",
            "--json",
            "--no-ffmpeg",
            "--no-calibre",
            "in",
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    assert_eq!(fs::read_dir(&outdir).unwrap().count(), 0);
    let events = ndjson(&out.stdout);
    assert_eq!(done_event(&events)["done"], 1);
}

#[test]
fn apply_comic_output_matches_python_baseline_and_closes_loop() {
    let m = manifest();
    let td = TempDir::new("apply_comic");
    let src = td.path().join("in");
    copy_epub_fixtures(&m, &src, &["ep04_mixed_rules"]);

    let out = run(
        td.path(),
        &[
            "apply",
            "--module",
            "comic",
            "--out-mode",
            "custom",
            "--out-dir",
            "out",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            "in",
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let done = done_event(&events);
    let bl = baseline("epub_rewrite.json");
    let case = epub_case(&bl, "ep04_mixed_rules", "default");
    // The engine's `done` counts processed books; the Python result's `done` /
    // `logs` count images and rewritten files (verified through the log lines).
    assert_eq!(case["done"], 4);
    assert_eq!(case["skipped"], 0);
    assert_eq!(done["done"], 1);
    assert_eq!(done["skipped"], case["skipped"]);
    assert_eq!(done["failed"], 0);
    assert_eq!(done["stopped"], false);
    assert_baseline_logs(&events, case, "ep04_mixed_rules/default");

    let out_dir = td.path().join("out");
    let produced = out_dir.join("ep04_mixed_rules_1920高.epub");
    assert!(produced.is_file(), "missing {}", produced.display());
    assert_baseline_case(case, &produced, "ep04_mixed_rules/default");
    let names: Vec<String> = fs::read_dir(&out_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["ep04_mixed_rules_1920高.epub".to_owned()]);

    // Closed loop: rescan the produced book -> 点对点, apply again -> skipped.
    let in2 = td.path().join("in2");
    fs::create_dir_all(&in2).unwrap();
    fs::copy(&produced, in2.join("ep04_done.epub")).unwrap();
    let out = run(td.path(), &["scan", "--module", "comic", "in2"]);
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(doc["ok"], true);
    let info = scan_entry(&doc, "ep04_done.epub");
    assert_eq!(info["verdict"].as_str(), Some("点对点"));
    assert_eq!(info["err"].as_str(), Some(""));

    let out = run(
        td.path(),
        &[
            "apply",
            "--module",
            "comic",
            "--out-mode",
            "custom",
            "--out-dir",
            "out2",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            "in2",
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let done = done_event(&events);
    assert_eq!(done["done"], 0);
    assert_eq!(done["skipped"], 1);
    assert_eq!(done["failed"], 0);
    assert_eq!(fs::read_dir(td.path().join("out2")).unwrap().count(), 0);
}

#[test]
fn apply_novel_matches_python_baseline_and_second_pass_skips() {
    let m = manifest();
    let td = TempDir::new("apply_novel");
    let src = td.path().join("in");
    copy_epub_fixtures(&m, &src, &["ep05_case_percent"]);

    let out = run(
        td.path(),
        &[
            "apply",
            "--module",
            "novel",
            "--rotate-dir",
            "1",
            "--out-mode",
            "custom",
            "--out-dir",
            "out",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            "in",
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let done = done_event(&events);
    let bl = baseline("novel_rewrite.json");
    let case = epub_case(&bl, "ep05_case_percent", "default");
    assert_eq!(case["done"], 2);
    assert_eq!(done["done"], 1);
    assert_eq!(done["skipped"], case["skipped"]);
    assert_eq!(done["failed"], 0);
    assert_eq!(done["stopped"], false);
    assert_baseline_logs(&events, case, "ep05_case_percent/default");

    let produced = td.path().join("out/ep05_case_percent_1920屏.epub");
    assert!(produced.is_file(), "missing {}", produced.display());
    assert_baseline_case(case, &produced, "ep05_case_percent/default");

    // Second pass on the produced book: scan reports need 0, apply skips it.
    let in2 = td.path().join("in2");
    fs::create_dir_all(&in2).unwrap();
    fs::copy(&produced, in2.join("ep05_done.epub")).unwrap();
    let out = run(td.path(), &["scan", "--module", "novel", "in2"]);
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    let info = scan_entry(&doc, "ep05_done.epub");
    assert_eq!(info["need"], 0);
    assert_eq!(info["err"], "");

    let out = run(
        td.path(),
        &[
            "apply",
            "--module",
            "novel",
            "--rotate-dir",
            "1",
            "--out-mode",
            "custom",
            "--out-dir",
            "out2",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            "in2",
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let done = done_event(&events);
    assert_eq!(done["done"], 0);
    assert_eq!(done["skipped"], 1);
    assert_eq!(done["failed"], 0);
    assert_eq!(fs::read_dir(td.path().join("out2")).unwrap().count(), 0);
}

#[test]
fn apply_inplace_requires_yes_and_overwrites_source_when_confirmed() {
    let m = manifest();
    let td = TempDir::new("inplace");
    let src = td.path().join("in");
    copy_epub_fixtures(&m, &src, &["ep01_basic_novel"]);
    let target = src.join("ep01_basic_novel.epub");
    let before = fs::read(&target).unwrap();

    let out = run(
        td.path(),
        &[
            "apply",
            "--module",
            "comic",
            "--out-mode",
            "inplace",
            "--no-ffmpeg",
            "--no-calibre",
            "in",
        ],
    );
    assert_eq!(
        out.code,
        Some(2),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    assert!(out.stderr.contains("--yes"), "stderr={}", out.stderr);
    assert_eq!(
        fs::read(&target).unwrap(),
        before,
        "source changed without --yes"
    );

    let out = run(
        td.path(),
        &[
            "apply",
            "--module",
            "comic",
            "--out-mode",
            "inplace",
            "--yes",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            "in",
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let done = done_event(&events);
    assert_eq!(done["done"], 1);
    assert_eq!(done["failed"], 0);
    assert_ne!(
        fs::read(&target).unwrap(),
        before,
        "source was not rewritten"
    );
    let names: Vec<String> = fs::read_dir(&src)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["ep01_basic_novel.epub".to_owned()]);

    // The rewritten source scans as 点对点 (and a second run skips it).
    let out = run(td.path(), &["scan", "--module", "comic", "in"]);
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(
        scan_entry(&doc, "ep01_basic_novel.epub")["verdict"],
        "点对点"
    );
    let out = run(
        td.path(),
        &[
            "apply",
            "--module",
            "comic",
            "--out-mode",
            "inplace",
            "--yes",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            "in",
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let done = done_event(&events);
    assert_eq!(done["done"], 0);
    assert_eq!(done["skipped"], 1);
}

#[test]
fn full_closed_loop_run_record() {
    let m = manifest();
    let td = TempDir::new("record");
    let comic_in = td.path().join("in_comic");
    copy_epub_fixtures(&m, &comic_in, &["ep04_mixed_rules", "ep10_comic_point"]);
    let novel_in = td.path().join("in_novel");
    copy_epub_fixtures(&m, &novel_in, &["ep05_case_percent"]);
    let bad_in = td.path().join("in_bad");
    copy_epub_fixtures(&m, &bad_in, &["ep13_truncated"]);

    let work_name = td
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let mut rec = String::new();
    let _ = writeln!(rec, "# mrz-cli 节点 25 完整运行记录\n");
    let _ = writeln!(
        rec,
        "> 由 `crates/mrz-cli/tests/cli.rs::full_closed_loop_run_record` 生成\
         （`MRZ_CLI_RECORD=reports/cli-node25-run.md`）。"
    );
    let _ = writeln!(
        rec,
        "> 临时工作目录 `%TEMP%\\{work_name}`（测试结束自动清理）；命令参数里的路径均相对该目录。\n"
    );

    let mut step = |title: &str, args: &[&str]| -> Run {
        let out = run(td.path(), args);
        let code_text = out
            .code
            .map(|c| c.to_string())
            .unwrap_or_else(|| "(no exit code)".to_owned());
        let _ = writeln!(rec, "## {title}\n");
        let _ = writeln!(
            rec,
            "```bash\n$ mrz-cli {}\n# exit code: {code_text}\n```\n",
            args.join(" ")
        );
        if out.stdout.trim().is_empty() {
            let _ = writeln!(rec, "stdout:（空）\n");
        } else {
            let _ = writeln!(rec, "```text\n{}```\n", out.stdout);
        }
        if !out.stderr.trim().is_empty() {
            let _ = writeln!(rec, "stderr:\n\n```text\n{}```\n", out.stderr);
        }
        out
    };

    let out = step("0. 自检（--selftest）", &["--selftest"]);
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );

    let out = step(
        "1. 扫描合成漫画书（scan --module comic，JSON）",
        &["scan", "--module", "comic", "in_comic"],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(doc["count"], 2);
    assert_eq!(doc["failed"], 0);
    assert_eq!(doc["ok"], true);

    let out = step(
        "2. 预演（preview，不写文件）",
        &[
            "preview",
            "--module",
            "comic",
            "--no-ffmpeg",
            "--no-calibre",
            "in_comic",
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    assert!(
        out.stdout.contains("完成：成功 1，跳过 1，失败 0"),
        "{}",
        out.stdout
    );
    assert!(!comic_in.join("ep04_mixed_rules_1920高.epub").exists());

    let out = step(
        "3. 处理并输出（apply --out-mode custom）",
        &[
            "apply",
            "--module",
            "comic",
            "--out-mode",
            "custom",
            "--out-dir",
            "out_comic",
            "--no-ffmpeg",
            "--no-calibre",
            "in_comic",
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    assert!(
        out.stdout.contains("完成：成功 1，跳过 1，失败 0"),
        "{}",
        out.stdout
    );
    let produced = td.path().join("out_comic/ep04_mixed_rules_1920高.epub");
    assert!(produced.is_file(), "missing {}", produced.display());

    let in2 = td.path().join("in_comic_done");
    fs::create_dir_all(&in2).unwrap();
    fs::copy(&produced, in2.join("ep04_done.epub")).unwrap();
    let out = step(
        "4. 复扫输出（scan → 点对点）",
        &["scan", "--module", "comic", "in_comic_done"],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(scan_entry(&doc, "ep04_done.epub")["verdict"], "点对点");

    let out = step(
        "5. 再次处理已点对点输出（apply → 跳过，不写文件）",
        &[
            "apply",
            "--module",
            "comic",
            "--out-mode",
            "custom",
            "--out-dir",
            "out_comic_done",
            "--no-ffmpeg",
            "--no-calibre",
            "in_comic_done",
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    assert!(
        out.stdout.contains("完成：成功 0，跳过 1，失败 0"),
        "{}",
        out.stdout
    );
    assert_eq!(
        fs::read_dir(td.path().join("out_comic_done"))
            .unwrap()
            .count(),
        0
    );

    let out = step(
        "6. 扫描合成轻小说（scan --module novel）",
        &["scan", "--module", "novel", "in_novel"],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(doc["count"], 1);
    assert_eq!(doc["failed"], 0);
    assert_eq!(scan_entry(&doc, "ep05_case_percent.epub")["need"], 2);

    let out = step(
        "7. 处理轻小说（apply --module novel --rotate-dir 1）",
        &[
            "apply",
            "--module",
            "novel",
            "--rotate-dir",
            "1",
            "--out-mode",
            "custom",
            "--out-dir",
            "out_novel",
            "--no-ffmpeg",
            "--no-calibre",
            "in_novel",
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    assert!(
        out.stdout.contains("完成：成功 1，跳过 0，失败 0"),
        "{}",
        out.stdout
    );
    let produced_novel = td.path().join("out_novel/ep05_case_percent_1920屏.epub");
    assert!(
        produced_novel.is_file(),
        "missing {}",
        produced_novel.display()
    );

    let in3 = td.path().join("in_novel_done");
    fs::create_dir_all(&in3).unwrap();
    fs::copy(&produced_novel, in3.join("ep05_done.epub")).unwrap();
    let out = step(
        "8. 复扫轻小说输出（need 应为 0）",
        &["scan", "--module", "novel", "in_novel_done"],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(scan_entry(&doc, "ep05_done.epub")["need"], 0);

    let out = step(
        "9. 再次处理轻小说输出（apply → 已适配跳过）",
        &[
            "apply",
            "--module",
            "novel",
            "--rotate-dir",
            "1",
            "--out-mode",
            "custom",
            "--out-dir",
            "out_novel_done",
            "--no-ffmpeg",
            "--no-calibre",
            "in_novel_done",
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    assert!(
        out.stdout.contains("完成：成功 0，跳过 1，失败 0"),
        "{}",
        out.stdout
    );

    let out = step(
        "10. 损坏包（scan → 退出码 1，错误写进 JSON）",
        &["scan", "--module", "comic", "in_bad"],
    );
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(doc["count"], 1);
    assert_eq!(doc["failed"], 1);
    assert_eq!(doc["ok"], false);
    assert_eq!(
        scan_entry(&doc, "ep13_truncated.epub")["err"].as_str(),
        Some("File is not a zip file")
    );

    let out = step(
        "11. 原地覆盖缺少 --yes（apply --out-mode inplace → 退出码 2）",
        &[
            "apply",
            "--module",
            "comic",
            "--out-mode",
            "inplace",
            "in_comic",
        ],
    );
    assert_eq!(
        out.code,
        Some(2),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );

    if let Ok(path) = std::env::var("MRZ_CLI_RECORD") {
        let path = PathBuf::from(path);
        let path = if path.is_relative() {
            repo_root().join(path)
        } else {
            path
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create record dir");
        }
        fs::write(&path, rec.as_bytes()).expect("write run record");
    }
}
