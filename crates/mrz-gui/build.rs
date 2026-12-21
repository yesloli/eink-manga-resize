//! Node 33: embed the Windows icon + version resource into `mrz-gui.exe`.
//!
//! Uses the Windows SDK `rc.exe` found under `Windows Kits\10\bin\<ver>\x64`
//! (override with `MRZ_RC`). When no resource compiler is available the build
//! still succeeds (the runtime window icon from `icon.rs` still works); the
//! visual EXE icon / file properties are simply absent.

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/mrz.ico");
    println!("cargo:rerun-if-env-changed=MRZ_RC");

    #[cfg(windows)]
    {
        if let Err(msg) = embed_resources() {
            println!("cargo:warning=mrz-gui: skipping EXE resource embed: {msg}");
        }
    }
}

#[cfg(windows)]
fn embed_resources() -> Result<(), String> {
    use std::path::PathBuf;
    use std::process::Command;

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?);
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").map_err(|e| e.to_string())?);
    let rc_exe = find_rc().ok_or_else(|| "rc.exe not found (set MRZ_RC to override)".to_owned())?;
    let res = out_dir.join("mrz_gui.res");
    let status = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res)
        .arg("/i")
        .arg(manifest.join("assets"))
        .arg(manifest.join("assets").join("app.rc"))
        .status()
        .map_err(|e| format!("spawn {}: {e}", rc_exe.display()))?;
    if !status.success() {
        return Err(format!("rc.exe exited with {status}"));
    }
    println!("cargo:rustc-link-arg-bins={}", res.display());
    Ok(())
}

#[cfg(windows)]
fn find_rc() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;

    if let Some(explicit) = std::env::var_os("MRZ_RC") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Some(p);
        }
    }
    let kits = std::env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("ProgramFiles").map(PathBuf::from))
        .map(|p| p.join("Windows Kits").join("10").join("bin"));
    if let Some(bin) = kits {
        let mut versions: Vec<PathBuf> = std::fs::read_dir(&bin)
            .ok()?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        // Highest SDK version first (`10.0.26100.0` > `10.0.22621.0`).
        versions.sort();
        versions.reverse();
        for v in versions {
            for arch in ["x64", "x86", "arm64"] {
                let rc = v.join(arch).join("rc.exe");
                if rc.is_file() {
                    return Some(rc);
                }
            }
        }
    }
    // Last resort: `rc.exe` on PATH.
    let out = std::process::Command::new("where")
        .arg("rc.exe")
        .output()
        .ok()?;
    if out.status.success() {
        let text = String::from_utf8_lossy(&out.stdout);
        if let Some(line) = text.lines().next() {
            let p = PathBuf::from(line.trim());
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}
