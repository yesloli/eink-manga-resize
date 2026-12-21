//! Single-instance lock + cross-process open-request inbox (node 33).
//!
//! Behaviour (Studio-like desktop convention, pure Win32 FFI + `std`):
//! - The first GUI process holds a named kernel mutex (`Local\...`, released
//!   automatically when the process exits or the lock is dropped).
//! - A second launch with the same mutex already held does not open a window;
//!   it writes a tiny JSON request (`Vec<String>` of paths, possibly empty for
//!   a plain "bring the window to front" launch) into the inbox directory via
//!   an atomic temp-file + rename and exits.
//! - The running instance drains the inbox on every frame (`take_requests`),
//!   loads the paths through the normal add flow and raises/focuses its window.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Default mutex name (per logon session, so separate users/sessions get
/// separate instances like normal desktop apps).
pub const MUTEX_NAME: &str = "Local\\MangaResizeRust.Gui.SingleInstance";

/// Optional environment override for the inbox directory (isolated manual /
/// smoke testing without touching `%LOCALAPPDATA%`).
pub const INBOX_ENV: &str = "MRZ_GUI_INBOX";

/// Returned by [`InstanceLock::acquire`] when another instance holds the lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlreadyRunning;

/// Session-scoped mutex guard. Dropping releases the lock.
pub struct InstanceLock {
    #[cfg(windows)]
    handle: *mut std::ffi::c_void,
}

// The handle is only ever passed to `CloseHandle` on drop.
unsafe impl Send for InstanceLock {}

impl InstanceLock {
    /// Try to become the single GUI instance for `name`.
    #[cfg(windows)]
    pub fn acquire(name: &str) -> Result<Self, AlreadyRunning> {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;

        #[link(name = "kernel32")]
        extern "system" {
            fn CreateMutexW(
                attrs: *const std::ffi::c_void,
                initial_owner: i32,
                name: *const u16,
            ) -> *mut std::ffi::c_void;
            fn GetLastError() -> u32;
            fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
        }
        const ERROR_ALREADY_EXISTS: u32 = 183;

        let wide: Vec<u16> = OsStr::new(name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide` is NUL-terminated and outlives the call.
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
        let err = unsafe { GetLastError() };
        if handle.is_null() {
            // Cannot create the lock (extremely unlikely): let the app run
            // without single-instance protection rather than failing to start.
            return Ok(Self {
                handle: std::ptr::null_mut(),
            });
        }
        if err == ERROR_ALREADY_EXISTS {
            unsafe { CloseHandle(handle) };
            return Err(AlreadyRunning);
        }
        Ok(Self { handle })
    }

    #[cfg(not(windows))]
    pub fn acquire(_name: &str) -> Result<Self, AlreadyRunning> {
        Ok(Self {})
    }
}

impl Drop for InstanceLock {
    #[cfg(windows)]
    fn drop(&mut self) {
        if !self.handle.is_null() {
            #[link(name = "kernel32")]
            extern "system" {
                fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
            }
            // SAFETY: handle came from CreateMutexW and is closed once.
            unsafe { CloseHandle(self.handle) };
            self.handle = std::ptr::null_mut();
        }
    }
    #[cfg(not(windows))]
    fn drop(&mut self) {}
}

/// Default inbox directory: `%LOCALAPPDATA%\MangaResize\gui-inbox`
/// (`MRZ_GUI_INBOX` overrides; falls back to the temp directory).
pub fn default_inbox_dir() -> PathBuf {
    if let Some(v) = std::env::var_os(INBOX_ENV) {
        if !v.is_empty() {
            return PathBuf::from(v);
        }
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("MangaResize").join("gui-inbox")
}

static SEQ: AtomicU64 = AtomicU64::new(1);

/// Write one open request (`paths`, may be empty) into `dir`. Returns the
/// final `.req` file path. Atomic: write `.tmp` then rename.
pub fn write_open_request(dir: &Path, paths: &[PathBuf]) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let name = format!("{nanos:020}-{}-{seq:04}.req", std::process::id());
    let list: Vec<String> = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let body = serde_json::to_vec(&list).map_err(io::Error::other)?;
    let tmp = dir.join(format!(".{name}.tmp"));
    let fin = dir.join(name);
    fs::write(&tmp, body)?;
    fs::rename(&tmp, &fin)?;
    Ok(fin)
}

/// Drain pending requests in FIFO order (file names start with a 20-digit
/// timestamp). Malformed files are removed and skipped. Missing directory is
/// treated as empty.
pub fn take_requests(dir: &Path) -> Vec<Vec<PathBuf>> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("req"))
        .collect();
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let parsed = fs::read(&f)
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<String>>(&b).ok());
        let _ = fs::remove_file(&f);
        if let Some(list) = parsed {
            out.push(list.into_iter().map(PathBuf::from).collect());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "mrz_inst_{}_{}_{}",
            tag,
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn lock_is_exclusive_and_released_on_drop() {
        let name = format!(
            "Local\\MangaResizeRust.Test.{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let first = InstanceLock::acquire(&name).expect("first acquires");
        assert_eq!(InstanceLock::acquire(&name).err(), Some(AlreadyRunning));
        drop(first);
        let again = InstanceLock::acquire(&name).expect("released after drop");
        drop(again);
    }

    #[test]
    fn inbox_roundtrip_is_ordered_atomic_and_ignores_junk() {
        let dir = tmp_dir("inbox");
        assert!(take_requests(&dir).is_empty());
        let a = dir.join("a.epub");
        let b = dir.join("b.epub");
        write_open_request(&dir, std::slice::from_ref(&a)).unwrap();
        write_open_request(&dir, &[a.clone(), b.clone()]).unwrap();
        write_open_request(&dir, &[]).unwrap();
        // Junk files are ignored and removed; `.tmp` files are not requests.
        fs::write(dir.join("00000000000000000000-junk.req"), b"{oops").unwrap();
        fs::write(dir.join(".partial.req.tmp"), b"[]").unwrap();
        let reqs = take_requests(&dir);
        assert_eq!(reqs, vec![vec![a.clone()], vec![a, b], vec![]]);
        assert!(take_requests(&dir).is_empty(), "requests consumed");
        assert!(
            dir.join(".partial.req.tmp").exists(),
            "tmp files are not drained"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
