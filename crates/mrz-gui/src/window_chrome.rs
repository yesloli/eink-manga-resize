//! Window chrome helpers for node 33: title constant, HWND lookup and the
//! Win10 dark-title-bar switch (`DwmSetWindowAttribute` attribute 20, with the
//! pre-1903 attribute 19 as fallback). No new runtime dependency: plain
//! `dwmapi.dll` FFI, and a no-op on non-Windows targets.

use crate::theme::ThemeMode;

/// Window title shown in the taskbar / Alt-Tab / title bar.
pub const WINDOW_TITLE: &str = mrz_core::APP_NAME;

/// Ask DWM to render the non-client area (title bar) dark or light. Returns
/// `true` when the system accepted the attribute. Older Win10 builds ignore
/// the attribute and return an error, in which case the window keeps the
/// system theme (no crash, no visual glitch inside the client area).
#[cfg(windows)]
pub fn set_dark_titlebar(hwnd: isize, dark: bool) -> bool {
    use std::ffi::c_void;

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: *mut c_void, attr: u32, pv: *const c_void, cb: u32) -> i32;
    }
    if hwnd == 0 {
        return false;
    }
    let value: i32 = if dark { 1 } else { 0 };
    let pv = &value as *const i32 as *const c_void;
    // 20 = DWMWA_USE_IMMERSIVE_DARK_MODE (Win10 2004+), 19 = same on 1903/1909.
    for attr in [20u32, 19u32] {
        // SAFETY: hwnd is the live top-level window; pv points to a 4-byte i32.
        let hr = unsafe { DwmSetWindowAttribute(hwnd as *mut c_void, attr, pv, 4) };
        if hr == 0 {
            return true;
        }
    }
    false
}

#[cfg(not(windows))]
pub fn set_dark_titlebar(_hwnd: isize, _dark: bool) -> bool {
    false
}

/// Apply the current theme to the title bar.
pub fn apply_theme(hwnd: isize, mode: ThemeMode) -> bool {
    set_dark_titlebar(hwnd, mode == ThemeMode::Dark)
}

/// QA/measurement hook (node 34): `MRZ_GUI_HIDDEN=1` keeps the real window
/// off screen. eframe calls `set_visible(true)` after the first painted frame
/// (so a normal launch never flashes empty), therefore the hook hides the
/// HWND again and asks for one more frame until it stays hidden.
pub fn hidden_hook_active() -> bool {
    std::env::var_os("MRZ_GUI_HIDDEN").is_some_and(|v| !v.is_empty())
}

/// Hide a top-level window (`ShowWindow(hwnd, SW_HIDE)`). Returns `true` when
/// the window was visible before the call.
#[cfg(windows)]
pub fn hide_window(hwnd: isize) -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn ShowWindow(hwnd: *mut std::ffi::c_void, cmd: i32) -> i32;
    }
    const SW_HIDE: i32 = 0;
    if hwnd == 0 {
        return false;
    }
    // SAFETY: hwnd is a live top-level window handle of this process.
    let was_visible = unsafe { ShowWindow(hwnd as *mut std::ffi::c_void, SW_HIDE) };
    was_visible != 0
}

#[cfg(not(windows))]
pub fn hide_window(_hwnd: isize) -> bool {
    false
}

/// Extract the Win32 HWND from an eframe frame (winit window).
#[cfg(windows)]
pub fn window_hwnd(frame: &eframe::Frame) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let win = frame.winit_window()?;
    let handle = win.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

#[cfg(not(windows))]
pub fn window_hwnd(_frame: &eframe::Frame) -> Option<isize> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_matches_app_name_and_invalid_hwnd_is_safe() {
        assert_eq!(WINDOW_TITLE, "墨水屏阅读器点对点适配");
        assert!(!set_dark_titlebar(0, true));
        assert!(!apply_theme(0, ThemeMode::Dark));
    }
}
