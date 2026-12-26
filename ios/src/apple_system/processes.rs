//! Calls about processes and people's accounts that have one plain answer inside an iPhone's sandbox.
//!
//! Used by `super::register`. Uses `super::{user_accounts, set_host_errno}`, `crate::loader::
//! symbols` and the host's `libc`.
//!
//! An app can start no other program (`crate::apple_system::extra` refuses that), so it has no
//! children to wait for. It is alone in its process group, and its parent is the system's first
//! process.
//!
//! Main parts, in order: `register`, waiting for children, settings for programs never started,
//! numbers of processes, accounts, and random bytes.

use libc::c_char;

use crate::apple_system::set_host_errno;
use crate::apple_system::user_accounts::MOBILE_ID;
use crate::loader::symbols::{lasting_text, Registry};

/// `CS_OPS_STATUS`, and `CS_VALID | CS_HARD | CS_KILL | CS_ENFORCEMENT`.
const STATE_FLAGS: u32 = 0;
const STORE_APP_FLAGS: u32 = 0x1301;
const ACCOUNT_NAME: &str = "mobile";
/// The system's first process, every app's parent.
const FIRST_PROCESS: i32 = 1;
/// `getentropy` gives at most this many bytes.
const MOST_ENTROPY: usize = 256;

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "wait": no_children, "wait3": no_children, "wait4": no_children, "waitid": no_children,
        "waitpid": no_children, "pclose": no_children, "execl": not_allowed, "execle": not_allowed,
        "execlp": not_allowed, "execvP": not_allowed, "posix_spawnattr_init": make_settings,
        "posix_spawnattr_destroy": succeed, "posix_spawnattr_setflags": succeed, "posix_spawnattr_getflags": no_flags,
        "posix_spawnattr_setpgroup": succeed, "posix_spawnattr_setsigdefault": succeed,
        "posix_spawnattr_setsigmask": succeed, "posix_spawn_file_actions_init": make_settings,
        "posix_spawn_file_actions_destroy": succeed, "posix_spawn_file_actions_addopen": succeed,
        "posix_spawn_file_actions_addclose": succeed, "posix_spawn_file_actions_adddup2": succeed,
        "posix_spawn_file_actions_addinherit_np": succeed, "getppid": parent, "getpgrp": own_number,
        "getpgid": group_of, "getsid": group_of, "setpgid": set_group, "setpgrp": own_number, "setsid": not_allowed,
        "tcgetpgrp": no_terminal, "tcsetpgrp": no_terminal, "daemon": not_allowed, "issetugid": succeed,
        "getgroups": groups, "getlogin": account_name, "getlogin_r": account_name_into, "getusershell": no_text,
        "setusershell": succeed, "endusershell": succeed, "getdomainname": empty_text, "gethostid": no_text,
        "gethostuuid": not_allowed, "getentropy": random_bytes, "sandbox_init": not_allowed, "brk": no_memory,
        "sbrk": no_memory, "crypt": no_text, "encrypt": succeed, "setkey": succeed, "ttyname": no_text,
        "ttyname_r": no_terminal_number, "proc_name": no_text, "proc_pidinfo": no_text, "proc_pidpath": no_text,
        "csops": signing_facts, "getgrouplist": groups_of,
    );
}

extern "C" fn succeed() -> i32 {
    0
}

extern "C" fn no_text() -> usize {
    0
}

fn failed(error: i32) -> i32 {
    set_host_errno(error);
    -1
}

extern "C" fn not_allowed() -> i32 {
    failed(libc::EPERM)
}

extern "C" fn no_memory() -> isize {
    failed(libc::ENOMEM) as isize
}

// ----- Children -----

extern "C" fn no_children() -> i32 {
    failed(libc::ECHILD)
}

/// `posix_spawnattr_init` and its like: one pointer's room, which nothing here ever looks at.
unsafe extern "C" fn make_settings(out: *mut usize) -> i32 {
    *out = 0;
    0
}

unsafe extern "C" fn no_flags(_settings: usize, out: *mut i16) -> i32 {
    *out = 0;
    0
}

// ----- Numbers -----

extern "C" fn parent() -> i32 {
    FIRST_PROCESS
}

extern "C" fn own_number() -> i32 {
    unsafe { libc::getpid() }
}

extern "C" fn group_of(process: i32) -> i32 {
    if process == 0 || process == own_number() {
        own_number()
    } else {
        failed(libc::ESRCH)
    }
}

extern "C" fn set_group(process: i32, group: i32) -> i32 {
    let is_own = |number: i32| number == 0 || number == own_number();
    if is_own(process) && is_own(group) {
        0
    } else {
        not_allowed()
    }
}

/// `csops`: what the system knows of a program's signature. Only the state flags have an answer,
/// those of any app from the store; the rest fails as for a program without them.
unsafe extern "C" fn signing_facts(process: i32, operation: u32, out: *mut u32, size: usize) -> i32 {
    if process != 0 && process != own_number() {
        return failed(libc::ESRCH);
    }
    if operation != STATE_FLAGS || out.is_null() || size < size_of::<u32>() {
        return failed(libc::EINVAL);
    }
    *out = STORE_APP_FLAGS;
    0
}

extern "C" fn no_terminal() -> i32 {
    failed(libc::ENOTTY)
}

extern "C" fn no_terminal_number() -> i32 {
    crate::apple_system::io::apple_errno(libc::ENOTTY)
}

// ----- Accounts -----

unsafe extern "C" fn groups(room: i32, out: *mut u32) -> i32 {
    if room > 0 {
        *out = MOBILE_ID;
    }
    1
}

/// The groups of a person: just `base`, the one the caller names itself.
unsafe extern "C" fn groups_of(_name: *const c_char, base: i32, out: *mut i32, count: *mut i32) -> i32 {
    if *count < 1 {
        return -1;
    }
    *out = base;
    *count = 1;
    0
}

extern "C" fn account_name() -> usize {
    lasting_text(ACCOUNT_NAME)
}

unsafe extern "C" fn account_name_into(out: *mut c_char, room: usize) -> i32 {
    if room <= ACCOUNT_NAME.len() {
        return crate::apple_system::io::apple_errno(libc::ERANGE);
    }
    std::ptr::copy_nonoverlapping(ACCOUNT_NAME.as_ptr(), out.cast(), ACCOUNT_NAME.len());
    *out.add(ACCOUNT_NAME.len()) = 0;
    0
}

unsafe extern "C" fn empty_text(out: *mut c_char, room: i32) -> i32 {
    if room <= 0 {
        return failed(libc::EINVAL);
    }
    *out = 0;
    0
}

// ----- Random bytes -----

unsafe extern "C" fn random_bytes(out: *mut u8, count: usize) -> i32 {
    if count > MOST_ENTROPY {
        return failed(libc::EIO);
    }
    crate::apple_system::extra::fill_entropy(out, count)
}
