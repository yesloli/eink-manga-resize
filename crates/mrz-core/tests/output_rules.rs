//! Node 24: file collection, output naming, overwrite plan and confirmation.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use mrz_core::comic::{Options, Target};
use mrz_core::epub_process::OutputPlan;
use mrz_core::file_ops::{
    collect, confirm_inplace, dir_has_subdir, needs_inplace_confirm, out_name, out_name_novel,
    plan_output, plan_output_novel, skip_reason_for, SUPPORTED_EXT,
};
use mrz_core::novel::NovelTarget;
use mrz_core::pipeline::process_file;
use serde_json::Value;

const BASELINE: &str = include_str!("../../../tools/oracle/baselines/output_rules.json");

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("mrz_node24_{}_{}_{}", std::process::id(), tag, n));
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
        // Make sure read-only probe files do not block cleanup on Windows.
        fn clear_ro(dir: &Path) {
            if let Ok(rd) = fs::read_dir(dir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        clear_ro(&p);
                    } else if let Ok(meta) = fs::metadata(&p) {
                        let mut perms = meta.permissions();
                        if perms.readonly() {
                            #[allow(clippy::permissions_set_readonly_false)]
                            perms.set_readonly(false);
                            let _ = fs::set_permissions(&p, perms);
                        }
                    }
                }
            }
        }
        clear_ro(&self.0);
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_tree(root: &Path) {
    let files: &[(&str, &[u8])] = &[
        ("a.epub", b"a"),
        ("B.EPUB", b"b"),
        ("c.cbz", b"c"),
        ("d.zip", b"d"),
        ("e.pdf", b"e"),
        ("f.mobi", b"f"),
        ("g.azw3", b"g"),
        ("h.azw", b"h"),
        ("i.prc", b"i"),
        ("j.txt", b"j"),
        ("k.epub.bak", b"k"),
        ("sub/s1.epub", b"s1"),
        ("sub/deep/s2.epub", b"s2"),
        ("sub/deep/note.md", b"n"),
        ("sub/deep/s3.CBZ", b"s3"),
    ];
    for (rel, data) in files {
        let p = root.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&p, data).unwrap();
    }
    fs::create_dir_all(root.join("empty")).unwrap();
}

fn rel_to_root(root: &Path, path: &Path) -> String {
    let rp = path
        .strip_prefix(root)
        .unwrap_or_else(|_| panic!("{} not under {}", path.display(), root.display()));
    let rel = rp
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    if rel.is_empty() {
        "{ROOT}".to_owned()
    } else {
        format!("{{ROOT}}/{rel}")
    }
}

fn mask_path(path: &Path, src_dir: &Path, custom_dir: &Path, src: &Path) -> String {
    if path == src {
        return "{SRC}".to_owned();
    }
    if let Ok(rel) = path.strip_prefix(custom_dir) {
        return format!(
            "{{CUSTOM_DIR}}/{}",
            rel.components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/")
        );
    }
    if let Ok(rel) = path.strip_prefix(src_dir) {
        return format!(
            "{{SRC_DIR}}/{}",
            rel.components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/")
        );
    }
    path.to_string_lossy().replace('\\', "/")
}

#[test]
fn naming_matrix_matches_python() {
    let doc: Value = serde_json::from_str(BASELINE).expect("baseline JSON");
    let naming = doc["naming"].as_array().expect("naming matrix");
    assert!(naming.len() >= 100);
    for case in naming {
        let module = case["module"].as_str().unwrap();
        let src = Path::new(case["src"].as_str().unwrap());
        let target_vals: Vec<i64> = case["target"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap())
            .collect();
        let (suffix, got) = if module == "comic" {
            let t = Target::new(target_vals[0], target_vals[1]);
            (t.suffix(), out_name(src, &t))
        } else {
            let t = NovelTarget::new(target_vals[0], target_vals[1], target_vals[2], true, 1);
            (t.suffix(), out_name_novel(src, &t))
        };
        assert_eq!(
            suffix,
            case["suffix"].as_str().unwrap(),
            "suffix mismatch for {src:?}"
        );
        assert_eq!(
            got,
            case["out_name"].as_str().unwrap(),
            "out_name mismatch for {src:?} ({module})"
        );
    }
}

#[test]
fn collect_matrix_matches_python() {
    let doc: Value = serde_json::from_str(BASELINE).expect("baseline JSON");
    let td = TempDir::new("collect");
    let root = td.path().join("树 Root");
    fs::create_dir_all(&root).unwrap();
    write_tree(&root);
    let root_s = root.to_string_lossy().into_owned();
    for case in doc["collect_cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let recursive = case["recursive"].as_bool().unwrap();
        let inputs: Vec<PathBuf> = case["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| {
                let s = v.as_str().unwrap();
                PathBuf::from(s.replace("{ROOT}", &root_s))
            })
            .collect();
        let expected: Vec<String> = case["expected"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        let got: Vec<String> = collect(&inputs, recursive)
            .iter()
            .map(|p| rel_to_root(&root, p))
            .collect();
        assert_eq!(got, expected, "collect mismatch in {name}");
    }
    // Directory hint baseline (Studio `_has_subdir`).
    let hints = &doc["collect_hints"];
    assert_eq!(
        dir_has_subdir(&root),
        hints["root_has_subdir"].as_bool().unwrap()
    );
    assert_eq!(
        dir_has_subdir(&root.join("sub")),
        hints["sub_has_subdir"].as_bool().unwrap()
    );
    assert_eq!(
        dir_has_subdir(&root.join("empty")),
        hints["empty_has_subdir"].as_bool().unwrap()
    );
    assert!(!dir_has_subdir(&root.join("a.epub")));
    assert!(!dir_has_subdir(&root.join("nope")));
}

#[test]
fn plan_output_matrix_matches_python_contract() {
    let doc: Value = serde_json::from_str(BASELINE).expect("baseline JSON");
    let target = Target::new(1440, 1920);
    for case in doc["plan_cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let td = TempDir::new("plan");
        let src_dir = td.path().join("src");
        fs::create_dir_all(&src_dir).unwrap();
        let src = src_dir.join("书.v2.epub");
        fs::write(&src, b"source").unwrap();
        let custom_dir = td.path().join("自定义 out");
        let dst = src_dir.join(out_name(&src, &target));
        if case["exists"].as_bool().unwrap() {
            fs::write(&dst, b"old output").unwrap();
            if case["locked"].as_bool().unwrap() {
                let mut perms = fs::metadata(&dst).unwrap().permissions();
                perms.set_readonly(true);
                fs::set_permissions(&dst, perms).unwrap();
            }
        }
        if case["out_mode"].as_str() == Some("custom") && !custom_dir.exists() {
            fs::create_dir_all(&custom_dir).unwrap();
        }
        let out_dir_raw = case["out_dir"].as_str().unwrap();
        let out_dir = if out_dir_raw == "{CUSTOM_DIR}" {
            custom_dir.to_string_lossy().into_owned()
        } else {
            out_dir_raw.to_owned()
        };
        let overwrite = case["overwrite"].as_bool().unwrap();
        let res = plan_output(
            &src,
            &target,
            case["out_mode"].as_str().unwrap(),
            &out_dir,
            overwrite,
        );
        let expected = &case["expected"];
        if let Some(err) = expected.get("error").and_then(Value::as_str) {
            let got = res.as_ref().err().map(|e| e.to_string());
            assert_eq!(got.as_deref(), Some(err), "plan mismatch in {name}");
            assert_eq!(
                res.as_ref().err().map(|e| e.kind().code()),
                Some("config"),
                "plan error kind in {name}"
            );
            continue;
        }
        let plan = res.unwrap_or_else(|e| panic!("{name}: unexpected error {e}"));
        match plan {
            OutputPlan::Write {
                dst: got,
                overwriting,
            } => {
                assert_eq!(expected["kind"].as_str(), Some("write"), "{name}: kind");
                assert_eq!(
                    overwriting,
                    expected["overwriting"].as_bool().unwrap(),
                    "{name}: overwriting"
                );
                assert_eq!(
                    mask_path(&got, &src_dir, &custom_dir, &src),
                    expected["dst"].as_str().unwrap(),
                    "{name}: dst"
                );
            }
            OutputPlan::SkipExists { dst: got } => {
                assert_eq!(
                    expected["kind"].as_str(),
                    Some("skip_exists"),
                    "{name}: kind"
                );
                assert_eq!(
                    mask_path(&got, &src_dir, &custom_dir, &src),
                    expected["dst"].as_str().unwrap(),
                    "{name}: dst"
                );
            }
            OutputPlan::Occupied { dst: got, message } => {
                assert_eq!(expected["kind"].as_str(), Some("occupied"), "{name}: kind");
                assert_eq!(
                    message,
                    expected["message"].as_str().unwrap(),
                    "{name}: occupied message"
                );
                assert_eq!(
                    mask_path(&got, &src_dir, &custom_dir, &src),
                    expected["dst"].as_str().unwrap(),
                    "{name}: dst"
                );
            }
        }
    }

    // Novel target plan uses the novel suffix (`_1920屏`).
    let td = TempDir::new("plan_novel");
    let src = td.path().join("x.epub");
    fs::write(&src, b"source").unwrap();
    let nt = NovelTarget::new(1440, 1920, 1300, true, 1);
    match plan_output_novel(&src, &nt, "same", "", false).unwrap() {
        OutputPlan::Write { dst, overwriting } => {
            assert_eq!(dst.file_name().unwrap().to_string_lossy(), "x_1920屏.epub");
            assert!(!overwriting);
        }
        other => panic!("unexpected plan: {other:?}"),
    }
    fs::write(td.path().join("x_1920屏.epub"), b"x").unwrap();
    // Existing output + overwrite=false -> skip.
    assert_eq!(
        plan_output_novel(&src, &nt, "same", "", false).unwrap(),
        OutputPlan::SkipExists {
            dst: td.path().join("x_1920屏.epub")
        }
    );
    assert!(matches!(
        plan_output_novel(&src, &nt, "custom", "   ", false),
        Err(e) if e.kind().code() == "config" && e.message() == "请选择输出目录。"
    ));
}

#[test]
fn inplace_confirmation_and_skip_texts_match_python() {
    let doc: Value = serde_json::from_str(BASELINE).expect("baseline JSON");
    for case in doc["confirm"].as_array().unwrap() {
        let module = case["module"].as_str().unwrap();
        let count = case["count"].as_u64().unwrap() as usize;
        let c = confirm_inplace(module, count);
        assert!(c.required);
        assert_eq!(c.module, module);
        assert_eq!(c.count, count);
        assert_eq!(c.title, case["title"].as_str().unwrap());
        assert_eq!(c.confirm_label, case["confirm_label"].as_str().unwrap());
        assert_eq!(c.studio_body, case["studio_body"].as_str().unwrap());
        assert_eq!(c.classic_message, case["classic_message"].as_str().unwrap());
    }
    assert!(!needs_inplace_confirm(false, "inplace"));
    assert!(!needs_inplace_confirm(true, "same"));
    assert!(needs_inplace_confirm(true, "inplace"));

    let reasons = &doc["skip_reasons"];
    assert_eq!(skip_reason_for("文字版"), Some("文字版，跳过"));
    assert_eq!(skip_reason_for("点对点"), Some("已点对点，跳过"));
    assert_eq!(skip_reason_for("需放大"), None);
    assert_eq!(reasons["文字版"].as_str(), Some("文字版，跳过"));
    assert_eq!(reasons["点对点"].as_str(), Some("已点对点，跳过"));

    let expected_ext: Vec<&str> = doc["supported_ext"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(SUPPORTED_EXT, expected_ext.as_slice());

    // Unsupported extension message (comic dispatcher).
    let target = Target::new(1440, 1920);
    let opts = Options::new("spline", 2);
    let res = process_file(
        Path::new("D:/x/book.txt"),
        Path::new("D:/x/out.txt"),
        &target,
        &opts,
        |_| {},
    );
    assert!(!res.ok);
    assert_eq!(res.msg, doc["unsupported_ext_message"].as_str().unwrap());
}

#[test]
fn commit_temp_is_atomic_and_cleans_up_on_failure() {
    use mrz_core::zip_epub::commit_temp;
    let td = TempDir::new("commit");
    let tmp = td.path().join("out.epub.mrz_tmp");
    let dst = td.path().join("out.epub");
    fs::write(&tmp, b"new bytes").unwrap();
    fs::write(&dst, b"old bytes").unwrap();
    commit_temp(&tmp, &dst).expect("commit over existing file");
    assert_eq!(fs::read(&dst).unwrap(), b"new bytes");
    assert!(!tmp.exists());

    // Failure: destination is a directory -> error, temp removed, dir intact.
    let tmp2 = td.path().join("fail.mrz_tmp");
    fs::write(&tmp2, b"payload").unwrap();
    let dir_dst = td.path().join("dir_dst");
    fs::create_dir_all(&dir_dst).unwrap();
    let err = commit_temp(&tmp2, &dir_dst).expect_err("rename over directory must fail");
    let msg = err.to_string();
    assert!(
        msg.contains("无法覆盖") && msg.contains("dir_dst"),
        "msg={msg}"
    );
    assert!(!tmp2.exists(), "temp not removed on commit failure");
    assert!(dir_dst.is_dir());
}
