//! Missing-function trap stubs that report calls to unimplemented Apple imports.
//!
//! Used by `super::load` (to bind unknown functions), `super::report` (to list missing hits),
//! and `ios/src/main.rs` (`KEEP_GOING`). Uses ARM64 assembly trampolines and
//! `super::{load, missing_answers, report}`.
//!
//! Main parts, in order: `KEEP_GOING` flag, missing-call table, ARM64 trap entry, `hits` query,
//! and `StubPage` executable code generator.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use arm32_bridge::engine::missing_list;

use super::missing_answers;

const STUB_WORDS: usize = 6;
/// How a call of the C library says it failed; `errno` tells why.
const NOT_IMPLEMENTED: i64 = -1;

pub static KEEP_GOING: AtomicBool = AtomicBool::new(false);

static MISSING: Mutex<Missing> = Mutex::new(Missing {
    names: Vec::new(),
    hits: BTreeMap::new(),
});

struct Missing {
    /// Each missing function and what it answers.
    names: Vec<(String, i64)>,
    hits: BTreeMap<String, u64>,
}

/// Code region holding the stubs, filled at load time.
pub struct StubPage {
    base: *mut u32,
    capacity: usize,
    used: usize,
}

std::arch::global_asm!(
    ".globl ios_missing_entry",
    ".p2align 2",
    "ios_missing_entry:",
    "stp x29, x30, [sp, #-16]!",
    "mov x29, sp",
    "mov x0, x16",
    "mov x1, x30",
    "bl ios_missing_called",
    // The game may expect a number with a fraction, a rectangle or two words: all zero.
    "mov x1, xzr",
    "movi v0.2d, #0",
    "movi v1.2d, #0",
    "movi v2.2d, #0",
    "movi v3.2d, #0",
    "ldp x29, x30, [sp], #16",
    "ret",
);

extern "C" {
    fn ios_missing_entry();
}

/// Every missing function reached so far, with call counts.
pub fn hits() -> Vec<(String, u64)> {
    // Waits briefly only: a crash report must not hang on a lock the crashed code held.
    let Some(missing) = (0..100).find_map(|_| match MISSING.try_lock() {
        Ok(guard) => Some(guard),
        Err(std::sync::TryLockError::Poisoned(poison)) => Some(poison.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => {
            std::thread::sleep(std::time::Duration::from_millis(2));
            None
        }
    }) else {
        return Vec::new();
    };
    missing
        .hits
        .iter()
        .map(|(name, count)| (name.clone(), *count))
        .collect()
}

impl StubPage {
    pub fn new(capacity: usize) -> StubPage {
        let bytes = (capacity * STUB_WORDS * 4 + 0xFFFF) & !0xFFFF;
        let base = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                bytes,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        assert!(
            base != libc::MAP_FAILED,
            "can't reserve memory for missing-function stubs"
        );
        StubPage {
            base: base as *mut u32,
            capacity,
            used: 0,
        }
    }

    /// Makes a stub that reports `name` when called.
    pub fn stub(&mut self, name: &str) -> usize {
        assert!(self.used < self.capacity, "too many missing functions");
        let index = {
            let mut missing = MISSING.lock().unwrap();
            missing.names.push((name.to_string(), missing_answers::answer_of(name)));
            missing.names.len() - 1
        };
        assert!(index < 1 << 32);
        let low = (index & 0xFFFF) as u32;
        let high = ((index >> 16) & 0xFFFF) as u32;
        let target = ios_missing_entry as usize as u64;
        unsafe {
            let code = self.base.add(self.used * STUB_WORDS);
            code.add(0).write(0xD280_0010 | (low << 5)); // movz x16, #low
            code.add(1).write(0xF2A0_0010 | (high << 5)); // movk x16, #high, lsl 16
            code.add(2).write(0x5800_0051); // ldr x17, #8
            code.add(3).write(0xD61F_0220); // br x17
            code.add(4).write(target as u32);
            code.add(5).write((target >> 32) as u32);
            self.used += 1;
            code as usize
        }
    }

    /// Turns the stubs into runnable code.
    pub fn seal(&self) {
        let bytes = (self.capacity * STUB_WORDS * 4 + 0xFFFF) & !0xFFFF;
        unsafe {
            super::load::clear_cache(self.base as usize, self.base as usize + bytes);
            libc::mprotect(self.base as *mut _, bytes, libc::PROT_READ | libc::PROT_EXEC);
        }
    }
}

#[no_mangle]
extern "C" fn ios_missing_called(index: usize, return_address: usize) -> usize {
    let (name, answer) = {
        let mut missing = MISSING.lock().unwrap();
        let (name, answer) = missing
            .names
            .get(index)
            .cloned()
            .unwrap_or_else(|| (format!("#{index}"), 0));
        *missing.hits.entry(name.clone()).or_default() += 1;
        (name, answer)
    };
    let place = super::load::describe_address(return_address);
    missing_list::called("function", &name, || place.clone());
    if KEEP_GOING.load(Ordering::Relaxed) {
        if first_hit(&name) {
            crate::log!("missing function {name} (called from {place}), returning {answer}");
        }
        if answer == NOT_IMPLEMENTED {
            crate::apple_system::set_host_errno(libc::ENOSYS);
        }
        return answer as usize;
    }
    crate::log!("STOP: missing function {name} (called from {place})");
    super::report::finish(1);
}

fn first_hit(name: &str) -> bool {
    MISSING.lock().unwrap().hits.get(name).copied() == Some(1)
}
