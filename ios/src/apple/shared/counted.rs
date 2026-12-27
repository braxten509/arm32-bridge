//! Real reference counting, weak references, and autorelease pools for selected Apple objects.
//!
//! Used by `crate::apple_objects` ARC hooks, `crate::apple::shared::{object, properties}`,
//! `crate::apple_system::mach`, framework picture/audio classes, and the 32-bit bridge. Uses
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, `super::{object, properties, self_counted, sweeper}`,
//! and `crate::fw`.
//!
//! Host objects that hold large buffers (images, contexts) or active playback (`AVAudioPlayer`)
//! are tracked here and run clean-up at zero, while 32-bit game objects are counted and sent
//! `-dealloc` at safe points. All other objects cost only a lock-free class check on retain/release.
//!
//! Main parts, in order: constants, entry and hook types, global/thread-local state, host-object
//! counting and ending (with the marks for objects being destroyed), 32-bit game-object
//! counting, weak references, autorelease pools, and private helpers.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use super::release_turns;
use crate::apple::shared::game_objects::{self, Release};
pub use crate::apple::shared::game_objects::{count_game_class, game_count, watch_game_object};
use crate::apple::shared::{properties, self_counted, sweeper};
use crate::apple_objects::runtime::Id;
use crate::apple_system::heap;
use crate::apple_system::mach::{block_drop, BlockHeader};

/// Slot count (a power of two) for host classes whose instances use real reference counting.
const COUNTED_CLASS_SLOTS: usize = 4096;
/// Low-bit alignment mask for real heap object pointers (filters tagged pointers).
pub(super) const POINTER_ALIGNMENT_MASK: usize = 7;
/// Clears the ARM64 top-byte-ignore tag (Android Scudo `0xb4` or MTE tags) without touching the address.
const ADDRESS_TAG_MASK: usize = 0x00ff_ffff_ffff_ffff;
/// Smallest non-zero-page user-space object address after stripping the top-byte tag.
const MINIMUM_OBJECT_ADDRESS: usize = 0x1000;
/// Bit width of the ARM64 top-byte-ignore tag so bit 55 (user vs kernel space) aligns with the sign bit.
const TOP_BYTE_TAG_BITS: u32 = 8;
/// Shift removing the 8-byte alignment zeros before hashing a class pointer.
const CLASS_ALIGNMENT_SHIFT: usize = 3;
/// Golden-ratio multiplier for Fibonacci hashing of class pointers.
const CLASS_HASH_MULTIPLIER: usize = 0x9E37_79B9_7F4A_7C15;
/// Always log the first N game-object deallocations, then sample every interval.
const INITIAL_DEALLOC_LOG_LIMIT: usize = 200;
const DEALLOC_LOG_INTERVAL: usize = 1000;
/// Low-bit tag marking a heap block pointer inside the autorelease pool stack.
const BLOCK_MARK: usize = 1;
/// Offset ensuring `objc_autoreleasePoolPush` tokens are always non-zero.
const POOL_TOKEN_OFFSET: usize = 1;
#[cfg(target_arch = "aarch64")]
const MAX_CALLER_FRAMES: usize = 12;
#[cfg(target_arch = "aarch64")]
const LINK_REGISTER_OFFSET: usize = 8;

struct Entry {
    count: usize,
    clean_up: fn(Id),
    /// Whether the object's memory goes back to the heap with its last holder.
    frees: bool,
}

/// Callback that delivers `-dealloc` to a 32-bit game object on the bridge.
type DeallocHook = Arc<dyn Fn(Id) + Send + Sync>;
/// Predicate reporting whether the bridge can safely run `-dealloc` right now.
type DeallocReady = Arc<dyn Fn() -> bool + Send + Sync>;

static LIVE: Mutex<Option<HashMap<Id, Entry>>> = Mutex::new(None);
/// The classes whose objects count (exact classes: only our code makes them).
static CLASSES: [AtomicUsize; COUNTED_CLASS_SLOTS] = [const { AtomicUsize::new(0) }; COUNTED_CLASS_SLOTS];
/// Called by `keep` for every kept object (see `set_keep_hook`).
static KEEP_HOOK: OnceLock<fn(Id)> = OnceLock::new();
/// Bridge `-dealloc` callback and readiness check (see `set_dealloc_hook`).
static DEALLOC_HOOK: Mutex<Option<(DeallocHook, DeallocReady)>> = Mutex::new(None);
/// Weak-reference slot addresses registered for each counted host object.
static WEAK: Mutex<Option<HashMap<Id, Vec<usize>>>> = Mutex::new(None);
/// Objects whose destruction by hand has begun and whose memory is not yet reused.
static ENDING: Mutex<Option<HashSet<Id>>> = Mutex::new(None);
/// Whether a block was ever referred to weakly, so that freeing one rarely needs a lock.
static WEAK_BLOCKS: AtomicBool = AtomicBool::new(false);
/// How many marks `ENDING` holds, so that nearly every check needs no lock.
static ENDING_COUNT: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// This thread's game objects whose count reached zero, oldest first.
    static TO_DEALLOC: RefCell<VecDeque<Id>> = const { RefCell::new(VecDeque::new()) };
    /// How many of our own releases this thread is inside. Endings wait meanwhile.
    static HOLDING_BACK: Cell<usize> = const { Cell::new(0) };
    /// Per-thread autorelease pool stack (objects and `BLOCK_MARK`-tagged blocks).
    static POOL: RefCell<Vec<Id>> = const { RefCell::new(Vec::new()) };
    /// Open `NSAutoreleasePool` objects on this thread with each pool's start mark.
    static POOL_OBJECTS: RefCell<Vec<(Id, usize)>> = const { RefCell::new(Vec::new()) };
}

/// Objects of `class` count references from now on (see `track`).
pub fn count_class(class: usize) {
    assert!(add_class(&CLASSES, class), "counted: too many counted classes");
}

/// Lists a new object of a counted class with one reference; `clean_up` runs when the last goes.
pub fn track(object: Id, clean_up: fn(Id)) {
    add_entry(object, clean_up, false);
}

/// Like `track`, for an object whose memory is freed too once the last reference goes.
///
/// `clean_up` must leave the memory alone: it goes last, when nothing is known of the object any more.
pub fn track_and_free(object: Id, clean_up: fn(Id)) {
    add_entry(object, clean_up, true);
}

fn add_entry(object: Id, clean_up: fn(Id), frees: bool) {
    if object == 0 {
        return;
    }
    live().get_or_insert_with(HashMap::new).insert(
        object,
        Entry {
            count: 1,
            clean_up,
            frees,
        },
    );
}

/// Reports whether `object` belongs to a counted class and is still live.
pub fn is_tracked(object: Id) -> bool {
    counted_class(object) && live().as_ref().is_some_and(|entries| entries.contains_key(&object))
}

/// Reports whether `object` is a known live tracked host or 32-bit game object without dereferencing it.
pub fn is_known_live(object: Id) -> bool {
    if object == 0 {
        return false;
    }
    if live()
        .as_ref()
        .and_then(|entries| entries.get(&object))
        .is_some_and(|entry| entry.count > 0)
    {
        return true;
    }
    game_count(object).is_some_and(|holders| holders > 0)
}

/// Atomically retains `object` if it is tracked in `LIVE` or `GAME` and its count is above zero.
///
/// Returns `Some(true)` on retain, `Some(false)` when tracked with count zero (deallocating), or
/// `None` when `object` is not tracked in either table.
pub fn try_retain_live(object: Id) -> Option<bool> {
    if object == 0 {
        return Some(false);
    }
    if let Some(entry) = live().as_mut().and_then(|entries| entries.get_mut(&object)) {
        if entry.count == 0 {
            return Some(false);
        }
        entry.count += 1;
        return Some(true);
    }
    game_objects::add_holder_if_held(object)
}

/// Returns the current reference count of a tracked host object, if still live.
pub fn count(object: Id) -> Option<usize> {
    live()
        .as_ref()
        .and_then(|entries| entries.get(&object))
        .map(|entry| entry.count)
}

/// Adds one reference to any object, returning `object`. A class that counts for itself
/// (`super::self_counted`) is asked, as `objc_retain` does on an iPhone.
pub fn retain(object: Id) -> Id {
    self_counted::retain(object).unwrap_or_else(|| root_retain(object))
}

/// `NSObject`'s own keep, for a tracked host object or a 32-bit game object.
pub fn root_retain(object: Id) -> Id {
    if counted_class(object) {
        if let Some(entry) = live().as_mut().and_then(|entries| entries.get_mut(&object)) {
            entry.count += 1;
        }
    } else {
        game_retain(object);
    }
    object
}

/// Registers a callback invoked by `keep` so the 32-bit bridge pins retained guest blocks.
pub fn set_keep_hook(hook: fn(Id)) {
    let _ = KEEP_HOOK.set(hook);
}

/// Retains `object` for a framework holder (property, collection, block, or queue) and runs `KEEP_HOOK`.
pub fn keep(object: Id) {
    retain(object);
    if let Some(hook) = KEEP_HOOK.get() {
        hook(object);
    }
}

/// Gives up what `copy` handed over, once a holder has kept the copy itself.
///
/// Only for blocks and texts: the copy of anything else may be the same object, with nothing handed over.
pub fn release_extra_copy(copy: Id) {
    if self_counted::is_block(copy) || game_objects::is_swept(copy) {
        release(copy);
    }
}

/// Gives up what a `-copyWithZone:` handed over, once a holder has kept the copy itself.
pub fn release_new_copy(original: Id, copy: Id) {
    if self_counted::is_block(copy)
        || game_objects::is_swept(copy)
        || counted_class(copy)
        || (is_plausible_object(copy) && game_objects::is_game_class(unsafe { *(copy as *const usize) }))
    {
        release(copy);
    } else if copy != original {
        game_release(copy);
    }
}

/// Gives up what a collection kept with `keep`.
pub fn let_go_from_collection(object: Id) {
    release(object);
}

/// Gives up one reference to any object (see `retain`), for our own code.
///
/// Whatever ends through this waits for the next safe point: the caller may be holding a lock.
pub fn release(object: Id) {
    let _waiting = hold_back();
    let_go(object);
}

fn let_go(object: Id) {
    if !release_turns::note(object) {
        let_go_now(object);
    }
}

fn let_go_now(object: Id) {
    if !self_counted::release(object) {
        root_release(object);
    }
}

/// While this lives, the game's objects this thread lets go of only wait for their `-dealloc`.
///
/// Letting go of a block or of a Swift object runs the game's own code, which lets go of more in turn.
///
/// It belongs to the thread it was made on.
pub struct HoldingBack(PhantomData<*const ()>);

/// Makes endings on this thread wait until the answer is dropped.
#[inline]
pub fn hold_back() -> HoldingBack {
    HOLDING_BACK.with(|depth| depth.set(depth.get() + 1));
    HoldingBack(PhantomData)
}

impl Drop for HoldingBack {
    fn drop(&mut self) {
        HOLDING_BACK.with(|depth| depth.set(depth.get() - 1));
    }
}

/// Gives up one reference for the game's own code, which on an iPhone finds the object gone on
/// return if it was the last. Our code uses `release`: it may be holding a lock.
#[inline]
pub fn release_for_game(object: Id) {
    let_go(object);
    end_now();
}

/// Ends what this thread let go of, if this is a 64-bit game. Called as its code gets control back.
#[inline]
pub fn end_now() {
    if game_objects::counts_from_birth() {
        dealloc_pending();
    }
}

/// `NSObject`'s own release: a tracked host object may end, and a 32-bit game object is queued
/// for `-dealloc`.
pub fn root_release(object: Id) {
    if !counted_class(object) {
        return game_release(object);
    }
    let gone = {
        let mut guard = live();
        let Some(entries) = guard.as_mut() else { return };
        match entries.get_mut(&object) {
            Some(entry) if entry.count > 1 => {
                entry.count -= 1;
                None
            }
            Some(_) => entries.remove(&object),
            None => None,
        }
    };
    // Outside the lock: cleaning up may release what the object held.
    if let Some(entry) = gone {
        let frees = entry.frees;
        finish(object, Some(entry));
        if frees {
            crate::apple_objects::runtime::object_finished(object);
            heap::free(object as *mut libc::c_void);
        } else {
            sweeper::offer_remainder(object);
        }
    }
}

/// Ends an object destroyed by hand (`objc_destructInstance`): weak references to it read
/// nil, and a tracked host object gives up its count and runs its clean-up.
pub fn destroy(object: Id) {
    let entry = live().as_mut().and_then(|entries| entries.remove(&object));
    finish(object, entry);
}

/// Marks an object as ending, before any of it is taken apart: from now on weak references
/// to it, old and new, read nil.
pub fn begin_ending(object: Id) {
    // Under the weak lock, so that no weak load is halfway through.
    let _guard = weak();
    if ending().get_or_insert_with(HashSet::new).insert(object) {
        ENDING_COUNT.fetch_add(1, Ordering::Release);
    }
}

/// Whether the object is marked as ending.
pub fn is_ending(object: Id) -> bool {
    ENDING_COUNT.load(Ordering::Acquire) != 0 && ending().as_ref().is_some_and(|marked| marked.contains(&object))
}

/// Drops an ending mark: the object's memory is about to be freed, or holds a new object.
pub fn forget_ending(object: Id) {
    if ENDING_COUNT.load(Ordering::Acquire) != 0 && ending().as_mut().is_some_and(|marked| marked.remove(&object)) {
        ENDING_COUNT.fetch_sub(1, Ordering::Release);
    }
}

/// Installs the 32-bit bridge's `-dealloc` callback and readiness predicate.
///
/// Without a hook (no 32-bit game), an object at count zero simply stays allocated.
/// While `ready` returns false (guest calls nested near the translator's limit), objects
/// wait on this thread's queue until a higher safe point drains them.
pub fn set_dealloc_hook(hook: DeallocHook, ready: DeallocReady) {
    *DEALLOC_HOOK.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((hook, ready));
}

/// Removes a 32-bit game object after the game's own `-dealloc` has freed it.
pub fn forget_game_object(object: Id) {
    // Lock weak slots before the game-object shard (matching `load_weak_retained` lock order)
    // so a concurrent weak load never observes a missing entry for a still-populated weak slot.
    let mut weak_guard = weak();
    game_objects::end_object(object);
    if let Some(slots) = weak_guard.as_mut().and_then(|table| table.remove(&object)) {
        for slot in slots {
            let pointer = slot as *mut Id;
            unsafe {
                if *pointer == object {
                    *pointer = 0;
                }
            }
        }
    }
}

/// Implements `-[NSObject retain]` for one of the game's counted objects.
pub fn game_retain(object: Id) {
    if let Some(count) = game_objects::add_holder(object) {
        count_trace(object, "retain", count);
    }
}

/// Implements `-[NSObject release]` for one of the game's counted objects; queues `-dealloc` at zero.
pub fn game_release(object: Id) {
    match game_objects::take_holder(object) {
        Release::NotCounted => {}
        Release::Left(count) => count_trace(object, "release", count),
        Release::Ended => {
            count_trace(object, "release", 0);
            // SAFETY: a counted object, which starts with its class.
            if sweeper::is_swept_class(unsafe { *(object as *const usize) }) {
                return sweeper::offer(object);
            }
            TO_DEALLOC.with(|queue| queue.borrow_mut().push_back(object));
        }
    }
}

/// Implements `-[NSObject autorelease]` for a tracked 32-bit game object.
pub fn game_autorelease(object: Id) {
    if let Some(count) = game_count(object) {
        POOL.with(|pool| pool.borrow_mut().push(object));
        count_trace(object, "autorelease", count);
    }
}

/// Sends `-dealloc` at a safe point to this thread's 32-bit game objects at count zero.
///
/// Called with no host lock held (after host methods return, when pools drain, and each main-loop
/// turn). Objects retained again before draining stay alive instead of deallocating.
///
/// Logs the first 200 deallocations and every 1000th after, showing remaining notification, KVO,
/// and timer references that Apple's frameworks do not retain.
pub fn dealloc_pending() {
    static LOGGED: AtomicUsize = AtomicUsize::new(0);
    // Nothing waiting on nearly every call (one runs after each host message).
    if TO_DEALLOC.with(|queue| queue.borrow().is_empty()) || HOLDING_BACK.with(Cell::get) > 0 {
        return;
    }
    let hook = DEALLOC_HOOK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    if hook.as_ref().is_some_and(|(_, ready)| !ready()) {
        return;
    }
    while let Some(object) = TO_DEALLOC.with(|queue| queue.borrow_mut().pop_front()) {
        if !game_objects::still_ended(object) {
            continue;
        }
        let total = LOGGED.fetch_add(1, Ordering::Relaxed) + 1;
        if total <= INITIAL_DEALLOC_LOG_LIMIT || total.is_multiple_of(DEALLOC_LOG_INTERVAL) {
            crate::log!(
                "dealloc {} {object:#x} (#{total}): named by {} notification registrations, {} KVO registrations, {} timers",
                crate::apple::core_data::string::describe_class_of(object),
                crate::apple::core_data::foundation::notification_registrations_naming(object),
                super::object::kvo_registrations_naming(object),
                crate::apple::core_data::run_loop::timers_holding(object),
            );
        }
        if let Some((dealloc, _)) = &hook {
            dealloc(object);
        }
    }
}

/// Implements `objc_storeWeak` / `objc_initWeak`: updates `location` to refer weakly to `object`.
pub fn store_weak(location: *mut Id, object: Id) -> Id {
    if location.is_null() {
        return object;
    }
    let mut guard = weak();
    let object = if is_ending(object) || game_objects::is_remainder(object) {
        0
    } else {
        object
    };
    let old = unsafe { std::mem::replace(&mut *location, object) };
    if old != 0 || object != 0 {
        let table = guard.get_or_insert_with(HashMap::new);
        if let Some(list) = table.get_mut(&old) {
            list.retain(|&slot| slot != location as usize);
            if list.is_empty() {
                table.remove(&old);
            }
        }
        if counted_class(object) {
            if is_tracked(object) {
                table.entry(object).or_default().push(location as usize);
            } else {
                // Already gone: a weak reference to it reads nil, as on Apple.
                unsafe { *location = 0 };
                return 0;
            }
        } else if game_count(object) == Some(0) {
            unsafe { *location = 0 };
            return 0;
        } else if is_plausible_object(object) {
            if self_counted::is_block(object) {
                WEAK_BLOCKS.store(true, Ordering::Release);
            }
            // Never counted, but `object_dispose` can still end it.
            table.entry(object).or_default().push(location as usize);
        }
    }
    object
}

/// A block's last strong reference is gone: weak ones read nil before its memory is freed.
pub fn forget_weak_block(block: Id) {
    if WEAK_BLOCKS.load(Ordering::Acquire) {
        clear_weak(block);
    }
}

/// Implements `objc_loadWeakRetained`: returns the retained object (+1), or nil once freed.
pub fn load_weak_retained(location: *const Id) -> Id {
    if location.is_null() {
        return 0;
    }
    // Under the weak lock, so the object cannot be cleared halfway through loading.
    let guard = weak();
    let object = unsafe { *location };
    if object == 0 || is_ending(object) {
        return 0;
    }
    if counted_class(object) {
        let mut live_guard = live();
        let Some(entry) = live_guard.as_mut().and_then(|entries| entries.get_mut(&object)) else {
            return 0;
        };
        if entry.count == 0 {
            return 0;
        }
        entry.count += 1;
        return object;
    }
    if let Some(held) = game_objects::add_holder_if_held(object) {
        return if held { object } else { 0 };
    }
    // Swift's own answer takes no locks, and neither does a block's.
    if let Some(alive) = self_counted::retain_weakly(object) {
        return if alive { object } else { 0 };
    }
    // A game's own `-retain` may use weak references itself. Its objects are never freed.
    drop(guard);
    retain(object)
}

/// Swaps what a strong slot holds: retains `new` before releasing `old`.
pub fn replace(old: Id, new: Id) {
    if old != new {
        retain(new);
        release(old);
    }
}

/// Pushes a tracked host object or 32-bit game object into the innermost autorelease pool.
pub fn autorelease(object: Id) -> Id {
    match self_counted::autorelease(object) {
        Ok(result) => result,
        Err(custom_release) => pool_object(object, custom_release),
    }
}

/// Default autorelease used by NSObject, including a subclass's call to super.
pub fn root_autorelease(object: Id) -> Id {
    pool_object(object, self_counted::counts_itself(object))
}

fn pool_object(object: Id, custom_release: bool) -> Id {
    if custom_release || is_tracked(object) {
        POOL.with(|pool| pool.borrow_mut().push(object));
    } else {
        game_autorelease(object);
    }
    object
}

/// Pushes one reference to a heap block into the innermost pool, released when it drains.
pub fn autorelease_block(block: usize) -> usize {
    if block != 0 {
        POOL.with(|pool| pool.borrow_mut().push(block | BLOCK_MARK));
    }
    block
}

/// Returns the stack depth where an autorelease pool opened now begins.
pub fn pool_mark() -> usize {
    POOL.with(|pool| pool.borrow().len())
}

/// Releases everything pushed into this thread's autorelease pool since `mark`, newest first.
pub fn pool_drain(mark: usize) {
    loop {
        // Pop one at a time because clean-up may autorelease more objects.
        let next = POOL.with(|pool| {
            let mut pool = pool.borrow_mut();
            if pool.len() > mark {
                pool.pop()
            } else {
                None
            }
        });
        match next {
            Some(block) if block & BLOCK_MARK != 0 => block_drop((block & !BLOCK_MARK) as *mut BlockHeader),
            Some(object) => let_go(object),
            None => break,
        }
    }
    dealloc_pending();
}

/// Returns a non-zero `objc_autoreleasePoolPush` token for the current stack depth.
pub fn pool_push() -> usize {
    pool_mark() + POOL_TOKEN_OFFSET
}

/// Drains the autorelease pool down to the depth saved by `pool_push`.
pub fn pool_pop(token: usize) {
    pool_drain(token.saturating_sub(POOL_TOKEN_OFFSET));
}

/// Records the start mark for `-[NSAutoreleasePool init]`.
pub fn pool_object_open(pool: Id) {
    let mark = pool_mark();
    POOL_OBJECTS.with(|pools| pools.borrow_mut().push((pool, mark)));
}

/// Drains `pool` and any inner `NSAutoreleasePool` opened inside it (`-drain` / `-release`).
pub fn pool_object_close(pool: Id) {
    let mark = POOL_OBJECTS.with(|pools| {
        let mut pools = pools.borrow_mut();
        let position = pools.iter().rposition(|&(entry_pool, _)| entry_pool == pool)?;
        let mark = pools[position].1;
        pools.truncate(position);
        Some(mark)
    });
    if let Some(mark) = mark {
        pool_drain(mark);
    }
}

fn live() -> MutexGuard<'static, Option<HashMap<Id, Entry>>> {
    LIVE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Rejects null, zero-page, unaligned, and kernel-space values while allowing ARM64 top-byte heap tags.
#[inline]
pub(super) fn is_plausible_object(object: Id) -> bool {
    let untagged = object & ADDRESS_TAG_MASK;
    untagged >= MINIMUM_OBJECT_ADDRESS
        && untagged & POINTER_ALIGNMENT_MASK == 0
        && ((untagged << TOP_BYTE_TAG_BITS) as isize) >= 0
}

/// Checks without locking whether `object` is an instance of a counted host class.
#[inline]
fn counted_class(object: Id) -> bool {
    is_plausible_object(object) && has_class(&CLASSES, unsafe { *(object as *const usize) })
}

/// Where to begin looking for `class` in an open-addressing table of `slots` (a power of two).
#[inline]
fn class_slot(class: usize, slots: usize) -> usize {
    (class >> CLASS_ALIGNMENT_SHIFT).wrapping_mul(CLASS_HASH_MULTIPLIER) >> (slots.leading_zeros() + 1)
}

/// Adds `class` to a table that is only ever filled. Gives whether it is in there now.
pub(super) fn add_class(table: &[AtomicUsize], class: usize) -> bool {
    let mut slot = class_slot(class, table.len());
    for _ in 0..table.len() {
        match table[slot].compare_exchange(0, class, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return true,
            Err(existing) if existing == class => return true,
            Err(_) => slot = (slot + 1) % table.len(),
        }
    }
    false
}

/// Asked for nearly every reference counted anywhere, so it ends at the first free slot.
#[inline]
pub(super) fn has_class(table: &[AtomicUsize], class: usize) -> bool {
    let mut slot = class_slot(class, table.len());
    for _ in 0..table.len() {
        match table[slot].load(Ordering::Relaxed) {
            0 => return false,
            stored if stored == class => return true,
            _ => slot = (slot + 1) % table.len(),
        }
    }
    false
}

/// Logs count changes for matching game classes when `IOS_TRACE_COUNTS=<regex>` is set.
fn count_trace(object: Id, action: &str, count: usize) {
    static TRACE: OnceLock<Option<regex::Regex>> = OnceLock::new();
    let Some(pattern) = TRACE.get_or_init(|| {
        std::env::var("IOS_TRACE_COUNTS")
            .ok()
            .filter(|pattern| !pattern.is_empty())
            .and_then(|pattern| regex::Regex::new(&pattern).ok())
    }) else {
        return;
    };
    let class_name = crate::apple::core_data::string::describe_class_of(object);
    if !pattern.is_match(&class_name) {
        return;
    }
    crate::log!(
        "count trace: {action} {class_name} {object:#x} -> {count} from {}",
        host_callers()
    );
}

/// Walks the frame-pointer chain to format caller return addresses as offsets into this library.
fn host_callers() -> String {
    #[cfg(target_arch = "aarch64")]
    {
        let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
        let base = if unsafe { libc::dladdr(host_callers as *const _, &mut info) } != 0 {
            info.dli_fbase as usize
        } else {
            0
        };
        let mut frame_pointer: usize;
        unsafe { std::arch::asm!("mov {}, x29", out(reg) frame_pointer) };
        let mut offsets = Vec::new();
        for _ in 0..MAX_CALLER_FRAMES {
            if frame_pointer == 0 || frame_pointer & POINTER_ALIGNMENT_MASK != 0 {
                break;
            }
            let (next_frame, return_address) = unsafe {
                (
                    *(frame_pointer as *const usize),
                    *((frame_pointer + LINK_REGISTER_OFFSET) as *const usize),
                )
            };
            offsets.push(format!("{:#x}", return_address.wrapping_sub(base)));
            if next_frame <= frame_pointer {
                break;
            }
            frame_pointer = next_frame;
        }
        offsets.join(" ")
    }
    #[cfg(not(target_arch = "aarch64"))]
    String::new()
}

fn weak() -> MutexGuard<'static, Option<HashMap<Id, Vec<usize>>>> {
    WEAK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What every host object's end shares: weak references go nil, what the game attached to it is let
/// go, its clean-up runs (if it was counted), and its stored properties are dropped.
fn finish(object: Id, entry: Option<Entry>) {
    clear_weak(object);
    let clean_up = || {
        crate::apple_objects::remove_associated(object);
        if let Some(entry) = entry {
            (entry.clean_up)(object);
        }
        properties::forget(object);
    };
    release_turns::in_turn(clean_up, let_go_now);
}

/// Ends an object that `sweeper` found to be unused.
pub(super) fn finish_swept(object: Id, clean_up: Option<fn(Id)>) {
    clear_weak(object);
    crate::apple_objects::remove_associated(object);
    if let Some(clean_up) = clean_up {
        clean_up(object);
    }
    properties::forget(object);
}

/// Drops a swept container's contents as soon as its last holder lets go.
pub(super) fn finish_releasing(object: Id, clean_up: Option<fn(Id)>) {
    clear_weak(object);
    let clean_up = || {
        crate::apple_objects::remove_associated(object);
        if let Some(clean_up) = clean_up {
            clean_up(object);
        }
        properties::forget(object);
        crate::apple_objects::runtime::object_finished(object);
    };
    release_turns::in_turn(clean_up, let_go_now);
}

fn ending() -> MutexGuard<'static, Option<HashSet<Id>>> {
    ENDING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Zeroes all registered weak references to an object whose last reference just ended.
fn clear_weak(object: Id) {
    if let Some(list) = weak().as_mut().and_then(|entries| entries.remove(&object)) {
        for location in list {
            let slot = location as *mut Id;
            unsafe {
                if *slot == object {
                    *slot = 0;
                }
            }
        }
    }
}
