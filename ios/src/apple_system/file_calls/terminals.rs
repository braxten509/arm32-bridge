//! Terminal calls, answered as on an iPhone, where an app never has a terminal.
//!
//! Used by `super::register`. Uses `crate::loader::symbols` and host `libc`.
//!
//! An app's standard input and output are not terminals and its sandbox lets it open none, so
//! every open descriptor is "not a terminal" (also on the PC, where the host may have one).
//!
//! Main parts, in order: Apple's constants, `register`, and the four entry points.

use crate::apple_system::set_host_errno;
use crate::loader::symbols::Registry;

/// `tcsetattr`'s when-to-apply values (`TCSANOW`, `TCSADRAIN`, `TCSAFLUSH`), without `TCSASOFT`.
const APPLE_LAST_APPLY_ACTION: i32 = 2;
const APPLE_APPLY_SOFT: i32 = 0x10;
/// `tcflush`'s queues: input, output, both.
const APPLE_FLUSH_QUEUES: std::ops::RangeInclusive<i32> = 1..=3;

pub(super) fn register(registry: &mut Registry) {
    registry.function("isatty", ios_isatty as usize);
    registry.function("tcgetattr", ios_tcgetattr as usize);
    registry.function("tcsetattr", ios_tcsetattr as usize);
    registry.function("tcflush", ios_tcflush as usize);
    registry.function("tcdrain", ios_tcdrain as usize);
    registry.function("tcsendbreak", ios_tcsendbreak as usize);
}

/// Sets the error a terminal call gives: a closed descriptor, or one that is no terminal.
fn refuse_terminal_call(descriptor: i32) -> i32 {
    // fcntl sets EBADF itself.
    if unsafe { libc::fcntl(descriptor, libc::F_GETFD) } >= 0 {
        set_host_errno(libc::ENOTTY);
    }
    -1
}

extern "C" fn ios_isatty(descriptor: i32) -> i32 {
    refuse_terminal_call(descriptor);
    0
}

extern "C" fn ios_tcgetattr(descriptor: i32, _settings: *mut u8) -> i32 {
    refuse_terminal_call(descriptor)
}

extern "C" fn ios_tcsetattr(descriptor: i32, action: i32, _settings: *const u8) -> i32 {
    if !(0..=APPLE_LAST_APPLY_ACTION).contains(&(action & !APPLE_APPLY_SOFT)) {
        set_host_errno(libc::EINVAL);
        return -1;
    }
    refuse_terminal_call(descriptor)
}

extern "C" fn ios_tcflush(descriptor: i32, queue: i32) -> i32 {
    if !APPLE_FLUSH_QUEUES.contains(&queue) {
        set_host_errno(libc::EINVAL);
        return -1;
    }
    refuse_terminal_call(descriptor)
}

extern "C" fn ios_tcdrain(descriptor: i32) -> i32 {
    refuse_terminal_call(descriptor)
}

extern "C" fn ios_tcsendbreak(descriptor: i32, _duration: i32) -> i32 {
    refuse_terminal_call(descriptor)
}
