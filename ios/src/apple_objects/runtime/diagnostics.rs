//! Missing-method reporting and `IOS_TRACE_MESSAGES` diagnostic message tracing.
//!
//! Used by `runtime::dispatch`, `loader::report` (via `missing_methods`), and the 32-bit
//! bridge (`note_missing_method`, `message_trace_on`, `traced_message_text`). Uses
//! `super::{lock, runtime}` and `crate::loader::{describe_address, report, trap}`.
//!
//! Main parts, in order: tracing and lock-retry constants, public missing-method counters,
//! crate-internal message-trace switches, internal missing-method/trace helpers, and the
//! zero-return stand-in handler.

use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock, TryLockError};
use std::time::Duration;

use arm32_bridge::engine::missing_list;
use rustc_hash::FxHashMap as HashMap;

use super::{lock, runtime, Class, Imp, Sel};

const MISSING_LOCK_RETRIES: usize = 100;
const MISSING_LOCK_WAIT_MILLIS: u64 = 2;

/// How many times one message is logged before it is left out.
pub(super) const TRACE_LIMIT: u32 = 50;

/// Counts a call to a method nobody has (named like "-[Class selector]");
/// says whether it is the first.
pub fn note_missing_method(text: &str) -> bool {
    let first = {
        let mut runtime = lock();
        let count = runtime.missing_methods.entry(text.to_string()).or_default();
        *count += 1;
        *count == 1
    };
    missing_list::called("method", text, String::new);
    first
}

/// Methods asked for that don't exist. Gives nothing if the runtime is busy
/// (a crash report must not wait on a lock the crashed code held).
pub fn missing_methods() -> Vec<(String, u64)> {
    let Some(runtime) = (0..MISSING_LOCK_RETRIES).find_map(|_| match runtime().try_lock() {
        Ok(guard) => Some(guard),
        Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(TryLockError::WouldBlock) => {
            std::thread::sleep(Duration::from_millis(MISSING_LOCK_WAIT_MILLIS));
            None
        }
    }) else {
        return Vec::new();
    };
    let mut list: Vec<_> = runtime
        .missing_methods
        .iter()
        .map(|(method_name, count)| (method_name.clone(), *count))
        .collect();
    list.sort();
    list
}

/// Whether the test switch IOS_TRACE_MESSAGES is set at all (a caller with
/// work to do before asking for the message's text checks this first).
pub(crate) fn message_trace_on() -> bool {
    message_trace().is_some()
}

/// The "-[Class selector]" text of a message, when the test switch wants it
/// logged. The 32-bit bridge asks for the same text with the guest class's
/// name, so one switch traces both kinds of game.
pub(crate) fn traced_message_text(class: &str, is_class: bool, selector: &str) -> Option<String> {
    let pattern = message_trace()?;
    let text = format!("{}[{class} {selector}]", if is_class { "+" } else { "-" });
    trace_wants(pattern, TRACE_LIMIT, &text).then_some(text)
}

pub(super) fn missing_method(class: Class, receiver_is_class: bool, selector: Sel, caller: usize) -> Imp {
    let (text, first) = {
        let mut runtime = lock();
        let class_name = runtime.class_name(class);
        let text = format!(
            "{}[{} {}]",
            if receiver_is_class { "+" } else { "-" },
            class_name,
            runtime.sel_name(selector)
        );
        let count = runtime.missing_methods.entry(text.clone()).or_default();
        *count += 1;
        (text, *count == 1)
    };
    let place = if caller == 0 {
        "our own code".to_string()
    } else {
        crate::loader::describe_address(caller)
    };
    missing_list::called("method", &text, || place.clone());
    if crate::loader::trap::KEEP_GOING.load(Ordering::Relaxed) {
        if first {
            crate::log!("missing method {text} (called from {place}), returning 0");
        }
        return missing_method_returns_zero as usize;
    }
    crate::log!("STOP: missing method {text} (called from {place})");
    crate::log!("  call chain:{}", crate::loader::report::call_chain());
    crate::loader::report::finish(1);
}

/// Test switch IOS_TRACE_MESSAGES=<pattern>: logs the game's messages whose
/// "-[Class selector]" matches the pattern (each one up to 50 times), to see
/// what a game asks for at a point where it stops going on.
pub(super) fn message_trace() -> Option<&'static regex::Regex> {
    static TRACE: OnceLock<Option<regex::Regex>> = OnceLock::new();
    TRACE
        .get_or_init(|| {
            let pattern = std::env::var("IOS_TRACE_MESSAGES")
                .ok()
                .filter(|value| !value.is_empty())?;
            match regex::Regex::new(&pattern) {
                Ok(regex) => Some(regex),
                Err(error) => {
                    crate::log!("IOS_TRACE_MESSAGES: not a pattern ({error})");
                    None
                }
            }
        })
        .as_ref()
}

/// Whether `text` is the next message to log: the pattern names it and this
/// exact message has not been logged `limit` times yet.
pub(super) fn trace_wants(pattern: &regex::Regex, limit: u32, text: &str) -> bool {
    static COUNTS: Mutex<Option<HashMap<String, u32>>> = Mutex::new(None);
    if !pattern.is_match(text) {
        return false;
    }
    let mut counts = COUNTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let count = counts
        .get_or_insert_with(HashMap::default)
        .entry(text.to_string())
        .or_default();
    *count += 1;
    *count <= limit
}

pub(super) fn trace_message(pattern: &regex::Regex, isa: Class, is_class: bool, selector: Sel, caller: usize) {
    let text = {
        let runtime = lock();
        format!(
            "{}[{} {}]",
            if is_class { "+" } else { "-" },
            runtime.class_name(isa),
            runtime.sel_name(selector)
        )
    };
    if !trace_wants(pattern, TRACE_LIMIT, &text) {
        return;
    }
    crate::log!("message {text} from {}", crate::loader::describe_address(caller));
}

extern "C" fn missing_method_returns_zero() -> usize {
    0
}
