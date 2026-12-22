//! Node 23: config persistence / migration / custom devices vs Python baseline.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use mrz_core::catalog::{name_key, DynamicCatalog};
use mrz_core::config::Config;
use mrz_core::config_store::{
    apply_settings, config_path_in, load_config, save_config, set_custom_devices,
    update_config_file, ConfigState,
};
use serde_json::Value;

const BASELINE: &str = include_str!("../../../tools/oracle/baselines/config_migration.json");

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("mrz_node23_{}_{}_{}", std::process::id(), tag, n));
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

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join("configs")
}

fn expected_config(value: &Value) -> Config {
    serde_json::from_value(value.clone()).expect("expected cfg deserializes into Config")
}

fn unknown_pairs(value: &Value) -> Vec<(String, Value)> {
    value
        .as_array()
        .expect("unknown array")
        .iter()
        .map(|pair| {
            let arr = pair.as_array().expect("pair");
            (
                arr[0].as_str().expect("unknown key").to_owned(),
                arr[1].clone(),
            )
        })
        .collect()
}

fn assert_state_matches_baseline(state: &ConfigState, case: &Value, label: &str) {
    let want_cfg = expected_config(&case["cfg"]);
    assert_eq!(state.config, want_cfg, "{label}: cfg mismatch");
    assert_eq!(
        state.unknown,
        unknown_pairs(&case["unknown"]),
        "{label}: unknown keys mismatch"
    );
    // Saved JSON (known keys then unknown keys) matches Python's dict view,
    // adjusted for the v2.2 schema (legacy `ffmpeg` dropped, `workers` added).
    let saved_value: Value =
        serde_json::from_str(&state.to_json_string()).expect("saved JSON parses");
    let mut want_saved = case["saved"].clone();
    if let Some(obj) = want_saved.as_object_mut() {
        obj.remove("ffmpeg");
        obj.insert(
            "workers".to_owned(),
            serde_json::json!(mrz_core::config::DEFAULT_WORKERS),
        );
    }
    assert_eq!(saved_value, want_saved, "{label}: saved JSON mismatch");
    let saved_text = state.to_json_string();
    assert!(
        !saved_text.ends_with('\n'),
        "{label}: Python save_cfg has no trailing newline"
    );
    assert!(
        saved_text.trim_start().starts_with("{\n  \"mode\":"),
        "{label}: known keys must start in DEFAULT_CFG order"
    );
    // Dynamic catalog (custom devices merged + name_key sorted) matches.
    let catalog = DynamicCatalog::with_custom(&state.config.custom_devices);
    assert_eq!(
        catalog.to_baseline_value(),
        case["catalog"],
        "{label}: catalog mismatch"
    );
}

#[test]
fn load_cases_match_python_baseline() {
    let doc: Value = serde_json::from_str(BASELINE).expect("baseline JSON");
    let cases = doc["load_cases"].as_array().expect("load_cases");
    assert_eq!(cases.len(), 11);
    let dir = fixtures_dir();
    for case in cases {
        let file = case["file"].as_str().expect("file");
        let path = dir.join(file);
        assert!(path.is_file(), "missing fixture {}", path.display());
        let state = load_config(&path);
        assert_state_matches_baseline(&state, case, file);
    }
}

#[test]
fn apply_settings_cases_match_python_baseline() {
    let doc: Value = serde_json::from_str(BASELINE).expect("baseline JSON");
    let cases = doc["apply_cases"].as_array().expect("apply_cases");
    assert_eq!(cases.len(), 3);
    let dir = fixtures_dir();
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let base_file = case["base"].as_str().expect("base");
        let mut state = load_config(&dir.join(base_file));
        apply_settings(&mut state, &case["raw"]);
        // Apply cases reuse `saved` field? They store cfg/unknown/catalog only.
        let want_cfg = expected_config(&case["cfg"]);
        assert_eq!(state.config, want_cfg, "{name}: cfg mismatch");
        assert_eq!(
            state.unknown,
            unknown_pairs(&case["unknown"]),
            "{name}: unknown keys mismatch"
        );
        let catalog = DynamicCatalog::with_custom(&state.config.custom_devices);
        assert_eq!(
            catalog.to_baseline_value(),
            case["catalog"],
            "{name}: catalog mismatch"
        );
        if let Some(last) = case.get("expected_last_dir").and_then(Value::as_str) {
            assert_eq!(state.config.last_dir, last, "{name}: last_dir clobbered");
        }
    }
}

#[test]
fn custom_devices_merge_and_ordering_match_python() {
    let doc: Value = serde_json::from_str(BASELINE).expect("baseline JSON");
    let custom_case = doc["load_cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["file"].as_str() == Some("custom_merge.json"))
        .expect("custom_merge case");
    let state = load_config(&fixtures_dir().join("custom_merge.json"));
    // 文石 BOOX Poke 5 custom row was appended (the merged row name differs).
    let catalog = DynamicCatalog::with_custom(&state.config.custom_devices);
    let boox = catalog.models("文石 BOOX");
    assert!(boox.contains(&"Poke 5"));
    assert!(boox.contains(&"Poke 99"));
    // Invalid rows and non-list brands were skipped; replacement/insertion order
    // is checked against the Python baseline catalog.
    let zeta = catalog.models("测试品牌 Zeta");
    assert_eq!(zeta.len(), 3); // Zeta 10 (replaced row), Zeta 2, Zeta Empty
    assert!(!catalog.brand_names().contains(&"bad_brand_value"));
    assert!(catalog.brand_names().contains(&"empty_brand"));
    assert_eq!(
        catalog.to_baseline_value(),
        custom_case["catalog"],
        "custom catalog mismatch"
    );
    // Chinese / numeric brand names sorted with zh-CN name_key.
    let brands = catalog.brand_names();
    assert!(brands.contains(&"中文十号"));
    assert!(brands.contains(&"10品牌"));
    assert!(brands.contains(&"2品牌"));

    // Removed-brand config with custom devices keeps the custom brand rows.
    let removed = load_config(&fixtures_dir().join("removed_brand_custom.json"));
    let rcat = DynamicCatalog::with_custom(&removed.config.custom_devices);
    assert!(rcat.brand_names().contains(&"Alpha Reader"));
    assert_eq!(rcat.models("Alpha Reader"), vec!["Alpha 1", "Alpha 2"]);
    assert!(rcat.models("掌阅 iReader").contains(&"Custom Ocean"));
}

#[test]
fn name_key_bytes_and_sort_order_match_python() {
    let doc: Value = serde_json::from_str(BASELINE).expect("baseline JSON");
    let entries = doc["name_key_hex"].as_array().expect("name_key_hex");
    let mut names: Vec<&str> = Vec::with_capacity(entries.len());
    for entry in entries {
        let name = entry["name"].as_str().expect("name");
        let want = entry["key_hex"].as_str().expect("key_hex");
        let got = name_key(name);
        let got_hex: String = got.iter().map(|b| format!("{b:02x}")).collect();
        if want.starts_with("py:") {
            // Non-Windows fallback recorded by the oracle; not applicable here.
            continue;
        }
        assert_eq!(got_hex, want, "name_key bytes differ for {name:?}");
        names.push(name);
    }
    assert!(names.len() >= 100, "expected zh-CN name_key entries");
    names.sort_by_key(|n| name_key(n));
    let expected: Vec<&str> = doc["name_key_sorted"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .filter(|n| names.contains(n))
        .collect();
    assert_eq!(names, expected, "name_key sort order differs from Python");
}

#[test]
fn save_roundtrip_is_atomic_and_preserves_unknown_keys() {
    let td = TempDir::new("save");
    let state = load_config(&fixtures_dir().join("custom_merge.json"));
    let path = td.path().join("MangaResize").join("config.json");
    assert_eq!(
        config_path_in(td.path()),
        path,
        "config_path_in layout matches Python"
    );
    save_config(&path, &state).expect("save config");
    let text = fs::read_to_string(&path).expect("read saved");
    assert_eq!(text, state.to_json_string());
    assert!(!text.ends_with('\n'));
    let leftovers: Vec<String> = fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("mrz_tmp"))
        .collect();
    assert!(leftovers.is_empty(), "config temp leftovers: {leftovers:?}");

    // Reload: typed config, unknown keys and catalog survive.
    let reloaded = load_config(&path);
    assert_eq!(reloaded.config, state.config);
    assert_eq!(reloaded.unknown, state.unknown);

    // Overwriting an existing config file works and is atomic.
    fs::write(&path, b"{\"brand\":\"Amazon Kindle\"}").unwrap();
    save_config(&path, &state).expect("overwrite config");
    assert_eq!(fs::read_to_string(&path).unwrap(), state.to_json_string());

    // Failure path: target is a directory -> rename fails, temp is cleaned and
    // the directory is untouched.
    let target_dir = td.path().join("as_dir");
    fs::create_dir_all(&target_dir).unwrap();
    let err = save_config(&target_dir, &state).expect_err("rename over directory must fail");
    assert!(format!("{err}").contains("无法写入配置"));
    assert!(target_dir.is_dir());
    let leftovers: Vec<String> = fs::read_dir(td.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("mrz_tmp"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "temp not cleaned on failure: {leftovers:?}"
    );
}

#[test]
fn update_config_file_keeps_last_dir_and_unknown_keys() {
    let td = TempDir::new("update");
    let path = td.path().join("config.json");
    let mut initial = ConfigState::new();
    initial.config.last_dir = "D:/keep".to_owned();
    initial
        .unknown
        .push(("future_field".to_owned(), serde_json::json!({"k": 1})));
    save_config(&path, &initial).unwrap();

    let raw = serde_json::json!({
        "brand": "掌阅 iReader",
        "model": "Ocean 5",
        "width": "1700",
        "last_dir": "D:/stale",
        "another_unknown": true
    });
    let state = update_config_file(&path, &raw).expect("update config");
    assert_eq!(state.config.last_dir, "D:/keep");
    assert_eq!(state.config.width, 1700);
    assert_eq!(
        state.config.model,
        "Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo"
    );
    assert_eq!(
        state.unknown,
        vec![("future_field".to_owned(), serde_json::json!({"k": 1}))]
    );
    let on_disk = load_config(&path);
    assert_eq!(on_disk.config, state.config);
    assert_eq!(on_disk.unknown, state.unknown);
}

#[test]
fn set_custom_devices_rebuilds_catalog_and_normalizes() {
    let mut state = ConfigState::new();
    state.config.brand = "My Brand".to_owned();
    state.config.model = "Missing Model".to_owned();
    let mut custom = BTreeMap::new();
    custom.insert(
        "My Brand".to_owned(),
        serde_json::json!([
            ["Model B", 900, 1400, 7.0, 300, true, ""],
            ["Model A", 800, 1200, 6.0, 212, true, ""]
        ]),
    );
    set_custom_devices(&mut state, custom);
    assert_eq!(state.config.brand, "My Brand");
    // Both models sorted by name_key; the configured bogus model falls back to
    // the first sorted model of the brand.
    assert_eq!(state.config.model, "Model A");
    let catalog = DynamicCatalog::with_custom(&state.config.custom_devices);
    assert_eq!(catalog.models("My Brand"), vec!["Model A", "Model B"]);

    let td = TempDir::new("custom");
    let path = td.path().join("config.json");
    save_config(&path, &state).unwrap();
    let reloaded = load_config(&path);
    assert_eq!(reloaded.config.brand, "My Brand");
    assert_eq!(reloaded.config.model, "Model A");
    assert!(reloaded.config.custom_devices.contains_key("My Brand"));
}
