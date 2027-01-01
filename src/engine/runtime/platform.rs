//! Platform hook table and per-OS ABI toggles (Android bionic vs. 32-bit Apple).
//!
//! Re-exported from `crate::engine::runtime`. Used by `elf`, `iphone_32bit`, `stubs`, and
//! `call_guest`. Uses `crate::android::system_calls` for the default Android hook table.
//!
//! Main parts, in order: `PlatformHooks`, the default `ANDROID` hooks, thread-local Android rule
//! overrides (`with_android_rules`, `GuestRules`), and platform selection (`set_platform`, `platform`).

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use super::stubs::linux_native_syscall;
use super::{Handler, Uc};

/// What differs between the systems a guest program was built for.
pub struct PlatformHooks {
    pub name: &'static str,
    /// Handler for the stand-in named `name` (`None`: returns 0 and is listed as missing).
    pub resolve_stub: fn(&str) -> Option<Handler>,
    /// Direct system call from translated guest code; resumes at `resume` (bit 0 = Thumb).
    pub syscall: fn(&mut Uc, u32),
    /// Value read from TPIDRURO for a thread whose runtime block sits at `tls_block`.
    pub thread_pointer: fn(u32) -> u32,
    /// Whether instructions the translator cannot handle may fall back to Unicorn.
    pub unicorn_allowed: bool,
    /// Whether 64-bit arguments pack into adjacent words (Apple APCS) rather than even pairs (EABI).
    pub packed_pairs: bool,
    /// Converts a host (Linux) errno into the guest platform's errno number.
    pub errno_from_host: fn(i32) -> i32,
    /// Resolves an undefined 32-bit ELF library import on non-Android platforms.
    pub library_import: Option<fn(&str, bool, bool, bool) -> u32>,
    /// Makes the guest record a new thread's `pthread_t` points to (`None`: a `pthread_t` is a plain number).
    pub thread_record: Option<fn() -> u32>,
}

/// Android: bionic phone functions, Linux system calls, TPIDRURO equals the TLS block.
pub static ANDROID: PlatformHooks = PlatformHooks {
    name: "Android",
    resolve_stub: crate::android::system_calls::handler_for,
    syscall: linux_native_syscall,
    thread_pointer: same_block,
    unicorn_allowed: true,
    packed_pairs: false,
    errno_from_host: same_errno,
    library_import: None,
    thread_record: None,
};

static PLATFORM: OnceLock<&'static PlatformHooks> = OnceLock::new();
/// Set once a non-Android platform is chosen so Android hot paths skip hook dispatch.
pub(super) static OTHER_PLATFORM: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Active while handling a call from a bionic-built guest ELF library (such as libz) on iOS.
    static ANDROID_RULES: Cell<bool> = const { Cell::new(false) };
}

/// Restores platform rules while nested guest callbacks run from inside an Android-rules handler.
pub(super) struct GuestRules(Option<bool>);

impl GuestRules {
    pub(super) fn enter() -> GuestRules {
        GuestRules(other_platform().then(|| ANDROID_RULES.with(|rules| rules.replace(false))))
    }
}

impl Drop for GuestRules {
    fn drop(&mut self) {
        if let Some(outer) = self.0 {
            ANDROID_RULES.with(|rules| rules.set(outer));
        }
    }
}

/// Whether 64-bit arguments are packed into consecutive words (Apple APCS rule).
#[inline]
pub fn packed_pairs() -> bool {
    OTHER_PLATFORM.load(Ordering::Relaxed) && platform().packed_pairs && !ANDROID_RULES.with(Cell::get)
}

/// Converts a host Linux errno into the guest platform's errno number.
pub fn guest_errno(errno: i32) -> i32 {
    if OTHER_PLATFORM.load(Ordering::Relaxed) && !ANDROID_RULES.with(Cell::get) {
        (platform().errno_from_host)(errno)
    } else {
        errno
    }
}

/// Runs a bionic guest-library handler under Android's argument and errno rules.
pub fn with_android_rules<ResultValue>(work: impl FnOnce() -> ResultValue) -> ResultValue {
    let outer = ANDROID_RULES.with(|rules| rules.replace(true));
    let result = work();
    ANDROID_RULES.with(|rules| rules.set(outer));
    result
}

/// Whether a platform other than Android was chosen.
#[inline]
pub fn other_platform() -> bool {
    OTHER_PLATFORM.load(Ordering::Relaxed)
}

/// Picks the platform before any guest code runs (defaults to Android).
pub fn set_platform(hooks: &'static PlatformHooks) -> Result<(), String> {
    let current = *PLATFORM.get_or_init(|| hooks);
    if !std::ptr::eq(current, hooks) {
        return Err(format!("platform already set to {}", current.name));
    }
    if !std::ptr::eq(hooks, &ANDROID) {
        OTHER_PLATFORM.store(true, Ordering::Relaxed);
    }
    Ok(())
}

pub fn platform() -> &'static PlatformHooks {
    PLATFORM.get_or_init(|| &ANDROID)
}

/// Whether instructions may fall back to Unicorn on this platform.
#[inline]
pub fn unicorn_allowed() -> bool {
    !OTHER_PLATFORM.load(Ordering::Relaxed) || platform().unicorn_allowed
}

fn same_block(tls_block: u32) -> u32 {
    tls_block
}

fn same_errno(errno: i32) -> i32 {
    errno
}
