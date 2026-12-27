//! Which network the phone has, as far as the game may know, and waking what waits for one.
//!
//! Used by `reachability`, `network::path_monitor`, `media::web::session_transfer` and
//! `crate::loader::android` (which tells it of changes). Uses the offline vault's mode.
//!
//! Main parts, in order: `Path`, the kept state, `current`, `update`, and waiting for a change.

use std::sync::{Condvar, Mutex};
use std::time::Duration;

use gamebridge_offline::{global_mode, OfflineMode};

#[cfg(target_os = "android")]
use super::{network, reachability};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Path {
    #[default]
    Unavailable,
    Wifi,
    Cellular,
    #[cfg(target_os = "android")]
    Wired,
    #[cfg(target_os = "android")]
    Other,
}

#[derive(Default)]
struct Network {
    phone: Path,
    #[cfg(target_os = "android")]
    effective: Path,
    revision: u64,
}

static NETWORK: Mutex<Network> = Mutex::new(Network {
    phone: Path::Unavailable,
    #[cfg(target_os = "android")]
    effective: Path::Unavailable,
    revision: 0,
});
static CHANGED: Condvar = Condvar::new();

fn effective(phone: Path) -> Path {
    if global_mode() != OfflineMode::Record {
        return Path::Unavailable;
    }
    if cfg!(target_os = "android") {
        phone
    } else {
        Path::Wifi
    }
}

pub(crate) fn current() -> Path {
    effective(NETWORK.lock().unwrap_or_else(|closed| closed.into_inner()).phone)
}

#[cfg(target_os = "android")]
pub(crate) fn update(phone: Option<Path>) {
    {
        let mut state = NETWORK.lock().unwrap_or_else(|closed| closed.into_inner());
        if let Some(phone) = phone {
            state.phone = phone;
        }
        let path = effective(state.phone);
        if path == state.effective {
            return;
        }
        state.effective = path;
        state.revision = state.revision.wrapping_add(1);
    }
    CHANGED.notify_all();
    // Resolve callbacks on a game thread, even when Android supplies the change.
    crate::apple::core_data::run_loop::post(crate::apple::core_data::run_loop::Work::Native(Box::new(|| {
        let path = current();
        reachability::changed(path);
        network::path_monitor::changed(path);
    })));
}

pub(crate) fn wait_for_change(duration: Duration, cancelled: impl Fn() -> bool) {
    let state = NETWORK.lock().unwrap_or_else(|closed| closed.into_inner());
    let revision = state.revision;
    let _result = CHANGED.wait_timeout_while(state, duration, |state| {
        state.revision == revision
            && global_mode() == OfflineMode::Record
            && effective(state.phone) == Path::Unavailable
            && !cancelled()
    });
}

pub(crate) fn wake_waiters() {
    // Match the mutex used by wait_for_change so cancellation can't miss its wakeup.
    drop(NETWORK.lock().unwrap_or_else(|closed| closed.into_inner()));
    CHANGED.notify_all();
}
