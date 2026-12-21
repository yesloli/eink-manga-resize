//! Reader catalog and device-config helpers.
//!
//! Data comes from `catalog_data.rs`, generated from `MangaResize/readers_db.py`
//! by `tools/gen_catalog.py` (10 brands / 94 merged devices / 74 legacy aliases
//! as of the 2026-12-17 snapshot). Ordering and alias tables are taken verbatim
//! from Python so Rust and Python iterate in the same order.
//!
//! Mirrored Python functions:
//! - `readers_db.canonical_model(brand, model)`
//! - `readers_db.default_choice(catalog)`
//! - `studio.backend.normalize_device_cfg(cfg, catalog)`
//!
//! Node 23 adds the dynamic catalog (`DynamicCatalog::with_custom`) matching
//! Python `studio.backend.build_catalog(custom)` (custom devices merged and
//! all brands/models sorted by the Windows zh-CN `name_key`), plus the
//! `name_key` implementation itself (`LCMapStringEx`, flags
//! `LCMAP_SORTKEY | SORT_DIGITSASNUMBERS | LINGUISTIC_IGNORECASE`).

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

use crate::catalog_data;
use crate::config::Config;

pub use crate::catalog_data::{PREFERRED_BRAND, PREFERRED_MODEL};

/// Windows `LCMAP_SORTKEY | SORT_DIGITSASNUMBERS | LINGUISTIC_IGNORECASE`
/// (Python `readers_db._SORT_FLAGS`).
const SORT_FLAGS: u32 = 0x0000_0400 | 0x0000_0008 | 0x0000_0010;

/// Python `readers_db.name_key`: zh-CN sort key bytes on Windows (system
/// `LCMapStringEx`), otherwise a lower-cased byte key (fallback, the Rust
/// rewrite targets Windows).
pub fn name_key(name: &str) -> Vec<u8> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        #[link(name = "kernel32")]
        extern "system" {
            fn LCMapStringEx(
                lp_locale_name: *const u16,
                dw_map_flags: u32,
                lp_src_str: *const u16,
                cch_src: i32,
                lp_dest_str: *mut c_void,
                cch_dest: i32,
                lp_version_information: *mut c_void,
                lp_reserved: *mut c_void,
                lp_sort_handle: *mut c_void,
            ) -> i32;
        }
        let locale: Vec<u16> = "zh-CN\0".encode_utf16().collect();
        let src: Vec<u16> = name.encode_utf16().collect();
        // Python passes `len(name)` (UTF-16 units for a c_wchar_p); for BMP
        // text this equals `src.len()`.
        let cch = src.len() as i32;
        unsafe {
            let need = LCMapStringEx(
                locale.as_ptr(),
                SORT_FLAGS,
                src.as_ptr(),
                cch,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if need > 0 {
                let mut buf = vec![0u8; need as usize];
                let got = LCMapStringEx(
                    locale.as_ptr(),
                    SORT_FLAGS,
                    src.as_ptr(),
                    cch,
                    buf.as_mut_ptr().cast::<c_void>(),
                    need,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                if got > 0 {
                    return buf;
                }
            }
        }
    }
    name.to_lowercase().into_bytes()
}

/// One device row in the dynamic catalogue (owned; built-in rows converted
/// from `catalog_data`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DynamicDevice {
    pub model: String,
    pub w: i64,
    pub h: i64,
    pub inch: f64,
    pub ppi: i64,
    pub certain: bool,
    pub note: String,
}

/// Python `studio.backend.build_catalog(custom)` result: brands and devices
/// already sorted by [`name_key`].
#[derive(Debug, Clone, PartialEq)]
pub struct DynamicCatalog {
    pub brands: Vec<(String, Vec<DynamicDevice>)>,
}

fn py_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        Value::String(s) => s.clone(),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                n.to_string()
            }
        }
        other => other.to_string(),
    }
}

fn py_int(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                Some(u as i64)
            } else {
                n.as_f64().filter(|f| f.is_finite()).map(|f| f as i64)
            }
        }
        Value::String(s) => {
            let t = s.trim();
            let f: f64 = t.parse().ok()?;
            if f.is_finite() {
                Some(f as i64)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Coerce one raw custom device row exactly like Python `build_catalog`
/// (`[str(d[0]), int(d[1]), int(d[2]), float(d[3]) if d[3] else 0.0, ...]`;
/// invalid rows are skipped).
fn custom_row(d: &Value) -> Option<DynamicDevice> {
    let arr = d.as_array()?;
    if arr.len() < 3 {
        return None;
    }
    let model = py_str(&arr[0]);
    let w = py_int(&arr[1])?;
    let h = py_int(&arr[2])?;
    let inch = if arr.len() > 3 && py_truthy(&arr[3]) {
        match &arr[3] {
            Value::Number(n) => n.as_f64()?,
            Value::Bool(b) => f64::from(u8::from(*b)),
            Value::String(s) => s.trim().parse::<f64>().ok()?,
            _ => return None,
        }
    } else {
        0.0
    };
    let ppi = if arr.len() > 4 && py_truthy(&arr[4]) {
        py_int(&arr[4])?
    } else {
        0
    };
    let certain = if arr.len() > 5 {
        py_truthy(&arr[5])
    } else {
        true
    };
    let note = if arr.len() > 6 && py_truthy(&arr[6]) {
        py_str(&arr[6])
    } else {
        String::new()
    };
    Some(DynamicDevice {
        model,
        w,
        h,
        inch,
        ppi,
        certain,
        note,
    })
}

impl DynamicCatalog {
    /// Built-in catalog converted to owned rows (already sorted in Python order).
    pub fn builtin() -> Self {
        let brands = catalog_data::BRANDS
            .iter()
            .map(|(brand, devices)| {
                let rows = devices
                    .iter()
                    .map(|d| DynamicDevice {
                        model: d.model.to_owned(),
                        w: i64::from(d.w),
                        h: i64::from(d.h),
                        inch: d.inch,
                        ppi: i64::from(d.ppi),
                        certain: d.certain,
                        note: d.note.to_owned(),
                    })
                    .collect();
                ((*brand).to_owned(), rows)
            })
            .collect();
        Self { brands }
    }

    /// Python `studio.backend.build_catalog(custom)`:
    /// - non-list brand values are ignored;
    /// - rows are coerced by [`custom_row`] (invalid rows skipped);
    /// - a row whose model already exists in the brand replaces that row in
    ///   place (first match), otherwise it is appended;
    /// - brands and device rows are stably sorted by [`name_key`].
    pub fn with_custom(custom: &BTreeMap<String, Value>) -> Self {
        let mut cat = Self::builtin();
        for (brand, devs) in custom {
            let Some(list) = devs.as_array() else {
                continue;
            };
            if !cat.brands.iter().any(|(b, _)| b == brand) {
                cat.brands.push((brand.clone(), Vec::new()));
            }
            let slot = cat
                .brands
                .iter_mut()
                .find(|(b, _)| b == brand)
                .expect("brand inserted above");
            let mut names: Vec<String> = slot.1.iter().map(|d| d.model.clone()).collect();
            for raw in list {
                let Some(item) = custom_row(raw) else {
                    continue;
                };
                if let Some(pos) = names.iter().position(|n| n == &item.model) {
                    slot.1[pos] = item;
                } else {
                    names.push(item.model.clone());
                    slot.1.push(item);
                }
            }
        }
        cat.brands.sort_by_key(|b| name_key(&b.0));
        for (_, devs) in &mut cat.brands {
            devs.sort_by_key(|d| name_key(&d.model));
        }
        cat
    }

    pub fn brand_names(&self) -> Vec<&str> {
        self.brands.iter().map(|(b, _)| b.as_str()).collect()
    }

    pub fn devices(&self, brand: &str) -> Option<&[DynamicDevice]> {
        self.brands
            .iter()
            .find(|(b, _)| b == brand)
            .map(|(_, d)| d.as_slice())
    }

    pub fn models(&self, brand: &str) -> Vec<&str> {
        self.devices(brand)
            .map(|devs| devs.iter().map(|d| d.model.as_str()).collect())
            .unwrap_or_default()
    }

    /// Python `readers_db.canonical_model` (aliases are the built-in legacy
    /// table; unknown names pass through unchanged).
    pub fn canonical_model(&self, brand: &str, model: &str) -> String {
        if model.is_empty() {
            return String::new();
        }
        for (b, old, new) in catalog_data::ALIASES {
            if *b == brand && *old == model {
                return (*new).to_owned();
            }
        }
        model.to_owned()
    }

    /// Python `readers_db.default_choice`.
    pub fn default_choice(&self) -> (String, String) {
        let brand = if self.devices(PREFERRED_BRAND).is_some() {
            PREFERRED_BRAND.to_owned()
        } else {
            self.brands
                .first()
                .map(|(b, _)| b.clone())
                .unwrap_or_default()
        };
        let names: Vec<&str> = self.models(&brand);
        let mut model = self.canonical_model(&brand, PREFERRED_MODEL);
        if !names.iter().any(|n| *n == model) {
            model = names.first().map(|s| (*s).to_owned()).unwrap_or_default();
        }
        (brand, model)
    }

    /// Python `studio.backend.normalize_device_cfg(cfg, catalog)`.
    pub fn normalize_device_cfg(&self, cfg: &mut Config) {
        if self.brands.is_empty() {
            return;
        }
        let brand = cfg.brand.clone();
        if self.devices(&brand).is_none() {
            let (b, m) = self.default_choice();
            cfg.brand = b;
            cfg.model = m;
            return;
        }
        let mut model = self.canonical_model(&brand, &cfg.model);
        let names = self.models(&brand);
        if !names.is_empty() && !names.iter().any(|n| *n == model) {
            model = names[0].to_owned();
        }
        cfg.model = model;
    }

    /// Ordered structure recorded in the node-23 oracle baseline:
    /// `[{"brand": ..., "devices": [[model,w,h,inch,ppi,certain,note], ...]}]`.
    pub fn to_baseline_value(&self) -> Value {
        Value::Array(
            self.brands
                .iter()
                .map(|(brand, devs)| {
                    let rows = devs
                        .iter()
                        .map(|d| {
                            serde_json::json!([d.model, d.w, d.h, d.inch, d.ppi, d.certain, d.note])
                        })
                        .collect::<Vec<_>>();
                    serde_json::json!({"brand": brand, "devices": rows})
                })
                .collect(),
        )
    }
}

/// One merged reader model (vertical resolution `w` x `h`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Device {
    pub model: &'static str,
    pub w: u32,
    pub h: u32,
    pub inch: f64,
    pub ppi: u32,
    pub certain: bool,
    pub note: &'static str,
}

/// Built-in catalog view.
#[derive(Debug, Clone, Copy, Default)]
pub struct Catalog;

impl Catalog {
    pub fn builtin() -> Self {
        Self
    }

    pub fn brand_names(&self) -> Vec<&'static str> {
        catalog_data::BRANDS.iter().map(|(b, _)| *b).collect()
    }

    pub fn devices(&self, brand: &str) -> Option<&'static [Device]> {
        catalog_data::BRANDS
            .iter()
            .find(|(b, _)| *b == brand)
            .map(|(_, devs)| *devs)
    }

    pub fn models(&self, brand: &str) -> Vec<&'static str> {
        match self.devices(brand) {
            Some(devs) => devs.iter().map(|d| d.model).collect(),
            None => Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        catalog_data::BRANDS.is_empty()
    }

    /// Python `readers_db.canonical_model`: map a legacy model name to its
    /// merged catalogue row; unknown names are returned unchanged.
    pub fn canonical_model(&self, brand: &str, model: &str) -> String {
        if model.is_empty() {
            return String::new();
        }
        for (b, old, new) in catalog_data::ALIASES {
            if *b == brand && *old == model {
                return (*new).to_owned();
            }
        }
        model.to_owned()
    }

    /// Python `readers_db.default_choice`: preferred brand/model, falling back
    /// to the first available brand/model.
    pub fn default_choice(&self) -> (String, String) {
        let brand = if self.devices(PREFERRED_BRAND).is_some() {
            PREFERRED_BRAND
        } else {
            catalog_data::BRANDS.first().map(|(b, _)| *b).unwrap_or("")
        };
        let models = self.models(brand);
        let mut model = self.canonical_model(brand, PREFERRED_MODEL);
        if !models.iter().any(|m| *m == model) {
            model = models.first().map(|s| (*s).to_owned()).unwrap_or_default();
        }
        (brand.to_owned(), model)
    }

    /// Python `studio.backend.normalize_device_cfg`: if the configured brand is
    /// gone, fall back to default_choice(); otherwise canonicalise the model and
    /// fall back to the first model of that brand when needed.
    pub fn normalize_device_cfg(&self, cfg: &mut Config) {
        if self.is_empty() {
            return;
        }
        let brand = cfg.brand.clone();
        if self.devices(&brand).is_none() {
            let (b, m) = self.default_choice();
            cfg.brand = b;
            cfg.model = m;
            return;
        }
        let mut model = self.canonical_model(&brand, &cfg.model);
        let models = self.models(&brand);
        if !models.is_empty() && !models.iter().any(|m| *m == model) {
            model = models[0].to_owned();
        }
        cfg.model = model;
    }

    /// Canonical baseline JSON (identical bytes to `tools/oracle/baselines/catalog.json`).
    pub fn to_baseline_json(&self) -> String {
        #[derive(Serialize)]
        struct BrandBaseline<'a> {
            name: &'a str,
            devices: &'a [Device],
        }
        #[derive(Serialize)]
        struct AliasBaseline<'a> {
            brand: &'a str,
            old: &'a str,
            new: &'a str,
        }
        #[derive(Serialize)]
        struct PreferredBaseline<'a> {
            brand: &'a str,
            model: &'a str,
        }
        #[derive(Serialize)]
        struct CatalogBaseline<'a> {
            brands: Vec<BrandBaseline<'a>>,
            aliases: Vec<AliasBaseline<'a>>,
            preferred: PreferredBaseline<'a>,
        }

        let baseline = CatalogBaseline {
            brands: catalog_data::BRANDS
                .iter()
                .map(|&(name, devices)| BrandBaseline { name, devices })
                .collect(),
            aliases: catalog_data::ALIASES
                .iter()
                .map(|&(brand, old, new)| AliasBaseline { brand, old, new })
                .collect(),
            preferred: PreferredBaseline {
                brand: PREFERRED_BRAND,
                model: PREFERRED_MODEL,
            },
        };
        let mut text =
            serde_json::to_string_pretty(&baseline).expect("catalog serialization cannot fail");
        text.push('\n');
        text
    }
}

/// Free-function form mirroring `readers_db.canonical_model` (built-in catalog).
pub fn canonical_model(brand: &str, model: &str) -> String {
    Catalog::builtin().canonical_model(brand, model)
}

/// Free-function form mirroring `readers_db.default_choice(catalog)`.
pub fn default_choice(catalog: &Catalog) -> (String, String) {
    catalog.default_choice()
}

/// Free-function form mirroring `studio.backend.normalize_device_cfg(cfg, catalog)`.
pub fn normalize_device_cfg(cfg: &mut Config, catalog: &Catalog) {
    catalog.normalize_device_cfg(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASELINE: &str = include_str!("../../../tools/oracle/baselines/catalog.json");

    #[test]
    fn baseline_matches_python_export_byte_for_byte() {
        assert_eq!(Catalog::builtin().to_baseline_json(), BASELINE);
    }

    #[test]
    fn counts_match_python() {
        let cat = Catalog::builtin();
        let brands = cat.brand_names();
        assert_eq!(brands.len(), 10);
        let mut devices = 0usize;
        let mut uncertain = 0usize;
        for brand in &brands {
            for d in cat.devices(brand).expect("brand listed") {
                devices += 1;
                if !d.certain {
                    uncertain += 1;
                }
            }
        }
        assert_eq!(devices, 94);
        assert_eq!(uncertain, 13);
        assert_eq!(catalog_data::ALIASES.len(), 74);
        assert_eq!(
            brands,
            vec![
                "Kobo",
                "大上 Dasung",
                "大我 BIGME",
                "海信 Hisense",
                "汉王 Hanvon",
                "科大讯飞",
                "墨案 moaan",
                "文石 BOOX",
                "小米 / 多看",
                "掌阅 iReader",
            ]
        );
    }

    #[test]
    fn every_alias_target_exists_in_catalog() {
        let cat = Catalog::builtin();
        for (brand, old, new) in catalog_data::ALIASES {
            let models = cat.models(brand);
            assert!(
                models.contains(new),
                "alias ({brand}, {old}) -> {new} has no target in catalog"
            );
        }
    }

    #[test]
    fn default_choice_prefers_penguin_ocean_3_plus_merged_row() {
        let cat = Catalog::builtin();
        assert_eq!(
            default_choice(&cat),
            (
                "掌阅 iReader".to_owned(),
                "Ocean 3 Plus / Ocean 4 Plus 典藏版".to_owned()
            )
        );
    }

    #[test]
    fn canonical_model_cases() {
        let cat = Catalog::builtin();
        // old preferred single model merged into a row
        assert_eq!(
            cat.canonical_model("掌阅 iReader", "Ocean 3 Plus"),
            "Ocean 3 Plus / Ocean 4 Plus 典藏版"
        );
        // legacy Ocean 5 -> merged Ocean row
        assert_eq!(
            cat.canonical_model("掌阅 iReader", "Ocean 5"),
            "Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo"
        );
        // legacy pre-rename Poke row
        assert_eq!(
            cat.canonical_model("文石 BOOX", "Poke 2 / 3"),
            "Poke 2 / Poke 3 / Poke 4 / Poke 5 / Poke 6 / Poke 7"
        );
        // unknown / empty model unchanged
        assert_eq!(
            cat.canonical_model("Kobo", "No Such Model"),
            "No Such Model"
        );
        assert_eq!(cat.canonical_model("Kobo", ""), "");
        // alias is brand-scoped
        assert_eq!(cat.canonical_model("Kobo", "Ocean 5"), "Ocean 5");
    }

    #[test]
    fn normalize_old_kindle_config_falls_back_to_default_choice() {
        let cat = Catalog::builtin();
        let mut cfg: Config = serde_json::from_str(
            r#"{"brand":"Amazon Kindle","model":"Kindle Oasis","mode":"manual","width":1264}"#,
        )
        .expect("legacy json parses");
        normalize_device_cfg(&mut cfg, &cat);
        assert_eq!(cfg.brand, "掌阅 iReader");
        assert_eq!(cfg.model, "Ocean 3 Plus / Ocean 4 Plus 典藏版");
        // unrelated fields are untouched
        assert_eq!(cfg.mode, "manual");
        assert_eq!(cfg.width, 1264);
    }

    #[test]
    fn normalize_legacy_models_migrate() {
        let cat = Catalog::builtin();

        let mut ocean5 = Config {
            model: "Ocean 5".to_owned(),
            ..Config::default()
        };
        normalize_device_cfg(&mut ocean5, &cat);
        assert_eq!(
            ocean5.model,
            "Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo"
        );

        let mut poke = Config {
            brand: "文石 BOOX".to_owned(),
            model: "Poke 2 / 3".to_owned(),
            ..Config::default()
        };
        normalize_device_cfg(&mut poke, &cat);
        assert_eq!(
            poke.model,
            "Poke 2 / Poke 3 / Poke 4 / Poke 5 / Poke 6 / Poke 7"
        );

        let mut closed = Config {
            model: "Ocean 3 Plus".to_owned(),
            ..Config::default()
        };
        normalize_device_cfg(&mut closed, &cat);
        assert_eq!(closed.model, "Ocean 3 Plus / Ocean 4 Plus 典藏版");
    }

    #[test]
    fn normalize_unknown_model_in_known_brand_picks_first_sorted_model() {
        let cat = Catalog::builtin();
        let mut cfg = Config {
            brand: "Kobo".to_owned(),
            model: "Bogus".to_owned(),
            ..Config::default()
        };
        normalize_device_cfg(&mut cfg, &cat);
        assert_eq!(cfg.model, cat.models("Kobo")[0]);
    }

    #[test]
    fn normalize_migrates_default_alias_once_and_is_idempotent() {
        let cat = Catalog::builtin();
        // DEFAULT_CFG ships "Ocean 3 Plus"; the merged catalogue row is canonical,
        // exactly like Python studio.backend.normalize_device_cfg on startup.
        let mut cfg = Config::default();
        normalize_device_cfg(&mut cfg, &cat);
        assert_eq!(cfg.brand, "掌阅 iReader");
        assert_eq!(cfg.model, "Ocean 3 Plus / Ocean 4 Plus 典藏版");

        let once = cfg.clone();
        normalize_device_cfg(&mut cfg, &cat);
        assert_eq!(cfg, once);
    }
}
