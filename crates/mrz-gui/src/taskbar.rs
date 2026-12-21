//! Windows taskbar progress bar (`ITaskbarList3`, node 35 extra feature).
//!
//! While a scan or a processing run is active the window's taskbar button
//! shows the same progress as the in-window footer bar: determinate when the
//! engine reports `(i, n)` (including the image-level sub-progress), yellow
//! "paused" while stopping, indeterminate during preparation, and cleared
//! when idle. The mapping is a pure function ([`plan`]) so it can be unit
//! tested on any platform; the COM plumbing is Windows-only and degrades
//! silently (returns `None`) when the shell is unavailable.
//!
//! No new dependency: plain `ole32.dll` FFI with the documented
//! `ITaskbarList3` vtable order (IUnknown, ITaskbarList, ITaskbarList2, then
//! `SetProgressValue` / `SetProgressState`).

use crate::view::run_progress_frac;

/// Progress bar state (maps 1:1 to `TBPF_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarState {
    /// `TBPF_NOPROGRESS`: hide the bar.
    None,
    /// `TBPF_INDETERMINATE`: green marquee (preparing / unknown total).
    Indeterminate,
    /// `TBPF_NORMAL`: green determinate bar.
    Normal,
    /// `TBPF_PAUSED`: yellow bar (the user pressed 停止).
    Paused,
}

/// What to send to the taskbar for the current GUI state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarUpdate {
    pub state: BarState,
    /// Completed units out of [`SCALE`] when `state` is `Normal`/`Paused`.
    pub completed: u64,
    pub total: u64,
}

/// Resolution of the determinate bar (0.1 % steps; avoids needless COM calls).
pub const SCALE: u64 = 1000;

/// Map the GUI's task state to a taskbar progress update.
///
/// - idle -> [`BarState::None`] (clear the bar);
/// - scanning -> determinate `i / n` when known, otherwise indeterminate;
/// - processing -> `run_progress_frac` (includes `sub`), indeterminate before
///   the first progress event;
/// - stopping -> [`BarState::Paused`] while keeping the current fraction.
pub fn plan(
    busy: bool,
    phase: &str,
    stopping: bool,
    progress: Option<(usize, usize)>,
    sub: Option<(usize, usize)>,
) -> BarUpdate {
    if !busy {
        return BarUpdate {
            state: BarState::None,
            completed: 0,
            total: SCALE,
        };
    }
    let permille = if phase == "run" {
        match progress {
            Some((i, n)) if n > 0 => {
                if i == 0 {
                    // Before the first book finishes the engine reports the
                    // overall counter as (0, n) while image-level ticks flow
                    // in. Derive the bar from those so a single-book run
                    // actually moves instead of sitting at 0 %.
                    match sub {
                        Some((a, b)) if b > 0 => Some(
                            (((a.min(b) as f32) / (b as f32)) / (n as f32) * SCALE as f32).round()
                                as u64,
                        ),
                        _ => None,
                    }
                } else {
                    Some((run_progress_frac(i, n, sub) * SCALE as f32).round() as u64)
                }
            }
            _ => None,
        }
    } else {
        match progress {
            Some((i, n)) if n > 0 => {
                Some((((i.min(n) as f32) / (n as f32)) * SCALE as f32).round() as u64)
            }
            _ => None,
        }
    };
    match permille {
        Some(completed) => BarUpdate {
            state: if stopping {
                BarState::Paused
            } else {
                BarState::Normal
            },
            completed: completed.min(SCALE),
            total: SCALE,
        },
        None => BarUpdate {
            state: BarState::Indeterminate,
            completed: 0,
            total: SCALE,
        },
    }
}

#[cfg(windows)]
mod platform {
    use super::{BarState, BarUpdate};
    use std::ffi::c_void;
    use std::ptr;

    type Hr = i32;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    // {56FDF344-FD6D-11d0-958A-006097C9A090}
    const CLSID_TASKBAR_LIST: Guid = Guid {
        data1: 0x56FD_F344,
        data2: 0xFD6D,
        data3: 0x11D0,
        data4: [0x95, 0x8A, 0x00, 0x60, 0x97, 0xC9, 0xA0, 0x90],
    };
    // {EA1AFB91-9E28-4B86-90E9-9E9F8A5EEFAF}
    const IID_ITASKBAR_LIST3: Guid = Guid {
        data1: 0xEA1A_FB91,
        data2: 0x9E28,
        data3: 0x4B86,
        data4: [0x90, 0xE9, 0x9E, 0x9F, 0x8A, 0x5E, 0xEF, 0xAF],
    };

    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const CLSCTX_INPROC_SERVER: u32 = 0x1;

    const TBPF_NOPROGRESS: i32 = 0x0;
    const TBPF_INDETERMINATE: i32 = 0x1;
    const TBPF_NORMAL: i32 = 0x2;
    const TBPF_PAUSED: i32 = 0x8;

    // Slots 0-8 must exist for the vtable layout; only 9/10 are called.
    #[allow(dead_code)]
    struct Vtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hr,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        hr_init: unsafe extern "system" fn(*mut c_void) -> Hr,
        add_tab: unsafe extern "system" fn(*mut c_void, isize) -> Hr,
        delete_tab: unsafe extern "system" fn(*mut c_void, isize) -> Hr,
        activate_tab: unsafe extern "system" fn(*mut c_void, isize) -> Hr,
        set_active_alt: unsafe extern "system" fn(*mut c_void, isize) -> Hr,
        mark_fullscreen_window: unsafe extern "system" fn(*mut c_void, isize, i32) -> Hr,
        set_progress_value: unsafe extern "system" fn(*mut c_void, isize, u64, u64) -> Hr,
        set_progress_state: unsafe extern "system" fn(*mut c_void, isize, i32) -> Hr,
    }

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> Hr;
        fn CoCreateInstance(
            clsid: *const Guid,
            outer: *mut c_void,
            clsctx: u32,
            iid: *const Guid,
            out: *mut *mut c_void,
        ) -> Hr;
    }

    /// Thin owner of an `ITaskbarList3` COM object.
    pub struct Taskbar {
        obj: *mut c_void,
        vtbl: *const Vtbl,
        last: Option<(i32, u64)>,
    }

    // The COM object is apartment-bound; it is only used from the GUI thread
    // that created `GuiApp` (same thread as eframe's `ui` callback).
    impl Taskbar {
        /// Create the object and call `HrInit`. Returns `None` when COM / the
        /// shell taskbar is unavailable (all callers treat that as "feature
        /// off", never as an error).
        pub fn new() -> Option<Self> {
            // SAFETY: plain COM initialization on the UI thread; S_OK,
            // S_FALSE and RPC_E_CHANGED_MODE (already initialised) are all
            // acceptable, and failures simply disable the feature.
            unsafe {
                let _ = CoInitializeEx(ptr::null_mut(), COINIT_APARTMENTTHREADED);
                let mut obj: *mut c_void = ptr::null_mut();
                let hr = CoCreateInstance(
                    &CLSID_TASKBAR_LIST,
                    ptr::null_mut(),
                    CLSCTX_INPROC_SERVER,
                    &IID_ITASKBAR_LIST3,
                    &mut obj,
                );
                if hr < 0 || obj.is_null() {
                    return None;
                }
                let vtbl = *(obj as *mut *const Vtbl);
                if vtbl.is_null() {
                    return None;
                }
                let hr = ((*vtbl).hr_init)(obj);
                if hr < 0 {
                    ((*vtbl).release)(obj);
                    return None;
                }
                Some(Self {
                    obj,
                    vtbl,
                    last: None,
                })
            }
        }

        /// Push `update` to the taskbar button of `hwnd` (deduplicated).
        pub fn apply(&mut self, hwnd: isize, update: BarUpdate) {
            if hwnd == 0 {
                return;
            }
            let flag = match update.state {
                BarState::None => TBPF_NOPROGRESS,
                BarState::Indeterminate => TBPF_INDETERMINATE,
                BarState::Normal => TBPF_NORMAL,
                BarState::Paused => TBPF_PAUSED,
            };
            let key = (flag, update.completed);
            if self.last == Some(key) {
                return;
            }
            // SAFETY: `self.vtbl` is the vtable of the live COM object `self.obj`;
            // slots 9/10 are ITaskbarList3::SetProgressValue / SetProgressState.
            unsafe {
                ((*self.vtbl).set_progress_state)(self.obj, hwnd, flag);
                if matches!(update.state, BarState::Normal | BarState::Paused) {
                    let total = update.total.max(1);
                    ((*self.vtbl).set_progress_value)(self.obj, hwnd, update.completed, total);
                }
            }
            self.last = Some(key);
        }
    }

    impl Drop for Taskbar {
        fn drop(&mut self) {
            // SAFETY: balanced Release for the reference from CoCreateInstance.
            unsafe {
                ((*self.vtbl).release)(self.obj);
            }
        }
    }
}

#[cfg(windows)]
pub use platform::Taskbar;

#[cfg(not(windows))]
#[derive(Debug, Default)]
pub struct Taskbar;

#[cfg(not(windows))]
impl Taskbar {
    pub fn new() -> Option<Self> {
        None
    }
    pub fn apply(&mut self, _hwnd: isize, _update: BarUpdate) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_clears_the_bar() {
        let u = plan(false, "", false, Some((3, 4)), Some((1, 2)));
        assert_eq!(u.state, BarState::None);
    }

    #[test]
    fn scan_is_determinate_without_sub_progress() {
        let u = plan(true, "scan", false, Some((3, 10)), None);
        assert_eq!(u.state, BarState::Normal);
        assert_eq!((u.completed, u.total), (300, SCALE));
        let unknown = plan(true, "scan", false, None, None);
        assert_eq!(unknown.state, BarState::Indeterminate);
    }

    #[test]
    fn run_uses_sub_progress_and_pauses_when_stopping() {
        // (i=1, n=4) with image 2/4 -> (0 + 0.4995) / 4 = 0.124875 -> 125.
        let u = plan(true, "run", false, Some((1, 4)), Some((2, 4)));
        assert_eq!(u.state, BarState::Normal);
        assert!((u.completed as i64 - 125).abs() <= 1, "got {}", u.completed);
        let stopping = plan(true, "run", true, Some((1, 4)), Some((2, 4)));
        assert_eq!(stopping.state, BarState::Paused);
        assert_eq!(stopping.completed, u.completed);
        let preparing = plan(true, "run", false, None, None);
        assert_eq!(preparing.state, BarState::Indeterminate);
    }

    #[test]
    fn first_book_uses_image_progress_until_it_finishes() {
        // Engine reports (0, n) before the first book finishes; sub ticks give
        // a real fraction: (12/96) / 1 -> 125 permille.
        let one = plan(true, "run", false, Some((0, 1)), Some((12, 96)));
        assert_eq!(one.state, BarState::Normal);
        assert_eq!((one.completed, one.total), (125, SCALE));
        // Five-book run: first book's ticks fill the first fifth of the bar.
        let first = plan(true, "run", false, Some((0, 5)), Some((48, 96)));
        assert_eq!(first.state, BarState::Normal);
        assert_eq!(first.completed, 100);
        // No sub progress yet -> indeterminate marquee while preparing.
        let prep = plan(true, "run", false, Some((0, 1)), None);
        assert_eq!(prep.state, BarState::Indeterminate);
        // After the first book: normal formula (i=2 -> (1 + 0.5)/5 = 0.3).
        let second = plan(true, "run", false, Some((2, 5)), Some((48, 96)));
        assert_eq!(second.completed, 300);
    }

    #[test]
    fn progress_is_clamped_to_full_range() {
        let u = plan(true, "run", false, Some((9, 4)), Some((9, 4)));
        assert_eq!(u.completed, SCALE);
        let s = plan(true, "scan", false, Some((20, 10)), None);
        assert_eq!(s.completed, SCALE);
    }
}
