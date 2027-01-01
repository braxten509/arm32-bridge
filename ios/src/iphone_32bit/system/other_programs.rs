//! What a 32-bit iPhone game asks about other programs, terminals and the files it may open.
//!
//! Apps on an iPhone can't start other programs and have no terminal, so most of these answer with the error an
//! iPhone gives. Old engines carry such calls along (Mono, in Unity games, is built for desktop computers too) and
//! a few of the answers matter at every start: Mono sizes its table of files by `getdtablesize`.
//!
//! Timers and text conversion, which both systems answer alike, are connected here too.
//!
//! Used by `super::register`. Uses the translator's Android functions where both systems answer alike.
//!
//! Main parts, in order: the lists of refused and shared calls, and `register`.

use arm32_bridge::android::system_calls;
use arm32_bridge::engine::runtime::{self, mem, ArgSource, Handler, Ret, Uc};
use arm32_bridge::handler;
use arm32_bridge::translator;

use super::super::function;

const DARWIN_EPERM: u32 = 1;
const DARWIN_ECHILD: u32 = 10;
const DARWIN_ENOTTY: u32 = 25;

/// Starting another program: an app's sandbox doesn't allow it.
const REFUSED: &[&str] = &["fork", "vfork", "execv", "execve", "execvp"];
/// The same, for the calls that give the error number itself back.
const REFUSED_BY_NUMBER: &[&str] = &["posix_spawn", "posix_spawnp"];
/// Waiting for a program it started: there is none.
const WITHOUT_CHILDREN: &[&str] = &["wait", "wait3", "wait4", "waitpid"];
/// Settings of a terminal: none of the game's files is one.
const WITHOUT_TERMINAL: &[&str] = &["tcgetattr", "tcsetattr", "tcflush", "tcdrain", "tcflow", "tcsendbreak"];
/// Calls with the same arguments and answers on both systems.
const SHARED: &[&str] = &[
    "div",
    "getdtablesize",
    "getpriority",
    "setpriority",
    "getprotobyname",
    "getprotobynumber",
    "getitimer",
    "setitimer",
    "iconv",
    "iconv_close",
    "iconv_open",
];

/// Registers them all, and `sys_icache_invalidate`, which tells that code in memory was rewritten.
pub(super) fn register() {
    for &name in SHARED {
        let shared = system_calls::handler_for(name).unwrap_or_else(|| panic!("no Android handler for {name}"));
        function(name, shared);
    }
    let refusals: [(&[&str], Handler); 4] = [
        (REFUSED_BY_NUMBER, |_uc, _args| Ret::U32(DARWIN_EPERM)),
        (REFUSED, |uc, _args| fail(uc, DARWIN_EPERM)),
        (WITHOUT_CHILDREN, |uc, _args| fail(uc, DARWIN_ECHILD)),
        (WITHOUT_TERMINAL, |uc, _args| fail(uc, DARWIN_ENOTTY)),
    ];
    for (names, refusal) in refusals {
        for &name in names {
            function(name, refusal);
        }
    }
    function(
        "sys_icache_invalidate",
        handler!(|uc, args| {
            let (start, length) = (args.u32(), args.u32());
            let end = start.saturating_add(length);
            runtime::note_code_change(start, end);
            translator::invalidate(uc, start, end);
            Ret::Void
        })
        .unwrap(),
    );
}

fn fail(uc: &Uc, error: u32) -> Ret {
    mem().write_u32(uc.get_data().errno_slot, error);
    Ret::U32(u32::MAX)
}
