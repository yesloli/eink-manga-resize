//! Windows notification-area icon + balloon notifications (node 35 extra).
//!
//! A tray icon is added to the main window's notification area while the app
//! runs: left click restores/focuses the window, right click opens a small
//! menu (`显示主窗口` / `退出`). Task results (done / stopped / failed) raise a
//! balloon only when the window is not in the foreground (an in-app toast
//! covers the foreground case). Explorer restarts re-add the icon via the
//! registered `TaskbarCreated` message.
//!
//! No new dependency: plain `user32`/`shell32` FFI. The icon resource is the
//! one embedded in the EXE by `build.rs` (`1 ICON`). All calls degrade to
//! no-ops when there is no window (headless tests / hidden QA runs).

/// Severity of a tray balloon notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Ok,
    Warn,
    Err,
}

/// Maximum UTF-16 units of a tray tooltip (`szTip[128]`).
pub const TIP_CAP: usize = 128;
/// Maximum UTF-16 units of a balloon body (`szInfo[256]`).
pub const INFO_CAP: usize = 256;
/// Maximum UTF-16 units of a balloon title (`szInfoTitle[64]`).
pub const TITLE_CAP: usize = 64;

/// NUL-terminated UTF-16 copy of `text`.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Copy `text` into a fixed-size NUL-terminated UTF-16 buffer, truncating on a
/// character boundary so it never splits a surrogate pair.
pub fn fill_wide(dst: &mut [u16], text: &str) {
    dst.fill(0);
    let cap = dst.len().saturating_sub(1);
    let mut len = 0usize;
    let mut buf = [0u16; 2];
    for ch in text.chars() {
        let encoded = ch.encode_utf16(&mut buf);
        if len + encoded.len() > cap {
            break;
        }
        dst[len..len + encoded.len()].copy_from_slice(encoded);
        len += encoded.len();
    }
}

#[cfg(windows)]
mod platform {
    use super::{fill_wide, wide, Level, INFO_CAP, TIP_CAP, TITLE_CAP};
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

    type Bool = i32;

    const WM_NULL: u32 = 0x0000;
    const WM_DESTROY: u32 = 0x0002;
    const WM_CLOSE: u32 = 0x0010;
    const WM_COMMAND: u32 = 0x0111;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_LBUTTONDBLCLK: u32 = 0x0203;
    const WM_RBUTTONUP: u32 = 0x0205;
    const WM_TRAY: u32 = 0x8000 + 0x51;

    const GWLP_WNDPROC: i32 = -4;
    const SW_SHOW: i32 = 5;
    const SW_RESTORE: i32 = 9;

    const NIM_ADD: u32 = 0;
    const NIM_MODIFY: u32 = 1;
    const NIM_DELETE: u32 = 2;
    const NIF_MESSAGE: u32 = 0x1;
    const NIF_ICON: u32 = 0x2;
    const NIF_TIP: u32 = 0x4;
    const NIF_INFO: u32 = 0x10;

    const NIIF_INFO: u32 = 0x1;
    const NIIF_WARNING: u32 = 0x2;
    const NIIF_ERROR: u32 = 0x3;

    const MF_STRING: u32 = 0x0;
    const MF_SEPARATOR: u32 = 0x800;
    const TPM_RIGHTBUTTON: u32 = 0x2;
    const TPM_NONOTIFY: u32 = 0x80;
    const TPM_RETURNCMD: u32 = 0x100;

    const ID_SHOW: u32 = 1;
    const ID_EXIT: u32 = 2;
    const TRAY_UID: u32 = 1;
    const ICON_RESOURCE_ID: usize = 1;
    const IDI_APPLICATION: usize = 32512;
    const TIP_TEXT: &str = "墨水屏阅读器点对点适配";

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    struct NotifyIconDataW {
        cb_size: u32,
        hwnd: isize,
        uid: u32,
        flags: u32,
        callback_message: u32,
        icon: isize,
        tip: [u16; TIP_CAP],
        state: u32,
        state_mask: u32,
        info: [u16; INFO_CAP],
        timeout_or_version: u32,
        info_title: [u16; TITLE_CAP],
        info_flags: u32,
        guid_item: Guid,
        balloon_icon: isize,
    }

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterWindowMessageW(name: *const u16) -> u32;
        fn GetModuleHandleW(name: *const u16) -> isize;
        fn LoadIconW(instance: isize, name: *const u16) -> isize;
        fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
        fn CallWindowProcW(
            proc_: isize,
            hwnd: isize,
            msg: u32,
            wparam: usize,
            lparam: isize,
        ) -> isize;
        fn DefWindowProcW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn CreatePopupMenu() -> isize;
        fn AppendMenuW(menu: isize, flags: u32, id: usize, text: *const u16) -> Bool;
        fn DestroyMenu(menu: isize) -> Bool;
        fn TrackPopupMenu(
            menu: isize,
            flags: u32,
            x: i32,
            y: i32,
            reserved: i32,
            hwnd: isize,
            rect: *const c_void,
        ) -> i32;
        fn GetCursorPos(point: *mut Point) -> Bool;
        fn SetForegroundWindow(hwnd: isize) -> Bool;
        fn GetForegroundWindow() -> isize;
        fn IsIconic(hwnd: isize) -> Bool;
        fn ShowWindow(hwnd: *mut c_void, cmd: i32) -> i32;
        fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> Bool;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn Shell_NotifyIconW(message: u32, data: *const NotifyIconDataW) -> Bool;
    }

    static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
    static ORIG_WNDPROC: AtomicIsize = AtomicIsize::new(0);
    static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);
    static TRAY_INSTALLED: AtomicBool = AtomicBool::new(false);

    fn empty_nid(hwnd: isize) -> NotifyIconDataW {
        NotifyIconDataW {
            cb_size: std::mem::size_of::<NotifyIconDataW>() as u32,
            hwnd,
            uid: TRAY_UID,
            flags: 0,
            callback_message: 0,
            icon: 0,
            tip: [0; TIP_CAP],
            state: 0,
            state_mask: 0,
            info: [0; INFO_CAP],
            timeout_or_version: 0,
            info_title: [0; TITLE_CAP],
            info_flags: 0,
            guid_item: Guid {
                data1: 0,
                data2: 0,
                data3: 0,
                data4: [0; 8],
            },
            balloon_icon: 0,
        }
    }

    /// The EXE's embedded icon (`1 ICON` from `assets/app.rc`), falling back to
    /// the stock application icon when the resource is absent (e.g. tests).
    fn load_icon() -> isize {
        // SAFETY: both calls only read a module/resource handle.
        unsafe {
            let instance = GetModuleHandleW(ptr::null());
            let icon = LoadIconW(instance, ICON_RESOURCE_ID as *const u16);
            if icon != 0 {
                icon
            } else {
                LoadIconW(0, IDI_APPLICATION as *const u16)
            }
        }
    }

    fn icon_data(hwnd: isize, flags: u32) -> NotifyIconDataW {
        let mut data = empty_nid(hwnd);
        data.flags = flags;
        if flags & NIF_MESSAGE != 0 {
            data.callback_message = WM_TRAY;
        }
        if flags & NIF_ICON != 0 {
            data.icon = load_icon();
        }
        if flags & NIF_TIP != 0 {
            fill_wide(&mut data.tip, TIP_TEXT);
        }
        data
    }

    fn show_main_window(hwnd: isize) {
        // SAFETY: win32 show/foreground calls on our own top-level window.
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd as *mut c_void, SW_RESTORE);
            } else {
                ShowWindow(hwnd as *mut c_void, SW_SHOW);
            }
            SetForegroundWindow(hwnd);
        }
    }

    fn remove_icon() {
        let hwnd = TRAY_HWND.swap(0, Ordering::SeqCst);
        TRAY_INSTALLED.store(false, Ordering::SeqCst);
        if hwnd != 0 {
            let data = empty_nid(hwnd);
            // SAFETY: delete the icon previously added for `hwnd` + TRAY_UID.
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &data);
            }
        }
    }

    fn show_menu(hwnd: isize) {
        // SAFETY: popup menu lifecycle + cursor position on the UI thread
        // (the window proc runs on the thread that owns the window).
        unsafe {
            let menu = CreatePopupMenu();
            if menu == 0 {
                return;
            }
            let show = wide("显示主窗口");
            let exit = wide("退出");
            AppendMenuW(menu, MF_STRING, ID_SHOW as usize, show.as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
            AppendMenuW(menu, MF_STRING, ID_EXIT as usize, exit.as_ptr());
            let mut point = Point { x: 0, y: 0 };
            GetCursorPos(&mut point);
            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                point.x,
                point.y,
                0,
                hwnd,
                ptr::null(),
            );
            PostMessageW(hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);
            match cmd as u32 {
                ID_SHOW => show_main_window(hwnd),
                ID_EXIT => {
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                }
                _ => {}
            }
        }
    }

    extern "system" fn tray_proc(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize {
        if msg == WM_TRAY {
            match (lparam as usize & 0xFFFF) as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    show_main_window(hwnd);
                    return 0;
                }
                WM_RBUTTONUP => {
                    show_menu(hwnd);
                    return 0;
                }
                _ => return 0,
            }
        }
        // Only menu commands (lparam == 0), never control notifications.
        if msg == WM_COMMAND && lparam == 0 {
            match (wparam & 0xFFFF) as u32 {
                ID_SHOW => {
                    show_main_window(hwnd);
                    return 0;
                }
                ID_EXIT => {
                    // SAFETY: post close to the tray's own main window.
                    unsafe {
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    }
                    return 0;
                }
                _ => {}
            }
        }
        if msg == WM_DESTROY {
            remove_icon();
        } else {
            let created = TASKBAR_CREATED_MSG.load(Ordering::SeqCst);
            if created != 0 && msg == created && TRAY_INSTALLED.load(Ordering::SeqCst) {
                // Explorer restarted: re-add the icon (callback + subclass stay).
                let data = icon_data(hwnd, NIF_MESSAGE | NIF_ICON | NIF_TIP);
                // SAFETY: re-register the icon for the existing tray state.
                unsafe {
                    Shell_NotifyIconW(NIM_ADD, &data);
                }
            }
        }
        let orig = ORIG_WNDPROC.load(Ordering::SeqCst);
        // SAFETY: forward every other message to winit's original window proc.
        unsafe {
            if orig != 0 {
                CallWindowProcW(orig, hwnd, msg, wparam, lparam)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
    }

    /// Add the tray icon for `hwnd` and subclass its window proc. Returns
    /// `false` when the window is invalid or the shell rejects the icon
    /// (e.g. Explorer not running); the app keeps working without a tray.
    pub fn install(hwnd: isize) -> bool {
        if hwnd == 0 || TRAY_INSTALLED.load(Ordering::SeqCst) {
            return TRAY_INSTALLED.load(Ordering::SeqCst) && hwnd != 0;
        }
        // SAFETY: all handles below belong to this process; the subclass only
        // runs on the UI thread that owns the window.
        unsafe {
            let name = wide("TaskbarCreated");
            let created = RegisterWindowMessageW(name.as_ptr());
            TASKBAR_CREATED_MSG.store(created, Ordering::SeqCst);

            let orig =
                SetWindowLongPtrW(hwnd, GWLP_WNDPROC, tray_proc as *const () as usize as isize);
            if orig == 0 {
                return false;
            }
            ORIG_WNDPROC.store(orig, Ordering::SeqCst);
            TRAY_HWND.store(hwnd, Ordering::SeqCst);

            let data = icon_data(hwnd, NIF_MESSAGE | NIF_ICON | NIF_TIP);
            if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
                // Roll back so the window keeps winit's proc.
                SetWindowLongPtrW(hwnd, GWLP_WNDPROC, orig);
                ORIG_WNDPROC.store(0, Ordering::SeqCst);
                TRAY_HWND.store(0, Ordering::SeqCst);
                return false;
            }
            TRAY_INSTALLED.store(true, Ordering::SeqCst);
            true
        }
    }

    pub fn is_installed() -> bool {
        TRAY_INSTALLED.load(Ordering::SeqCst)
    }

    /// Show a balloon notification (no-op when the tray is not installed).
    pub fn notify(hwnd: isize, level: Level, title: &str, body: &str) -> bool {
        if hwnd == 0 || TRAY_HWND.load(Ordering::SeqCst) != hwnd {
            return false;
        }
        let mut data = empty_nid(hwnd);
        data.flags = NIF_INFO;
        fill_wide(&mut data.info_title, title);
        fill_wide(&mut data.info, body);
        data.info_flags = match level {
            Level::Info | Level::Ok => NIIF_INFO,
            Level::Warn => NIIF_WARNING,
            Level::Err => NIIF_ERROR,
        };
        data.timeout_or_version = 5000;
        // SAFETY: NIM_MODIFY with NIF_INFO updates the existing icon's balloon.
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) != 0 }
    }

    /// Balloon only when the window is not the foreground window (in-app
    /// toasts already cover the foreground case).
    pub fn notify_if_away(hwnd: isize, level: Level, title: &str, body: &str) -> bool {
        if hwnd == 0 {
            return false;
        }
        // SAFETY: plain foreground/iconic state queries.
        let in_front = unsafe { GetForegroundWindow() == hwnd && IsIconic(hwnd) == 0 };
        if in_front {
            return false;
        }
        notify(hwnd, level, title, body)
    }

    /// Remove the tray icon (idempotent; called from `WM_DESTROY` and `Drop`).
    pub fn shutdown() {
        remove_icon();
    }
}

#[cfg(windows)]
pub use platform::{install, is_installed, notify, notify_if_away, shutdown};

#[cfg(not(windows))]
pub fn install(_hwnd: isize) -> bool {
    false
}
#[cfg(not(windows))]
pub fn is_installed() -> bool {
    false
}
#[cfg(not(windows))]
pub fn notify(_hwnd: isize, _level: Level, _title: &str, _body: &str) -> bool {
    false
}
#[cfg(not(windows))]
pub fn notify_if_away(_hwnd: isize, _level: Level, _title: &str, _body: &str) -> bool {
    false
}
#[cfg(not(windows))]
pub fn shutdown() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_is_nul_terminated() {
        let w = wide("ab");
        assert_eq!(w, vec![0x61, 0x62, 0]);
    }

    #[test]
    fn fill_wide_truncates_without_splitting_surrogates() {
        let mut buf = [0u16; 8];
        fill_wide(&mut buf, "阅读器点对点适配");
        assert_eq!(buf[7], 0, "must stay NUL terminated");
        assert!(buf[..7].iter().all(|&u| u != 0));
        // Capacity 2: one CJK char + NUL; an emoji (2 units) must be dropped.
        let mut tiny = [0u16; 2];
        fill_wide(&mut tiny, "😀");
        assert_eq!(tiny, [0, 0]);
        fill_wide(&mut tiny, "书😀");
        assert_eq!(tiny[0], '书' as u16);
        assert_eq!(tiny[1], 0);
    }

    #[test]
    fn buffer_size_constants_match_win32_limits() {
        assert_eq!(TIP_CAP, 128);
        assert_eq!(INFO_CAP, 256);
        assert_eq!(TITLE_CAP, 64);
    }
}
