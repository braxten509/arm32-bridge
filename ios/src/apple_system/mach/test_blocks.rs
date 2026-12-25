//! Test helper blocks: copy/dispose counters and closure-backed global blocks.
//!
//! Used by `super::mach_tests`, `crate::apple_system::timers`, and unit tests across `crate::fw/`
//! (`controls`, `operations`, `runloop`, `uikit`). Uses `super::blocks` for `BlockHeader` and
//! block flags, and `crate::loader::symbols::leak` for static test allocations.
//!
//! Main parts, in order: the lock for suspending tests, `Counts` and internal block wrapper structs,
//! public `counting` and `running` constructors, and private C-ABI callback shims.

use super::blocks::{BlockHeader, BLOCK_HAS_COPY_DISPOSE, BLOCK_IS_GLOBAL};
use crate::apple::shared::test_gate::Gate;
use crate::loader::symbols::leak;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

/// Held by a test while it suspends a queue or counts the suspended ones.
pub static SUSPENDING: Mutex<()> = Mutex::new(());

/// How often a counting block was copied to the heap and disposed.
#[derive(Default)]
pub struct Counts {
    pub copies: AtomicUsize,
    pub disposes: AtomicUsize,
    /// Opened at each dispose, for a test to wait on.
    pub disposed: Gate,
}

#[repr(C)]
struct Counting {
    header: BlockHeader,
    counts: &'static Counts,
}

#[repr(C)]
struct Running {
    header: BlockHeader,
    work: Box<dyn Fn() + Send + Sync>,
}

impl Counts {
    pub fn get(&self) -> (usize, usize) {
        (self.copies.load(Ordering::SeqCst), self.disposes.load(Ordering::SeqCst))
    }
}

/// Builds a stack-shaped block whose copy and dispose helpers increment `counts`.
pub fn counting(counts: &'static Counts) -> usize {
    static DESCRIPTOR: OnceLock<usize> = OnceLock::new();
    let descriptor =
        *DESCRIPTOR.get_or_init(|| leak([0, std::mem::size_of::<Counting>(), copied as usize, disposed as usize]));
    let header = BlockHeader {
        isa: 0,
        flags: BLOCK_HAS_COPY_DISPOSE,
        reserved: 0,
        invoke: nothing as usize,
        descriptor: descriptor as *const _,
    };
    leak(Counting { header, counts })
}

/// Builds a global block that invokes `work` each time it is called.
pub fn running(work: impl Fn() + Send + Sync + 'static) -> usize {
    let header = BlockHeader {
        isa: 0,
        flags: BLOCK_IS_GLOBAL,
        reserved: 0,
        invoke: invoke_running as usize,
        descriptor: std::ptr::null(),
    };
    leak(Running {
        header,
        work: Box::new(work),
    })
}

extern "C" fn nothing(_block: usize) {}

extern "C" fn copied(_destination: *mut Counting, source: *const Counting) {
    unsafe { (*source).counts.copies.fetch_add(1, Ordering::SeqCst) };
}

extern "C" fn disposed(block: *mut Counting) {
    let counts = unsafe { (*block).counts };
    counts.disposes.fetch_add(1, Ordering::SeqCst);
    counts.disposed.open();
}

extern "C" fn invoke_running(block: usize) {
    unsafe { ((*(block as *const Running)).work)() };
}
