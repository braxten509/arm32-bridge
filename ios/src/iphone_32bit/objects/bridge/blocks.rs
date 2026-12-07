//! Host-side wrappers for 32-bit guest blocks, scoped lifetime tracking, and copy/dispose hooks.
//!
//! Used by `bridge` (`proxies`, `guest_send`, `host_dispatch`, `specials`), `dispatch`, and
//! `wire` to export guest blocks to the 64-bit host runtime and release them when bridge calls
//! finish. Uses `crate::apple_objects::runtime`, `crate::loader::symbols`, `super::super::mirror`,
//! and `super::super::functions`.
//!
//! Main parts, in order: `HostBlock` and `WrapperDescriptor` layouts, global wrapper tables,
//! public scope/owner API (`wrapper_guest`, `in_wrapper_scope`, `set_block_owner`), `Bridge::host_block`,
//! and internal copy, dispose, and retention helpers.

use std::cell::RefCell;
use std::ffi::{c_char, CStr};
use std::sync::atomic::{AtomicI32, AtomicPtr, Ordering};
use std::sync::{Mutex, RwLock};

use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

use crate::apple_objects::runtime;
use crate::loader::symbols;

use super::super::functions;
use super::super::mirror;
use super::{Bridge, GuestSide, BLOCK_HAS_COPY_DISPOSE, BLOCK_NEEDS_FREE, BLOCK_REFCOUNT_MASK};

const BLOCK_FLAGS_OFFSET: u32 = 4;

/// Host-side block wrapper that dispatches calls to a 32-bit guest block.
///
/// Its `invoke` points at the mirror trampoline and carries the guest block
/// pointer. Each wrapper lives for the bridge call that exported it; a host
/// that copies it takes a guest reference that the dispose helper returns.
#[repr(C)]
struct HostBlock {
    isa: usize,
    flags: i32,
    reserved: i32,
    invoke: usize,
    descriptor: *const WrapperDescriptor,
    guest: usize,
    /// The bridge that made it (`Bridge::id`): kept blocks are per bridge.
    owner: usize,
    /// NUL-terminated UTF-8 block type encoding from the API boundary, consulted
    /// only when a guest block carries no descriptor signature of its own.
    fallback_signature: AtomicPtr<c_char>,
}

#[repr(C)]
struct WrapperDescriptor {
    reserved: usize,
    size: usize,
    copy: extern "C" fn(*mut HostBlock, *const HostBlock),
    dispose: extern "C" fn(*mut HostBlock),
}

static WRAPPER_DESCRIPTOR: WrapperDescriptor = WrapperDescriptor {
    reserved: 0,
    size: std::mem::size_of::<HostBlock>(),
    copy: wrapper_copy,
    dispose: wrapper_dispose,
};

/// Host blocks (the bridge's wrappers and the host's copies of them) that
/// run guest blocks.
static LIVE_WRAPPERS: Mutex<Option<HashSet<usize>>> = Mutex::new(None);

/// Guest memory for the copy/dispose helpers (they run from host code).
static BLOCK_OWNER: RwLock<Option<&'static dyn GuestSide>> = RwLock::new(None);

/// Kept `(bridge_id, guest_block)` wrappers held by host collections or queues.
///
/// Passing the same block across the bridge again returns the same wrapper,
/// so collection membership queries (`containsObject:`, `removeObject:`) match.
static KEPT_WRAPPERS: Mutex<Option<HashMap<(usize, u32), usize>>> = Mutex::new(None);

/// The bridge's own wrappers a holder on another thread kept: they live on
/// when the call that made them ends (`end_wrapper_scope`).
static KEEP_AT_END: Mutex<Option<HashSet<usize>>> = Mutex::new(None);

thread_local! {
    /// This thread's wrappers made by the bridge, dropped when the bridge
    /// call that made them ends (see `end_wrapper_scope`).
    // Each `HostBlock` is boxed so its raw host address stays pinned even if the `Vec` reallocates.
    #[allow(clippy::vec_box)]
    static SCOPED_WRAPPERS: RefCell<Vec<Box<HostBlock>>> = const { RefCell::new(Vec::new()) };
}

/// The guest block a host block runs, if it is one of the bridge's.
pub(crate) fn wrapper_guest(host: usize) -> Option<u32> {
    live_wrappers(|live| live.contains(&host)).then(|| unsafe { (*(host as *const HostBlock)).guest as u32 })
}

/// Returns the fallback Objective-C block signature recorded on a live wrapper, if any.
pub(super) fn wrapper_fallback_signature(host: usize) -> Option<&'static str> {
    if !live_wrappers(|live| live.contains(&host)) {
        return None;
    }
    let pointer = unsafe { (*(host as *const HostBlock)).fallback_signature.load(Ordering::Acquire) };
    (!pointer.is_null()).then(|| unsafe { CStr::from_ptr(pointer) }.to_str().ok())?
}

/// Records an API-boundary fallback signature on a live host block wrapper if unset.
pub(crate) fn set_wrapper_fallback_signature(host: usize, signature: &'static CStr) {
    if live_wrappers(|live| live.contains(&host)) {
        store_fallback_if_unset(host as *const HostBlock, signature);
    }
}

/// Records a fallback signature on any wrapper of `guest_block` created since `mark` or kept globally.
pub(super) fn set_guest_fallback_signature(bridge_id: usize, mark: usize, guest_block: u32, signature: &'static CStr) {
    if let Some(kept) = kept_wrappers(|kept| kept.get(&(bridge_id, guest_block)).copied()) {
        store_fallback_if_unset(kept as *const HostBlock, signature);
    }
    SCOPED_WRAPPERS.with(|wrappers| {
        let wrappers = wrappers.borrow();
        let start = mark.min(wrappers.len());
        for wrapper in &wrappers[start..] {
            if wrapper.owner == bridge_id && wrapper.guest as u32 == guest_block {
                store_fallback_if_unset(&**wrapper as *const HostBlock, signature);
            }
        }
    });
}

/// The guest memory the host-side block helpers use (see `HostBlock`).
pub fn set_block_owner(guest: &'static dyn GuestSide) {
    *BLOCK_OWNER.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(guest);
}

/// Runs `work` as one bridge call: the block wrappers it makes go (with
/// their guest references) when it ends. Call without the bridge lock held.
pub fn in_wrapper_scope<R>(guest: &dyn GuestSide, work: impl FnOnce() -> Result<R, String>) -> Result<R, String> {
    let mark = wrapper_mark();
    let result = work();
    end_wrapper_scope(guest, mark)?;
    result
}

/// Where this thread's wrapper list stands (the start of a bridge call).
pub(super) fn wrapper_mark() -> usize {
    SCOPED_WRAPPERS.with(|wrappers| wrappers.borrow().len())
}

/// Ends a bridge call: its wrappers go, with their guest references (the
/// host's copies keep their own). Call without the bridge lock held.
pub(super) fn end_wrapper_scope(guest: &dyn GuestSide, mark: usize) -> Result<(), String> {
    let ended: Vec<Box<HostBlock>> = SCOPED_WRAPPERS.with(|wrappers| {
        let mut wrappers = wrappers.borrow_mut();
        let at = mark.min(wrappers.len());
        wrappers.split_off(at)
    });
    for wrapper in ended {
        let host = &*wrapper as *const HostBlock as usize;
        if keep_at_end(|keep| keep.remove(&host)) {
            keep_forever(wrapper);
            continue;
        }
        live_wrappers(|live| live.remove(&host));
        functions::release_guest_block(guest, wrapper.guest as u32)?;
    }
    Ok(())
}

/// Marks a guest block wrapper so host collections or queues can keep it alive.
///
/// - one of this thread's call wrappers leaves the call's list now;
/// - one of another thread's goes when its call ends (`KEEP_AT_END`);
/// - a host copy (`_Block_copy`'d) gets a saturated count, which no
///   `_Block_release` takes down, so it is never freed under the holder.
pub(super) fn keep_wrapper(object: runtime::Id) {
    if !live_wrappers(|live| live.contains(&object)) {
        return;
    }
    let block = object as *mut HostBlock;
    if unsafe { (*block).flags } as u32 & BLOCK_NEEDS_FREE != 0 {
        let flags = unsafe { &*(std::ptr::addr_of_mut!((*block).flags) as *const AtomicI32) };
        flags.fetch_or(BLOCK_REFCOUNT_MASK as i32, Ordering::AcqRel);
        let key = unsafe { ((*block).owner, (*block).guest as u32) };
        kept_wrappers(|kept| {
            kept.entry(key).or_insert(object);
        });
        return;
    }
    if kept_wrappers(|kept| kept.values().any(|&host| host == object)) {
        return;
    }
    let mine = SCOPED_WRAPPERS.with(|wrappers| {
        let mut wrappers = wrappers.borrow_mut();
        let at = wrappers
            .iter()
            .position(|entry| &**entry as *const HostBlock as usize == object)?;
        Some(wrappers.remove(at))
    });
    match mine {
        Some(wrapper) => keep_forever(wrapper),
        None => {
            keep_at_end(|keep| keep.insert(object));
        }
    }
}

impl Bridge {
    /// Returns a host block wrapper that invokes a heap or global guest block.
    ///
    /// Stack blocks must be copied first via `functions::block_copy`. The
    /// wrapper holds a guest reference until the bridge call ends, unless a
    /// host holder keeps or copies it.
    pub(super) fn host_block(&mut self, guest: &dyn GuestSide, block: u32) -> usize {
        if let Some(kept) = kept_wrappers(|kept| kept.get(&(self.id, block)).copied()) {
            return kept;
        }
        retain_guest_block(guest, block);
        let isa = symbols::lookup("__NSConcreteStackBlock")
            .map(|symbol| symbol.0)
            .unwrap_or(0);
        let wrapper = Box::new(HostBlock {
            isa,
            flags: BLOCK_HAS_COPY_DISPOSE as i32,
            reserved: 0,
            invoke: mirror::trampoline_address(),
            descriptor: &WRAPPER_DESCRIPTOR,
            guest: block as usize,
            owner: self.id,
            fallback_signature: AtomicPtr::new(std::ptr::null_mut()),
        });
        let host = &*wrapper as *const HostBlock as usize;
        live_wrappers(|live| live.insert(host));
        SCOPED_WRAPPERS.with(|wrappers| wrappers.borrow_mut().push(wrapper));
        host
    }
}

fn live_wrappers<R>(work: impl FnOnce(&mut HashSet<usize>) -> R) -> R {
    work(
        LIVE_WRAPPERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashSet::default),
    )
}

fn kept_wrappers<R>(work: impl FnOnce(&mut HashMap<(usize, u32), usize>) -> R) -> R {
    work(
        KEPT_WRAPPERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::default),
    )
}

fn keep_at_end<R>(work: impl FnOnce(&mut HashSet<usize>) -> R) -> R {
    work(
        KEEP_AT_END
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashSet::default),
    )
}

/// Takes a reference to a guest heap block (a no-op for global blocks).
fn retain_guest_block(guest: &dyn GuestSide, block: u32) {
    if functions::load_flags(guest, block + BLOCK_FLAGS_OFFSET) & BLOCK_NEEDS_FREE != 0 {
        functions::count_retain(guest, block + BLOCK_FLAGS_OFFSET);
    }
}

/// A wrapper that lives on from now: the block's lasting one, unless it
/// already has one (then this one is simply never let go).
fn keep_forever(wrapper: Box<HostBlock>) {
    let key = (wrapper.owner, wrapper.guest as u32);
    let host = Box::into_raw(wrapper) as usize;
    kept_wrappers(|kept| {
        kept.entry(key).or_insert(host);
    });
}

fn store_fallback_if_unset(block: *const HostBlock, signature: &'static CStr) {
    let _ = unsafe {
        (*block).fallback_signature.compare_exchange(
            std::ptr::null_mut(),
            signature.as_ptr().cast_mut(),
            Ordering::AcqRel,
            Ordering::Acquire,
        )
    };
}

extern "C" fn wrapper_copy(destination: *mut HostBlock, source: *const HostBlock) {
    let guest_block = unsafe { (*source).guest as u32 };
    let fallback = unsafe { (*source).fallback_signature.load(Ordering::Acquire) };
    unsafe { (*destination).fallback_signature.store(fallback, Ordering::Release) };
    if let Some(guest) = *BLOCK_OWNER.read().unwrap_or_else(|poisoned| poisoned.into_inner()) {
        retain_guest_block(guest, guest_block);
    }
    live_wrappers(|live| live.insert(destination as usize));
}

extern "C" fn wrapper_dispose(block: *mut HostBlock) {
    // The bridge's own wrappers (not heap copies: no BLOCK_NEEDS_FREE) are
    // given back by the bridge: at the end of their call, or never once a
    // holder keeps one (`keep_wrapper`). A release of one by a queue that
    // ran it must not take the reference a collection still counts on.
    if unsafe { (*block).flags } as u32 & BLOCK_NEEDS_FREE == 0 {
        return;
    }
    live_wrappers(|live| live.remove(&(block as usize)));
    let guest_block = unsafe { (*block).guest as u32 };
    if let Some(guest) = *BLOCK_OWNER.read().unwrap_or_else(|poisoned| poisoned.into_inner()) {
        if let Err(error) = functions::release_guest_block(guest, guest_block) {
            crate::log!("32-bit Objective-C: releasing block {guest_block:#x}: {error}");
        }
    }
}
