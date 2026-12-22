//! Configuration persistence, sanitisation and migration (node 23).
//!
//! Mirrors the shared Python config at `%APPDATA%\MangaResize\config.json`
//! (v2.2: `ffmpeg` key dropped, `workers` tier added; see `config.rs`).
//! (`manga_resize.py::config_path/load_cfg/save_cfg` and
//! `studio/backend.py::_sanitize_cfg/_as_int/_as_bool/...`):
//! - `load_config` reads JSON (corrupt / non-object / missing -> defaults),
//!   merges over the 24-key defaults, sanitises typed fields like
//!   `_sanitize_cfg(raw, DEFAULT_CFG)`, builds the dynamic catalog from the
//!   loaded `custom_devices` (`DynamicCatalog::with_custom`) and normalises the
//!   brand/model (legacy alias migration + fallback to `default_choice`);
//! - unknown keys are kept in `ConfigState::unknown` in file order and written
//!   back after the known keys (Python keeps them too via `dict.update`);
//! - `apply_settings` mirrors `StudioApi.save_settings`: `_sanitize_cfg(raw,
//!   base.current)` then normalise. `last_dir` is intentionally not in
//!   `_STR_KEYS`, so a stale raw `last_dir` never overwrites the current one;
//! - `save_config` writes atomically (sibling `.mrz_tmp` then rename) with the
//!   Python `json.dump(..., ensure_ascii=False, indent=2)` layout (no trailing
//!   newline). Unlike Python `save_cfg` (which swallows errors) failures are
//!   returned so callers can report them.
//!
//! Deliberate differences (documented in DECISIONS.md node 23):
//! - `Config.custom_devices` is a `BTreeMap`, so object key order inside
//!   `custom_devices` is sorted rather than insertion order; JSON semantics are
//!   identical.
//! - `apply_settings` rebuilds the catalog from the (possibly edited)
//!   `custom_devices`; Python Studio keeps the catalog built at startup.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::catalog::DynamicCatalog;
use crate::comic::FILTERS;
use crate::config::{Config, CONFIG_KEYS};

const STR_KEYS: &[&str] = &[
    "mode", "brand", "model", "filter", "out_mode", "out_dir", "calibre", "geom", "module",
];
const INT_KEYS: &[&str] = &[
    "width",
    "height",
    "quality",
    "rotate_dir",
    "nv_w",
    "nv_h",
    "nv_col",
    "nv_rot",
    "workers",
];
const BOOL_KEYS: &[&str] = &["scan_subdirs", "overwrite", "rotate_spread", "nv_rot_on"];

/// A loaded configuration plus unknown keys preserved from the file.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigState {
    pub config: Config,
    pub unknown: Vec<(String, Value)>,
}

impl Default for ConfigState {
    fn default() -> Self {
        Self::new()
    }
}

impl ConfigState {
    pub fn new() -> Self {
        Self {
            config: Config::default(),
            unknown: Vec::new(),
        }
    }

    /// Python `json.dump(cfg, f, ensure_ascii=False, indent=2)` layout:
    /// known keys in `DEFAULT_CFG` order, then unknown keys (no trailing newline).
    pub fn to_json_string(&self) -> String {
        struct Saved<'a> {
            config: &'a Config,
            unknown: &'a [(String, Value)],
        }
        impl Serialize for Saved<'_> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let known = serde_json::to_value(self.config).map_err(serde::ser::Error::custom)?;
                let obj = known
                    .as_object()
                    .ok_or_else(|| serde::ser::Error::custom("config is not an object"))?;
                let mut map = serializer.serialize_map(Some(
                    CONFIG_KEYS.len() + self.unknown.iter().filter(|(k, _)| !is_known(k)).count(),
                ))?;
                for key in CONFIG_KEYS {
                    let value = obj.get(*key).ok_or_else(|| {
                        serde::ser::Error::custom(format!("missing config key {key}"))
                    })?;
                    map.serialize_entry(key, value)?;
                }
                for (key, value) in self.unknown {
                    if !is_known(key) {
                        map.serialize_entry(key, value)?;
                    }
                }
                map.end()
            }
        }
        serde_json::to_string_pretty(&Saved {
            config: &self.config,
            unknown: &self.unknown,
        })
        .expect("ConfigState serialization cannot fail")
    }

    /// Python `dict(cfg)` view including unknown keys (for comparisons/tests).
    pub fn to_json_value(&self) -> Value {
        let mut map = serde_json::Map::new();
        if let Value::Object(known) = serde_json::to_value(&self.config).expect("config value") {
            for (k, v) in known {
                map.insert(k, v);
            }
        }
        for (k, v) in &self.unknown {
            if !is_known(k) {
                map.insert(k.clone(), v.clone());
            }
        }
        Value::Object(map)
    }
}

fn is_known(key: &str) -> bool {
    CONFIG_KEYS.contains(&key)
}

/// Python `config_path()` given an APPDATA base (`<base>/MangaResize/config.json`).
pub fn config_path_in(base: &Path) -> PathBuf {
    base.join("MangaResize").join("config.json")
}

/// Python `config_path()`: `%APPDATA%` (non-empty) or the user home directory.
pub fn config_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));
    config_path_in(&base)
}

/// Python `_as_int(v, default)` with `int(float(v))` semantics.
pub fn as_int(value: &Value, default: i64) -> i64 {
    match value {
        Value::Bool(b) => i64::from(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).unwrap_or(i64::MAX)
            } else {
                match n.as_f64() {
                    Some(f) if f.is_finite() => f as i64,
                    _ => default,
                }
            }
        }
        Value::String(s) => match s.trim().parse::<f64>() {
            Ok(f) if f.is_finite() => f as i64,
            _ => default,
        },
        _ => default,
    }
}

/// Python `_as_bool(v, default)`.
pub fn as_bool(value: &Value, default: bool) -> bool {
    match value {
        Value::Bool(b) => *b,
        Value::Null => default,
        Value::String(s) => matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn py_str(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

/// Python `studio.backend._sanitize_cfg(raw, base)`.
pub fn sanitize_cfg(raw: &Value, base: &Config) -> Config {
    let mut c = base.clone();
    let empty = serde_json::Map::new();
    let obj = raw.as_object().unwrap_or(&empty);

    for key in STR_KEYS {
        if let Some(v) = obj.get(*key) {
            let s = if v.is_null() {
                String::new()
            } else {
                py_str(v)
            };
            match *key {
                "mode" => c.mode = s,
                "brand" => c.brand = s,
                "model" => c.model = s,
                "filter" => c.filter = s,
                "out_mode" => c.out_mode = s,
                "out_dir" => c.out_dir = s,
                "calibre" => c.calibre = s,
                "geom" => c.geom = s,
                "module" => c.module = s,
                _ => {}
            }
        }
    }
    for key in BOOL_KEYS {
        if let Some(v) = obj.get(*key) {
            let fallback = match *key {
                "scan_subdirs" => base.scan_subdirs,
                "overwrite" => base.overwrite,
                "rotate_spread" => base.rotate_spread,
                "nv_rot_on" => base.nv_rot_on,
                _ => false,
            };
            let b = as_bool(v, fallback);
            match *key {
                "scan_subdirs" => c.scan_subdirs = b,
                "overwrite" => c.overwrite = b,
                "rotate_spread" => c.rotate_spread = b,
                "nv_rot_on" => c.nv_rot_on = b,
                _ => {}
            }
        }
    }
    for key in INT_KEYS {
        if let Some(v) = obj.get(*key) {
            let fallback = match *key {
                "width" => base.width,
                "height" => base.height,
                "quality" => base.quality,
                "rotate_dir" => base.rotate_dir,
                "nv_w" => base.nv_w,
                "nv_h" => base.nv_h,
                "nv_col" => base.nv_col,
                "nv_rot" => base.nv_rot,
                "workers" => base.workers,
                _ => 0,
            };
            let n = as_int(v, fallback);
            match *key {
                "width" => c.width = n,
                "height" => c.height = n,
                "quality" => c.quality = n,
                "rotate_dir" => c.rotate_dir = n,
                "nv_w" => c.nv_w = n,
                "nv_h" => c.nv_h = n,
                "nv_col" => c.nv_col = n,
                "nv_rot" => c.nv_rot = n,
                "workers" => c.workers = n,
                _ => {}
            }
        }
    }
    if !matches!(c.mode.as_str(), "auto" | "manual") {
        c.mode = "auto".to_owned();
    }
    if !matches!(c.module.as_str(), "comic" | "novel") {
        c.module = "comic".to_owned();
    }
    if !matches!(c.out_mode.as_str(), "same" | "custom" | "inplace") {
        c.out_mode = "same".to_owned();
    }
    if !FILTERS.contains(&c.filter.as_str()) {
        c.filter = "spline".to_owned();
    }
    c.quality = c.quality.clamp(1, 8);
    c.width = c.width.clamp(100, 20_000);
    c.height = c.height.clamp(100, 20_000);
    c.rotate_dir = if c.rotate_dir == 2 { 2 } else { 1 };
    c.nv_w = c.nv_w.clamp(200, 20_000);
    c.nv_h = c.nv_h.clamp(200, 20_000);
    c.nv_col = c.nv_col.clamp(100, 20_000);
    c.nv_rot = if c.nv_rot == 2 { 2 } else { 1 };
    c.workers = crate::config::normalize_workers(c.workers);
    // Python `_sanitize_cfg` never copies `custom_devices` from `raw`; the
    // base config's dict is kept (Studio settings apply keeps the catalog's
    // custom devices; custom-device editing goes through `set_custom_devices`).
    c.custom_devices = base.custom_devices.clone();
    c
}

/// Fetch the merged raw value for a known key from a JSON object (or a
/// default value when absent) -- keeps `load_config` aligned with Python's
/// `cfg = dict(DEFAULT_CFG); cfg.update(data)` before `_sanitize_cfg`.
fn merged_raw(obj: Option<&serde_json::Map<String, Value>>) -> Value {
    let defaults = serde_json::to_value(Config::default()).expect("default config value");
    let mut map = defaults.as_object().cloned().unwrap_or_default();
    if let Some(obj) = obj {
        for key in CONFIG_KEYS {
            if let Some(v) = obj.get(*key) {
                map.insert((*key).to_owned(), v.clone());
            }
        }
    }
    Value::Object(map)
}

/// Read a config file (missing / corrupt / non-object -> defaults).
///
/// Mirrors the Studio startup path: merge over defaults, sanitise known keys,
/// build the catalog from `custom_devices`, normalise brand/model; unknown
/// keys from the file are retained in `ConfigState::unknown` in file order.
pub fn load_config(path: &Path) -> ConfigState {
    let parsed: Option<Value> = fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());
    let obj = parsed.as_ref().and_then(Value::as_object);
    let raw = merged_raw(obj);
    // Python `load_cfg` merges the file over defaults (including
    // `custom_devices`); `_sanitize_cfg` then keeps the base's dict. Non-dict
    // custom_devices values fall back to an empty dict (Python `build_catalog`
    // treats falsy values like `None` as `{}`).
    let mut base = Config::default();
    if let Some(Value::Object(custom)) = obj.and_then(|o| o.get("custom_devices")) {
        base.custom_devices = custom.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    }
    let mut cfg = sanitize_cfg(&raw, &base);
    // `last_dir` is deliberately not in `_STR_KEYS`, so `_sanitize_cfg` keeps
    // the base value. Python `load_cfg` copies it from the file via
    // `cfg.update(data)` (Studio then keeps it as the new base); preserve it here.
    if let Some(v) = obj.and_then(|o| o.get("last_dir")) {
        cfg.last_dir = py_str(v);
    }
    let catalog = DynamicCatalog::with_custom(&cfg.custom_devices);
    catalog.normalize_device_cfg(&mut cfg);
    let unknown = obj
        .map(|o| {
            o.iter()
                // v2.2: legacy `ffmpeg` keys are dropped (neither typed nor preserved).
                .filter(|(k, _)| !is_known(k) && k.as_str() != "ffmpeg")
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default();
    ConfigState {
        config: cfg,
        unknown,
    }
}

/// Python `StudioApi.save_settings`: sanitise `raw` against the current config
/// (stale keys such as `last_dir` and `custom_devices` keep the current/base
/// value), rebuild the catalog from the resulting `custom_devices` and
/// normalise brand/model. Unknown keys from the base state are preserved;
/// unknown keys only present in `raw` are ignored.
pub fn apply_settings(state: &mut ConfigState, raw: &Value) {
    let mut cfg = sanitize_cfg(raw, &state.config);
    let catalog = DynamicCatalog::with_custom(&cfg.custom_devices);
    catalog.normalize_device_cfg(&mut cfg);
    state.config = cfg;
}

/// Custom-device management (classic UI dialog flow): replace the stored
/// `custom_devices`, rebuild the catalog (merge + `name_key` sort) and
/// normalise the current brand/model.
pub fn set_custom_devices(
    state: &mut ConfigState,
    custom: std::collections::BTreeMap<String, Value>,
) {
    state.config.custom_devices = custom;
    let catalog = DynamicCatalog::with_custom(&state.config.custom_devices);
    catalog.normalize_device_cfg(&mut state.config);
}

#[derive(Debug)]
pub enum ConfigError {
    Io { path: PathBuf, source: io::Error },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Io { path, source } => {
                write!(f, "无法写入配置「{}」：{}", path.display(), source)
            }
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ConfigError::Io { source, .. } => Some(source),
        }
    }
}

static CONFIG_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Write the config atomically: sibling `.mrz_tmp`, then rename over `path`.
/// Parent directories are created first. On any failure the temp file is
/// removed and the previous config file is left untouched.
pub fn save_config(path: &Path, state: &ConfigState) -> Result<(), ConfigError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
                path: path.to_path_buf(),
                source,
            })?;
        }
    }
    let n = CONFIG_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config.json".to_owned());
    let tmp = path.with_file_name(format!(
        ".{}.{}.{}.mrz_tmp",
        file_name,
        std::process::id(),
        n
    ));
    let text = state.to_json_string();
    if let Err(source) = fs::write(&tmp, text.as_bytes()) {
        let _ = fs::remove_file(&tmp);
        return Err(ConfigError::Io {
            path: path.to_path_buf(),
            source,
        });
    }
    if let Err(source) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(ConfigError::Io {
            path: path.to_path_buf(),
            source,
        });
    }
    Ok(())
}

/// Convenience: load, apply raw settings and save (the Studio settings flow).
pub fn update_config_file(path: &Path, raw: &Value) -> Result<ConfigState, ConfigError> {
    let mut state = load_config(path);
    apply_settings(&mut state, raw);
    save_config(path, &state)?;
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_path_matches_python_layout() {
        let p = config_path_in(Path::new("D:/AppData"));
        assert_eq!(
            p,
            PathBuf::from("D:/AppData")
                .join("MangaResize")
                .join("config.json")
        );
    }

    #[test]
    fn sanitize_matches_python_types_and_clamps() {
        let raw = serde_json::json!({
            "mode": "bogus",
            "module": "nope",
            "out_mode": "weird",
            "filter": "bogus",
            "quality": "99",
            "width": "50",
            "height": 99999,
            "rotate_dir": 7,
            "nv_w": 100,
            "nv_h": 99999,
            "nv_col": " 1300.9 ",
            "nv_rot": 1,
            "scan_subdirs": "false",
            "overwrite": "yes",
            "rotate_spread": 0,
            "nv_rot_on": null,
            "brand": null,
            "last_dir": "D:/stale",
        });
        let base = Config::default();
        let c = sanitize_cfg(&raw, &base);
        assert_eq!(c.mode, "auto");
        assert_eq!(c.module, "comic");
        assert_eq!(c.out_mode, "same");
        assert_eq!(c.filter, "spline");
        assert_eq!(c.quality, 8);
        assert_eq!(c.width, 100);
        assert_eq!(c.height, 20_000);
        assert_eq!(c.rotate_dir, 1);
        assert_eq!(c.nv_w, 200);
        assert_eq!(c.nv_h, 20_000);
        assert_eq!(c.nv_col, 1300);
        assert_eq!(c.nv_rot, 1);
        assert!(!c.scan_subdirs);
        assert!(c.overwrite);
        assert!(!c.rotate_spread);
        assert!(c.nv_rot_on);
        assert_eq!(c.brand, "");
        // last_dir is not in _STR_KEYS: base value survives stale raw input
        assert_eq!(c.last_dir, base.last_dir);
    }
}
