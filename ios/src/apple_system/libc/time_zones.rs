//! `tzname`, `tzset` and `ctime_r`.
//!
//! Used by `super::register`. Uses `crate::apple_system::extra` (the game's environment),
//! `crate::loader::{symbols, varargs}` and the host's time zone functions.
//!
//! The game gets the host's own `tzname` array, so it changes whenever the host's local
//! time functions reload the zone, as Apple's does.
//!
//! An iPhone app's `tzset` follows a `TZ` the app set itself. The app's environment is kept
//! apart from the host's, so `tzset` carries that one variable over.
//!
//! Main parts, in order: the host declarations, `register`, `tzset`, and the `TZ` handover.

use crate::loader::symbols::Registry;
use crate::loader::varargs;
use libc::c_char;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::sync::Mutex;

extern "C" {
    static mut tzname: [*mut c_char; 2];
    fn tzset();
    fn ctime_r(time: *const libc::time_t, buffer: *mut c_char) -> *mut c_char;
}

/// The host's own `TZ` (or its absence), kept while the game's stands in for it.
static HOST_ZONE: Mutex<Option<Option<OsString>>> = Mutex::new(None);

pub(super) fn register(registry: &mut Registry) {
    registry.data("tzname", std::ptr::addr_of!(tzname) as usize);
    registry.function("tzset", reload_zone as usize);
    registry.function("ctime_r", ctime_r as usize);
}

extern "C" fn reload_zone() {
    hand_over_game_zone();
    unsafe { tzset() };
}

/// Puts the game's `TZ` into the host's environment, or the host's own back once
/// the game has removed it. Does nothing for a game that never sets one.
fn hand_over_game_zone() {
    let game = crate::apple_system::extra::ios_getenv(c"TZ".as_ptr()) as *const c_char;
    let mut kept = HOST_ZONE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !game.is_null() {
        kept.get_or_insert_with(|| std::env::var_os("TZ"));
        let value = unsafe { varargs::null_terminated_bytes(game) };
        let value = OsStr::from_bytes(value);
        // Only when it changed: other threads may be reading the host's environment.
        if std::env::var_os("TZ").as_deref() != Some(value) {
            std::env::set_var("TZ", value);
        }
    } else if let Some(host) = kept.take() {
        match host {
            Some(value) => std::env::set_var("TZ", value),
            None => std::env::remove_var("TZ"),
        }
    }
}
