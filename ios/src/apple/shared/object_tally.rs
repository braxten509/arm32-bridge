//! A debugging help: how many objects of each class a game makes, and how its memory grows.
//!
//! Used by `crate::apple_objects::runtime`, which notes every new object. Uses that module for the
//! names. Off unless `IOS_COUNT_OBJECTS` gives the seconds between two lists in the log.
//!
//! Main parts, in order: `note`, the list of what was made since the last one, and `memory_in_use`.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use crate::apple_objects::runtime::lock;

/// How many classes a list names.
const NAMED_CLASSES: usize = 16;
const BYTES_IN_MEGABYTE: u64 = 1 << 20;

/// New objects per class since the last list.
static MADE: Mutex<Option<HashMap<usize, u64>>> = Mutex::new(None);

/// Notes a new object of `class`.
#[inline]
pub fn note(class: usize) {
    static WANTED: OnceLock<bool> = OnceLock::new();
    if *WANTED.get_or_init(begin) {
        let mut made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
        *made.get_or_insert_default().entry(class).or_default() += 1;
    }
}

/// Starts the thread that writes the lists, if they are wanted.
fn begin() -> bool {
    let wanted = std::env::var("IOS_COUNT_OBJECTS").ok();
    let Some(seconds) = wanted.and_then(|text| text.parse().ok()).filter(|&seconds| seconds > 0) else {
        return false;
    };
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(seconds));
        write_list(seconds);
    });
    true
}

fn write_list(seconds: u64) {
    let made = MADE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .unwrap_or_default();
    let all: u64 = made.values().sum();
    let mut made: Vec<(usize, u64)> = made.into_iter().collect();
    made.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
    let names: Vec<String> = made
        .iter()
        .take(NAMED_CLASSES)
        .map(|&(class, count)| format!("{} {count}", lock().class_name(class)))
        .collect();
    crate::log!(
        "objects made in {seconds} s: {all} ({}); memory in use {} MB",
        names.join(", "),
        memory_in_use() / BYTES_IN_MEGABYTE
    );
}

/// The memory this process really uses, in bytes; 0 when the system does not say.
fn memory_in_use() -> u64 {
    let pages = std::fs::read_to_string("/proc/self/statm").ok();
    let pages = pages.and_then(|text| text.split_whitespace().nth(1)?.parse::<u64>().ok());
    // SAFETY: a plain question to the system.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
    pages.unwrap_or(0) * page
}
