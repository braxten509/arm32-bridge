//! Apple System Log (`asl_*`) and `syslog`: the older logging calls.
//!
//! Registered by `super::register`. Uses `super::message_format`, `super::keeping_errno`,
//! `crate::apple_system::libc::variadic!`, and `crate::loader`.
//!
//! As on an iPhone, a client's filter decides which messages reach the system log (our log),
//! while files added with `asl_add_log_file` get every level, one `ASL_MSG_FMT_STD` line each.
//! A file that cannot be written is dropped, as Apple's library drops it.
//!
//! `syslog` follows Apple's: `openlog`, `closelog`, and `setlogmask` share one state with it,
//! and opening starts again with every level wanted.
//!
//! Main parts, in order: levels and options, the two states, `register`, the `asl_*` entry
//! points, the `syslog` ones, and helpers that build and write lines.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::keeping_errno;
use super::message_format::{format_message, Source};
use crate::loader::symbols::Registry;
use crate::loader::varargs;

/// Level names, by `ASL_LEVEL_*` number (the same numbers as `syslog`'s priorities).
const LEVEL_NAMES: [&str; 8] = [
    "Emergency",
    "Alert",
    "Critical",
    "Error",
    "Warning",
    "Notice",
    "Info",
    "Debug",
];
const LEVEL_DEBUG: i32 = 7;
/// The bits of a `syslog` priority that hold the level; the rest name the facility.
const PRIORITY_LEVEL_MASK: i32 = 7;
/// The bits of a filter that stand for levels.
const FILTER_LEVELS: i32 = 0xff;
/// A new `asl` client's filter: everything up to Notice.
const DEFAULT_FILTER: i32 = 0x3f;
/// `asl_open` option: also write every message to standard error.
const ASL_OPTION_STANDARD_ERROR: u32 = 1;
/// `openlog` option `LOG_PERROR`: the same for `syslog`.
const LOG_PERROR: i32 = 0x20;
const STANDARD_ERROR: i32 = 2;
/// The handle that means the process's shared `asl` client (a NULL `aslclient`).
const SHARED_CLIENT: usize = 0;
/// The name a phone gives itself (what `gethostname` answers).
const HOST_NAME: &str = "iPhone";
const MONTH_NAMES: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

struct Client {
    name: String,
    filter: i32,
    files: Vec<i32>,
}

/// What `openlog` and `setlogmask` set and `syslog` uses.
struct SystemLog {
    open: bool,
    /// The name given to `openlog`; without one the program's name is used.
    name: Option<String>,
    options: i32,
    mask: i32,
}

struct Clients {
    live: Option<HashMap<usize, Client>>,
    last_handle: usize,
}

static CLIENTS: Mutex<Clients> = Mutex::new(Clients {
    live: None,
    last_handle: SHARED_CLIENT,
});
static SYSTEM_LOG: Mutex<SystemLog> = Mutex::new(SystemLog {
    open: false,
    name: None,
    options: 0,
    mask: 0,
});

pub(super) fn register(registry: &mut Registry) {
    registry.function("asl_open", asl_open as usize);
    registry.function("asl_close", asl_close as usize);
    registry.function("asl_set_filter", asl_set_filter as usize);
    registry.function("asl_add_log_file", asl_add_log_file as usize);
    registry.function("asl_log", ios_asl_log as usize);
    registry.function("openlog", openlog as usize);
    registry.function("closelog", closelog as usize);
    registry.function("setlogmask", setlogmask as usize);
    registry.function("syslog", ios_syslog as usize);
    registry.function("vsyslog", vsyslog as usize);
}

extern "C" fn asl_open(name: *const libc::c_char, _facility: *const libc::c_char, options: u32) -> usize {
    let mut client = new_client();
    if !name.is_null() {
        client.name = text_of(name);
    }
    if options & ASL_OPTION_STANDARD_ERROR != 0 && is_open(STANDARD_ERROR) {
        client.files.push(STANDARD_ERROR);
    }
    let mut clients = clients();
    clients.last_handle += 1;
    let handle = clients.last_handle;
    clients.live.get_or_insert_with(HashMap::new).insert(handle, client);
    handle
}

extern "C" fn asl_close(handle: usize) {
    if handle != SHARED_CLIENT {
        if let Some(live) = clients().live.as_mut() {
            live.remove(&handle);
        }
    }
}

/// Returns the filter that was in place before, or -1 for a client that is not open.
extern "C" fn asl_set_filter(handle: usize, filter: i32) -> i32 {
    with_client(handle, |client| std::mem::replace(&mut client.filter, filter)).unwrap_or(-1)
}

/// Like Apple's, takes any descriptor; one that cannot be written shows up in `asl_log`.
extern "C" fn asl_add_log_file(handle: usize, descriptor: i32) -> i32 {
    let added = with_client(handle, |client| {
        if !client.files.contains(&descriptor) {
            client.files.push(descriptor);
        }
    });
    if added.is_some() {
        0
    } else {
        -1
    }
}

crate::apple_system::libc::variadic!(ios_asl_log, 4, ios_asl_log_impl);

/// `asl_log(client, message, level, format, ...)`. The message object only carries extra
/// keys, and nothing registered here makes one.
#[no_mangle]
pub(super) unsafe extern "C" fn ios_asl_log_impl(
    handle: usize,
    _message: usize,
    level: i32,
    format: *const libc::c_char,
    arguments: *const u64,
) -> i32 {
    let mut status = 0;
    keeping_errno(|saved_errno| {
        // The client is let go of before writing: our log runs other code.
        let found = with_client(handle, |client| {
            (client.name.clone(), client.filter, client.files.clone())
        });
        let Some((name, filter, files)) = found.filter(|_| !format.is_null()) else {
            status = -1;
            return;
        };
        let level = level.clamp(0, LEVEL_DEBUG);
        let to_log = wanted(filter, level);
        if !to_log && files.is_empty() {
            return;
        }
        let text = plain_message(format, arguments, saved_errno);
        let level_name = LEVEL_NAMES[level as usize];
        if to_log {
            crate::log!("asl {name} <{level_name}>: {text}");
        }
        let line = file_line(&name, level_name, &text);
        for descriptor in files {
            if !write_all(descriptor, line.as_bytes()) {
                with_client(handle, |client| client.files.retain(|&file| file != descriptor));
                // Apple does not count a broken standard error as a failure.
                if descriptor != STANDARD_ERROR {
                    status = -1;
                }
            }
        }
    });
    status
}

extern "C" fn openlog(name: *const libc::c_char, options: i32, _facility: i32) {
    let name = (!name.is_null()).then(|| text_of(name));
    *system_log() = SystemLog {
        open: true,
        name,
        options,
        mask: FILTER_LEVELS,
    };
}

extern "C" fn closelog() {
    let mut state = system_log();
    state.open = false;
    state.name = None;
    state.options = 0;
}

/// Returns the mask that was in place; a mask of 0 only asks. Before anything is logged Apple
/// hands the mask to the shared `asl` client, and that client's filter is what comes back.
extern "C" fn setlogmask(mask: i32) -> i32 {
    let (open, previous) = {
        let mut state = system_log();
        if mask == 0 {
            return state.mask;
        }
        (state.open, std::mem::replace(&mut state.mask, mask))
    };
    if open {
        previous
    } else {
        asl_set_filter(SHARED_CLIENT, mask)
    }
}

crate::apple_system::libc::variadic!(ios_syslog, 2, ios_syslog_impl);

#[no_mangle]
unsafe extern "C" fn ios_syslog_impl(priority: i32, format: *const libc::c_char, arguments: *const u64) {
    vsyslog(priority, format, arguments);
}

/// Apple's `va_list` is a pointer to the same 8-byte slots as a variadic call's.
extern "C" fn vsyslog(priority: i32, format: *const libc::c_char, arguments: *const u64) {
    let level = priority & PRIORITY_LEVEL_MASK;
    let (name, options) = {
        let mut state = system_log();
        if !state.open {
            state.open = true;
            state.mask = FILTER_LEVELS;
        }
        // A level that is not wanted is dropped before any argument is read.
        if format.is_null() || !wanted(state.mask, level) {
            return;
        }
        (state.name.clone(), state.options)
    };
    let name = name.unwrap_or_else(|| new_client().name);
    keeping_errno(|saved_errno| {
        let text = plain_message(format, arguments, saved_errno);
        let level_name = LEVEL_NAMES[level as usize];
        crate::log!("syslog {name} <{level_name}>: {text}");
        if options & LOG_PERROR != 0 {
            write_all(STANDARD_ERROR, file_line(&name, level_name, &text).as_bytes());
        }
    });
}

/// Whether a filter lets a level through; an empty filter lets everything through.
fn wanted(filter: i32, level: i32) -> bool {
    filter & FILTER_LEVELS == 0 || filter & (1 << level) != 0
}

/// The message of an `asl` or `syslog` call, without a closing newline.
fn plain_message(format: *const libc::c_char, arguments: *const u64, saved_errno: i32) -> String {
    let format = unsafe { varargs::null_terminated_bytes(format) };
    let source = Source::variadic(arguments);
    let mut text = format_message(format, source, saved_errno, false);
    if text.ends_with('\n') {
        text.pop();
    }
    text
}

fn text_of(pointer: *const libc::c_char) -> String {
    String::from_utf8_lossy(unsafe { varargs::null_terminated_bytes(pointer) }).into_owned()
}

fn new_client() -> Client {
    let name = crate::loader::try_loaded()
        .and_then(|loaded| loaded.path.rsplit('/').next())
        .unwrap_or("game");
    Client {
        name: name.to_string(),
        filter: DEFAULT_FILTER,
        files: Vec::new(),
    }
}

fn clients() -> MutexGuard<'static, Clients> {
    CLIENTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn system_log() -> MutexGuard<'static, SystemLog> {
    SYSTEM_LOG.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Works on an open client; the shared one is made the first time it is used.
fn with_client<Answer>(handle: usize, work: impl FnOnce(&mut Client) -> Answer) -> Option<Answer> {
    let mut clients = clients();
    let live = clients.live.get_or_insert_with(HashMap::new);
    if handle == SHARED_CLIENT {
        Some(work(live.entry(handle).or_insert_with(new_client)))
    } else {
        live.get_mut(&handle).map(work)
    }
}

/// "Mmm dd hh:mm:ss host sender[pid] <Level>: message", with extra lines indented by a tab
/// as Apple's safe text encoding does.
fn file_line(sender: &str, level_name: &str, text: &str) -> String {
    let mut now: libc::time_t = 0;
    let mut parts: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::time(&mut now);
        libc::localtime_r(&now, &mut parts);
    }
    let message = text.replace('\u{8}', "^H").replace(['\n', '\r'], "\n\t");
    format!(
        "{} {:>2} {:02}:{:02}:{:02} {HOST_NAME} {sender}[{}] <{level_name}>: {message}\n",
        MONTH_NAMES[parts.tm_mon as usize % MONTH_NAMES.len()],
        parts.tm_mday,
        parts.tm_hour,
        parts.tm_min,
        parts.tm_sec,
        std::process::id(),
    )
}

fn is_open(descriptor: i32) -> bool {
    descriptor >= 0 && unsafe { libc::fcntl(descriptor, libc::F_GETFD) } >= 0
}

/// Writes all of `bytes`; false when the descriptor cannot take them.
fn write_all(descriptor: i32, mut bytes: &[u8]) -> bool {
    while !bytes.is_empty() {
        let written = unsafe { libc::write(descriptor, bytes.as_ptr().cast(), bytes.len()) };
        if written > 0 {
            bytes = &bytes[written as usize..];
        } else if written == 0 || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return false;
        }
    }
    true
}
