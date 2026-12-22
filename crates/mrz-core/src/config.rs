//! Application configuration model.
//!
//! Both Python UIs (classic `manga_resize.py` and Studio `studio/backend.py`)
//! read/write the same `%APPDATA%\MangaResize\config.json`; on 2026-12-17 both
//! `DEFAULT_CFG` dicts had the exact same 24 keys, order, and default values.
//!
//! v2.2 deliberate divergence from the Python schema (documented in
//! DECISIONS.md): `ffmpeg` was removed (images always use the built-in
//! encoder) and `workers` was added (thread tiers 1/2/4/8/16, default 8).
//! Legacy `ffmpeg` keys in existing config files are dropped on load; the
//! other 23 Python keys keep their order and defaults.
//!
//! Path handling / reading / atomic saving of the real config belong to node 23;
//! this node only defines the model and its defaults.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// All known config keys, in Python `DEFAULT_CFG` insertion order.
pub const CONFIG_KEYS: &[&str] = &[
    "mode",
    "brand",
    "model",
    "width",
    "height",
    "filter",
    "quality",
    "out_mode",
    "out_dir",
    "scan_subdirs",
    "overwrite",
    "rotate_spread",
    "rotate_dir",
    "calibre",
    "last_dir",
    "geom",
    "custom_devices",
    "module",
    "nv_w",
    "nv_h",
    "nv_col",
    "nv_rot_on",
    "nv_rot",
    "workers",
];

/// Selectable worker-thread tiers (GUI segmented control / CLI `--workers`).
pub const WORKER_TIERS: [i64; 5] = [1, 2, 4, 8, 16];
/// Default worker count (same as the Python / pre-v2.2 `min(8, cpu)` cap).
pub const DEFAULT_WORKERS: i64 = 8;

/// Snap a worker value to one of [`WORKER_TIERS`]; anything else -> default.
pub fn normalize_workers(v: i64) -> i64 {
    if WORKER_TIERS.contains(&v) {
        v
    } else {
        DEFAULT_WORKERS
    }
}

/// Worker count as the engine's `usize`.
pub fn worker_count(v: i64) -> usize {
    normalize_workers(v) as usize
}

/// Typed model of the 24 known configuration keys (23 shared + `workers`).
///
/// `custom_devices` is kept as raw JSON values for now (`{brand: [[model,w,h,inch,ppi,certain,note], ...]}`);
/// the classic UI stores 6-field rows and Studio stores 7-field rows, so node 23
/// will decide how to normalise/merge them. Unknown keys are ignored on
/// deserialization until node 23 adds preservation rules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub mode: String,
    pub brand: String,
    pub model: String,
    pub width: i64,
    pub height: i64,
    pub filter: String,
    pub quality: i64,
    pub out_mode: String,
    pub out_dir: String,
    pub scan_subdirs: bool,
    pub overwrite: bool,
    pub rotate_spread: bool,
    pub rotate_dir: i64,
    pub calibre: String,
    pub last_dir: String,
    pub geom: String,
    pub custom_devices: BTreeMap<String, Value>,
    pub module: String,
    pub nv_w: i64,
    pub nv_h: i64,
    pub nv_col: i64,
    pub nv_rot_on: bool,
    pub nv_rot: i64,
    pub workers: i64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: "auto".to_owned(),
            brand: "掌阅 iReader".to_owned(),
            model: "Ocean 3 Plus".to_owned(),
            width: 1440,
            height: 1920,
            filter: "spline".to_owned(),
            quality: 2,
            out_mode: "same".to_owned(),
            out_dir: String::new(),
            scan_subdirs: true,
            overwrite: false,
            rotate_spread: false,
            rotate_dir: 1,
            calibre: String::new(),
            last_dir: String::new(),
            geom: String::new(),
            custom_devices: BTreeMap::new(),
            module: "comic".to_owned(),
            nv_w: 1440,
            nv_h: 1920,
            nv_col: 1300,
            nv_rot_on: true,
            nv_rot: 2,
            workers: DEFAULT_WORKERS,
        }
    }
}

impl Config {
    /// Serialize as pretty JSON with a trailing newline, matching the Python
    /// `json.dump(..., ensure_ascii=False, indent=2)` layout used for baselines.
    pub fn to_baseline_json(&self) -> String {
        let mut text =
            serde_json::to_string_pretty(self).expect("Config serialization cannot fail");
        text.push('\n');
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASELINE_CLASSIC: &str =
        include_str!("../../../tools/oracle/baselines/config_classic.json");
    const BASELINE_STUDIO: &str =
        include_str!("../../../tools/oracle/baselines/config_studio.json");
    const REPORT: &str =
        include_str!("../../../tools/oracle/baselines/config_defaults_report.json");

    /// Python baseline value adjusted for the v2.2 schema: drop `ffmpeg`,
    /// append `workers` (default 8).
    fn rust_expected_from_python(text: &str) -> Value {
        let mut v: Value = serde_json::from_str(text).expect("baseline parses");
        let obj = v.as_object_mut().expect("object");
        obj.remove("ffmpeg");
        obj.insert("workers".to_owned(), serde_json::json!(DEFAULT_WORKERS));
        v
    }

    #[test]
    fn default_matches_python_baselines_except_workers_and_ffmpeg() {
        let ours: Value =
            serde_json::from_str(&Config::default().to_baseline_json()).expect("our JSON");
        assert_eq!(
            ours,
            rust_expected_from_python(BASELINE_CLASSIC),
            "classic DEFAULT_CFG baseline drifted (other than v2.2 workers/ffmpeg)"
        );
        assert_eq!(
            ours,
            rust_expected_from_python(BASELINE_STUDIO),
            "Studio DEFAULT_CFG baseline drifted (other than v2.2 workers/ffmpeg)"
        );
    }

    #[test]
    fn default_roundtrips_through_json() {
        let parsed: Config = serde_json::from_str(BASELINE_CLASSIC).expect("baseline parses");
        assert_eq!(parsed, Config::default());
    }

    #[test]
    fn keys_match_python_report() {
        let report: Value = serde_json::from_str(REPORT).expect("report parses");
        let classic_keys: Vec<&str> = report["classic_keys"]
            .as_array()
            .expect("classic_keys array")
            .iter()
            .map(|v| v.as_str().expect("string key"))
            .collect();
        let studio_keys: Vec<&str> = report["studio_keys"]
            .as_array()
            .expect("studio_keys array")
            .iter()
            .map(|v| v.as_str().expect("string key"))
            .collect();
        // v2.2: the 24 shared keys minus `ffmpeg` plus `workers` (appended).
        let mut expected: Vec<&str> = classic_keys
            .iter()
            .copied()
            .filter(|k| *k != "ffmpeg")
            .collect();
        expected.push("workers");
        assert_eq!(CONFIG_KEYS, expected.as_slice());
        let mut expected_studio: Vec<&str> = studio_keys
            .iter()
            .copied()
            .filter(|k| *k != "ffmpeg")
            .collect();
        expected_studio.push("workers");
        assert_eq!(CONFIG_KEYS, expected_studio.as_slice());
        assert_eq!(CONFIG_KEYS.len(), 24);
        assert_eq!(report["classic_only"], serde_json::json!([]));
        assert_eq!(report["studio_only"], serde_json::json!([]));
        assert_eq!(report["same_order"], serde_json::json!(true));
        assert_eq!(report["equal"], serde_json::json!(true));
    }

    #[test]
    fn worker_tiers_and_normalization() {
        assert_eq!(WORKER_TIERS, [1, 2, 4, 8, 16]);
        assert_eq!(DEFAULT_WORKERS, 8);
        for t in WORKER_TIERS {
            assert_eq!(normalize_workers(t), t);
            assert_eq!(worker_count(t), t as usize);
        }
        for bad in [0, 3, 5, 6, 7, 12, 32, -4, 999] {
            assert_eq!(normalize_workers(bad), DEFAULT_WORKERS, "bad={bad}");
        }
    }
}
