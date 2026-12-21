//! Node 22: `mrz-cli drive` headless engine driver smoke tests.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("mrz_cli_{}_{}_{}", std::process::id(), tag, n));
        let _ = fs::remove_dir_all(&p);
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

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_mrz-cli")
}

fn copy_fixture(rel: &str, dir: &Path, name: &str) {
    fs::copy(repo_root().join(rel), dir.join(name)).unwrap();
}

#[test]
fn drive_json_apply_produces_events_and_outputs() {
    let td = TempDir::new("json");
    let src = td.path().join("src");
    fs::create_dir_all(&src).unwrap();
    copy_fixture("fixtures/epubs/ep04_mixed_rules.epub", &src, "a.epub");
    copy_fixture("fixtures/epubs/ep10_comic_point.epub", &src, "b.epub");
    let out = td.path().join("out");
    let output = Command::new(bin())
        .args([
            "drive",
            "--module",
            "comic",
            "--json",
            "--apply",
            "--out-mode",
            "custom",
            "--out-dir",
            out.to_str().unwrap(),
            "--no-ffmpeg",
            "--no-calibre",
        ])
        .arg(&src)
        .output()
        .expect("run mrz-cli");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "exit={:?} stdout={stdout} stderr={stderr}",
        output.status.code()
    );
    let events: Vec<Value> = stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("bad JSON line {l}: {e}")))
        .collect();
    let types: Vec<&str> = events
        .iter()
        .map(|e| e["type"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(types.first(), Some(&"log"));
    assert!(types.contains(&"files"));
    assert!(types.contains(&"scan_start"));
    assert!(types.contains(&"scan"));
    assert!(types.contains(&"progress"));
    assert!(types.contains(&"scan_done"));
    assert!(types.contains(&"done"));
    let done = events
        .iter()
        .rev()
        .find(|e| e["type"] == "done")
        .expect("done event");
    assert_eq!(done["done"], 1);
    assert_eq!(done["skipped"], 1);
    assert_eq!(done["failed"], 0);
    assert_eq!(done["stopped"], false);
    assert!(out.join("a_1920高.epub").is_file());
    assert!(!out.join("b_1920高.epub").exists());
}

#[test]
fn drive_human_preflight_writes_nothing() {
    let td = TempDir::new("preflight");
    let src = td.path().join("src");
    fs::create_dir_all(&src).unwrap();
    copy_fixture("fixtures/epubs/ep04_mixed_rules.epub", &src, "a.epub");
    copy_fixture("fixtures/epubs/ep10_comic_point.epub", &src, "b.epub");
    let before: Vec<_> = fs::read_dir(&src).unwrap().collect();
    let output = Command::new(bin())
        .args(["drive", "--module", "comic", "--no-ffmpeg", "--no-calibre"])
        .arg(&src)
        .output()
        .expect("run mrz-cli");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "exit={:?} stdout={stdout} stderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("── 预演扫描 ──  目标：等比撑满 1440×1920（不改动任何文件）"));
    assert!(stdout.contains("需处理（4 张，中位高 1000）"));
    assert!(stdout.contains("完成：成功 1，跳过 1，失败 0"));
    let after: Vec<_> = fs::read_dir(&src).unwrap().collect();
    assert_eq!(before.len(), after.len(), "preflight must not write files");
}

#[test]
fn drive_novel_apply_and_column_validation() {
    let td = TempDir::new("novel");
    let src = td.path().join("src");
    fs::create_dir_all(&src).unwrap();
    copy_fixture("fixtures/epubs/ep01_basic_novel.epub", &src, "n.epub");
    let output = Command::new(bin())
        .args([
            "drive",
            "--module",
            "novel",
            "--apply",
            "--no-ffmpeg",
            "--no-calibre",
        ])
        .arg(&src)
        .output()
        .expect("run mrz-cli");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "exit={:?} stdout={stdout} stderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("轻小说：屏幕 1440×1920，版心 1300，跨页逆时针 90°"));
    assert!(stdout.contains("完成：成功 1，跳过 0，失败 0"));
    assert!(src.join("n_1920屏.epub").is_file());

    // column > screen width -> start error, exit code 1.
    let bad = Command::new(bin())
        .args([
            "drive",
            "--module",
            "novel",
            "--screen",
            "1000x1400",
            "--column",
            "1300",
            "--no-ffmpeg",
            "--no-calibre",
        ])
        .arg(&src)
        .output()
        .expect("run mrz-cli");
    assert_eq!(bad.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(stderr.contains("版心宽不能大于屏幕宽。"), "stderr={stderr}");
}

#[test]
fn drive_invalid_arguments_exit_2() {
    let output = Command::new(bin())
        .args(["drive", "--module", "comic"])
        .output()
        .expect("run mrz-cli");
    assert_eq!(output.status.code(), Some(2));
    let output = Command::new(bin())
        .args(["drive", "--nope", "x"])
        .output()
        .expect("run mrz-cli");
    assert_eq!(output.status.code(), Some(2));
}
