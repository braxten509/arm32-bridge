//! `ANativeWindow_setFrameRate*` host resolution, ownership tracking, and default 120 Hz voting.
//!
//! Used by `super::host`, `super::window_sensors`, `super::super::{activity, vulkan}`, and
//! `crate::android::app`. Uses `super::super::threads::target_window_refresh_rate`,
//! `super::host::Pointer`, and `crate::engine::log`.
//!
//! Tracks `NativeActivity` window ownership alongside guest `ANativeWindow_fromSurface`/
//! `acquire`/`release` references so reused host pointers never inherit stale rate state, and
//! serializes bridge default votes against explicit guest `ANativeWindow_setFrameRate*` calls.
//!
//! Main parts, in order: types and global tracking state, ownership hooks, `apply_preferred_frame_rate`,
//! `guest_set_frame_rate`, and lazy `libnativewindow.so` symbol resolvers.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use super::super::threads;
use super::host::Pointer;
use crate::engine::log;

/// `ANATIVEWINDOW_FRAME_RATE_COMPATIBILITY_FIXED_SOURCE` (Android 11 / API 30+).
const FRAME_RATE_COMPATIBILITY_FIXED_SOURCE: i8 = 1;

type SetFrameRateFunction = unsafe extern "C" fn(Pointer, f32, i8) -> i32;
type SetFrameRateStrategyFunction = unsafe extern "C" fn(Pointer, f32, i8, i8) -> i32;

#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowRateState {
    BridgeDefault,
    GuestExplicit,
}

#[derive(Default)]
struct WindowTracking {
    state: Option<WindowRateState>,
    guest_references: usize,
    activity_owned: bool,
}

/// Host `ANativeWindow*` ownership and frame-rate vote state.
static CONFIGURED_WINDOWS: Mutex<Option<HashMap<usize, WindowTracking>>> = Mutex::new(None);

/// Set once a guest explicitly calls `ANativeWindow_setFrameRate*`, so Java retries do not overwrite it.
static GUEST_SET_FRAME_RATE: AtomicBool = AtomicBool::new(false);

/// Whether the host Android runtime exports `ANativeWindow_setFrameRate` (API 30+).
pub(super) fn has_set_frame_rate() -> bool {
    resolve_set_frame_rate().is_some()
}

/// Whether the host Android runtime exports `ANativeWindow_setFrameRateWithChangeStrategy` (API 31+).
pub(super) fn has_set_frame_rate_with_change_strategy() -> bool {
    resolve_set_frame_rate_with_change_strategy().is_some()
}

/// Whether the guest has explicitly voted on a window frame rate via `ANativeWindow_setFrameRate*`.
pub(super) fn any_guest_window_frame_rate_set() -> bool {
    GUEST_SET_FRAME_RATE.load(Ordering::Acquire)
}

/// Records that `NativeActivity` currently owns `window` until `onNativeWindowDestroyed`.
pub(super) fn note_activity_window_created(window: Pointer) {
    if window.is_null() {
        return;
    }
    let mut guard = CONFIGURED_WINDOWS.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .get_or_insert_with(HashMap::new)
        .entry(window as usize)
        .or_default()
        .activity_owned = true;
}

/// Records an acquired guest reference from `ANativeWindow_fromSurface` or `ANativeWindow_acquire`.
pub(super) fn note_window_acquired(window: Pointer) {
    if window.is_null() {
        return;
    }
    let mut guard = CONFIGURED_WINDOWS.lock().unwrap_or_else(|poison| poison.into_inner());
    let entry = guard
        .get_or_insert_with(HashMap::new)
        .entry(window as usize)
        .or_default();
    entry.guest_references = entry.guest_references.saturating_add(1);
}

/// Drops one guest reference on `ANativeWindow_release`, clearing cached state once unreferenced.
pub(super) fn note_window_released(window: Pointer) {
    if window.is_null() {
        return;
    }
    let mut guard = CONFIGURED_WINDOWS.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(table) = guard.as_mut() {
        let key = window as usize;
        if let Some(entry) = table.get_mut(&key) {
            entry.guest_references = entry.guest_references.saturating_sub(1);
            if entry.guest_references == 0 && !entry.activity_owned {
                table.remove(&key);
            }
        }
    }
}

/// Clears `NativeActivity` ownership of `window`, dropping cached state once no guest refs remain.
pub(super) fn forget_window_frame_rate(window: Pointer) {
    if window.is_null() {
        return;
    }
    let mut guard = CONFIGURED_WINDOWS.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(table) = guard.as_mut() {
        let key = window as usize;
        if let Some(entry) = table.get_mut(&key) {
            entry.activity_owned = false;
            if entry.guest_references == 0 {
                table.remove(&key);
            }
        }
    }
}

/// Requests the bridge's target refresh rate on `window` once (NativeActivity, EGL, SDL, and Vulkan).
pub(super) fn apply_preferred_frame_rate(window: Pointer, source: &str) {
    if window.is_null() {
        return;
    }
    let Some(target_rate) = threads::target_window_refresh_rate() else {
        return;
    };
    let Some(set_frame_rate) = resolve_set_frame_rate() else {
        return;
    };
    let key = window as usize;
    let mut guard = CONFIGURED_WINDOWS.lock().unwrap_or_else(|poison| poison.into_inner());
    let table = guard.get_or_insert_with(HashMap::new);
    if table.get(&key).is_some_and(|entry| entry.state.is_some()) {
        return;
    }
    // Hold the table lock across the non-blocking vote so a concurrent guest vote cannot race it.
    let status = unsafe { set_frame_rate(window, target_rate, FRAME_RATE_COMPATIBILITY_FIXED_SOURCE) };
    if status == 0 {
        table.entry(key).or_default().state = Some(WindowRateState::BridgeDefault);
        drop(guard);
        log::line(&format!(
            "[bridge] asked for {target_rate} Hz on ANativeWindow ({source})"
        ));
    } else {
        drop(guard);
        log::line(&format!(
            "[bridge] ANativeWindow_setFrameRate({source}) returned {status}"
        ));
    }
}

/// Forwards guest `ANativeWindow_setFrameRate*` calls and protects explicit guest votes from bridge defaults.
pub(super) fn guest_set_frame_rate(
    window: Pointer,
    frame_rate: f32,
    compatibility: i8,
    change_strategy: Option<i8>,
) -> i32 {
    if window.is_null() || !frame_rate.is_finite() || frame_rate < 0.0 || !(0..=1).contains(&compatibility) {
        return -libc::EINVAL;
    }
    if let Some(strategy) = change_strategy {
        if !(0..=1).contains(&strategy) {
            return -libc::EINVAL;
        }
    }
    let mut guard = CONFIGURED_WINDOWS.lock().unwrap_or_else(|poison| poison.into_inner());
    let status = match change_strategy {
        Some(strategy) => match resolve_set_frame_rate_with_change_strategy() {
            Some(call) => unsafe { call(window, frame_rate, compatibility, strategy) },
            None => -libc::ENOSYS,
        },
        None => match resolve_set_frame_rate() {
            Some(call) => unsafe { call(window, frame_rate, compatibility) },
            None => -libc::ENOSYS,
        },
    };
    if status == 0 {
        GUEST_SET_FRAME_RATE.store(true, Ordering::Release);
        guard
            .get_or_insert_with(HashMap::new)
            .entry(window as usize)
            .or_default()
            .state = Some(WindowRateState::GuestExplicit);
    }
    status
}

fn native_window_library() -> *mut c_void {
    static HANDLE: OnceLock<usize> = OnceLock::new();
    let raw = *HANDLE.get_or_init(|| {
        let handle = unsafe { libc::dlopen(c"libnativewindow.so".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if handle.is_null() {
            let _ = unsafe { libc::dlerror() };
            return libc::RTLD_DEFAULT as usize;
        }
        handle as usize
    });
    raw as *mut c_void
}

fn resolve_set_frame_rate() -> Option<SetFrameRateFunction> {
    static FUNCTION: OnceLock<Option<SetFrameRateFunction>> = OnceLock::new();
    *FUNCTION.get_or_init(|| {
        let symbol = unsafe { libc::dlsym(native_window_library(), c"ANativeWindow_setFrameRate".as_ptr()) };
        if symbol.is_null() {
            let _ = unsafe { libc::dlerror() };
            return None;
        }
        Some(unsafe { std::mem::transmute::<*mut c_void, SetFrameRateFunction>(symbol) })
    })
}

fn resolve_set_frame_rate_with_change_strategy() -> Option<SetFrameRateStrategyFunction> {
    static FUNCTION: OnceLock<Option<SetFrameRateStrategyFunction>> = OnceLock::new();
    *FUNCTION.get_or_init(|| {
        let symbol = unsafe {
            libc::dlsym(
                native_window_library(),
                c"ANativeWindow_setFrameRateWithChangeStrategy".as_ptr(),
            )
        };
        if symbol.is_null() {
            let _ = unsafe { libc::dlerror() };
            return None;
        }
        Some(unsafe { std::mem::transmute::<*mut c_void, SetFrameRateStrategyFunction>(symbol) })
    })
}
