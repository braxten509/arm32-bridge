//! Real reference counting, weak references, and autorelease pools for selected Apple objects.
//!
//! Used by `crate::apple_objects` ARC hooks, `crate::apple::shared::{object, properties}`,
//! `crate::apple_system::mach`, framework picture/audio classes, and the 32-bit bridge. Uses
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, `super::{object, properties, self_counted}`,
//! and `crate::fw`.
//!
//! Host objects that hold large buffers (images, contexts) or active playback (`AVAudioPlayer`)
//! are tracked here and run clean-up at zero, while 32-bit game objects are counted and sent
//! `-dealloc` at safe points. All other objects cost only a lock-free class check on retain/release.
//!
//! Main parts, in order: constants, entry and hook types, global/thread-local state, host-object
//! counting and ending (with the marks for objects being destroyed), 32-bit game-object
//! counting, weak references, autorelease pools, and private helpers.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once, OnceLock};

use crate::apple::shared::{properties, self_counted};
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_release, BlockHeader};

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
/// Open-addressing slot count for mirror classes belonging to a 32-bit game.
const GAME_CLASS_SLOTS: usize = 16384;
/// Shift removing the 8-byte alignment zeros before hashing a class pointer.
const CLASS_ALIGNMENT_SHIFT: usize = 3;
/// Golden-ratio multiplier for Fibonacci hashing of class pointers.
const CLASS_HASH_MULTIPLIER: usize = 0x9E37_79B9_7F4A_7C15;
/// Number of independent lock shards for 32-bit game object reference counts.
const GAME_SHARDS: usize = 64;
/// Primary pointer shift used when picking a game-object count shard.
const SHARD_PRIMARY_SHIFT: usize = 4;
/// Secondary pointer shift mixed in when picking a game-object count shard.
const SHARD_SECONDARY_SHIFT: usize = 12;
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
}

struct GameEntry {
    count: usize,
    noted: bool,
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
/// Open-addressing table of 32-bit game mirror class pointers, filled once per class.
static GAME_CLASSES: [AtomicUsize; GAME_CLASS_SLOTS] = [const { AtomicUsize::new(0) }; GAME_CLASS_SLOTS];
static GAME: [Mutex<Option<HashMap<Id, GameEntry>>>; GAME_SHARDS] = [const { Mutex::new(None) }; GAME_SHARDS];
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
    if object == 0 {
        return;
    }
    live()
        .get_or_insert_with(HashMap::new)
        .insert(object, Entry { count: 1, clean_up });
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
    game(object)
        .as_ref()
        .and_then(|entries| entries.get(&object))
        .is_some_and(|entry| entry.count > 0)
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
    if let Some(entry) = game(object).as_mut().and_then(|entries| entries.get_mut(&object)) {
        if entry.count == 0 {
            return Some(false);
        }
        entry.count += 1;
        return Some(true);
    }
    None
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
    if !self_counted::retain(object) {
        root_retain(object);
    }
    object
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
/// Only for blocks: the copy of anything else may be the same object, with nothing handed over.
pub fn release_extra_copy(copy: Id) {
    if self_counted::is_block(copy) {
        release(copy);
    }
}

/// Gives up what a `-copyWithZone:` handed over, once a holder has kept the copy itself. A copy that is the same
/// object may have handed over nothing.
pub fn release_new_copy(original: Id, copy: Id) {
    if self_counted::is_block(copy) {
        release(copy);
    } else if copy != original {
        game_release(copy);
    }
}

/// Gives up what a collection kept: a 32-bit game's object or a block. Anything else stays.
pub fn let_go_from_collection(object: Id) {
    if self_counted::is_block(object) {
        release(object);
    } else {
        game_release(object);
    }
}

/// Gives up one reference to any object (see `retain`).
pub fn release(object: Id) {
    if !self_counted::release(object) {
        root_release(object);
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
        finish(object, Some(entry));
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

/// Registers `class` (a host mirror of a 32-bit game class) for game-object reference counting.
pub fn count_game_class(class: usize) {
    if add_class(&GAME_CLASSES, class) {
        return;
    }
    static FULL: Once = Once::new();
    FULL.call_once(|| crate::log!("counted: more than {GAME_CLASS_SLOTS} game classes; the rest are not counted"));
}

/// Lists a new 32-bit game object (its host mirror) with one initial reference from `alloc`.
pub fn watch_game_object(object: Id) {
    if object == 0 {
        return;
    }
    game(object)
        .get_or_insert_with(HashMap::new)
        .insert(object, GameEntry { count: 1, noted: false });
}

/// Removes a 32-bit game object after the game's own `-dealloc` has freed it.
pub fn forget_game_object(object: Id) {
    // Lock weak slots before the game-object shard (matching `load_weak_retained` lock order)
    // so a concurrent weak load never observes a missing entry for a still-populated weak slot.
    let mut weak_guard = weak();
    if let Some(entries) = game(object).as_mut() {
        entries.remove(&object);
    }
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

/// Returns the current reference count of a tracked 32-bit game object.
pub fn game_count(object: Id) -> Option<usize> {
    game(object)
        .as_ref()
        .and_then(|entries| entries.get(&object))
        .map(|entry| entry.count)
}

/// Implements `-[NSObject retain]` for a tracked 32-bit game object.
pub fn game_retain(object: Id) {
    if !game_class_of(object) {
        return;
    }
    let count = game(object)
        .as_mut()
        .and_then(|entries| entries.get_mut(&object))
        .map(|entry| {
            entry.count += 1;
            entry.count
        });
    if let Some(count) = count {
        count_trace(object, "retain", count);
    }
}

/// Implements `-[NSObject release]` for a tracked 32-bit game object; queues `-dealloc` at zero.
pub fn game_release(object: Id) {
    if !game_class_of(object) {
        return;
    }
    let reached_zero = match game(object).as_mut().and_then(|entries| entries.get_mut(&object)) {
        Some(entry) if entry.count > 0 => {
            entry.count -= 1;
            Some((
                entry.count == 0 && !std::mem::replace(&mut entry.noted, true),
                entry.count,
            ))
        }
        _ => None,
    };
    let should_queue = match reached_zero {
        Some((zero, count)) => {
            count_trace(object, "release", count);
            zero
        }
        None => false,
    };
    if should_queue {
        TO_DEALLOC.with(|queue| queue.borrow_mut().push_back(object));
    }
}

/// Implements `-[NSObject autorelease]` for a tracked 32-bit game object.
pub fn game_autorelease(object: Id) {
    if game_class_of(object)
        && game(object)
            .as_ref()
            .is_some_and(|entries| entries.contains_key(&object))
    {
        POOL.with(|pool| pool.borrow_mut().push(object));
        count_trace(object, "autorelease", game_count(object).unwrap_or(0));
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
    if TO_DEALLOC.with(|queue| queue.borrow().is_empty()) {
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
        let zero = match game(object).as_mut().and_then(|entries| entries.get_mut(&object)) {
            Some(entry) if entry.count == 0 => true,
            Some(entry) => {
                entry.noted = false;
                false
            }
            None => false,
        };
        if !zero {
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
    let object = if is_ending(object) { 0 } else { object };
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
        } else if game_class_of(object) {
            match game_count(object) {
                Some(0) => {
                    unsafe { *location = 0 };
                    return 0;
                }
                Some(_) => table.entry(object).or_default().push(location as usize),
                None => {}
            }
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
    if game_class_of(object) {
        let mut shard = game(object);
        if let Some(entry) = shard.as_mut().and_then(|entries| entries.get_mut(&object)) {
            if entry.count == 0 {
                return 0;
            }
            entry.count += 1;
        }
        return object;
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
    if is_tracked(object) {
        POOL.with(|pool| pool.borrow_mut().push(object));
    } else {
        root_autorelease(object);
    }
    object
}

/// `NSObject`'s own autorelease: a class that counts for itself gets its `-release` when the pool
/// drains, a 32-bit game object too.
pub fn root_autorelease(object: Id) {
    if self_counted::counts_itself(object) {
        POOL.with(|pool| pool.borrow_mut().push(object));
    } else {
        game_autorelease(object);
    }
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
            Some(block) if block & BLOCK_MARK != 0 => block_release((block & !BLOCK_MARK) as *mut BlockHeader),
            Some(object) => release(object),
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

/// Checks without locking whether `object` is an instance of a registered 32-bit game class.
#[inline]
fn game_class_of(object: Id) -> bool {
    is_plausible_object(object) && has_class(&GAME_CLASSES, unsafe { *(object as *const usize) })
}

/// Where to begin looking for `class` in an open-addressing table of `slots` (a power of two).
#[inline]
fn class_slot(class: usize, slots: usize) -> usize {
    (class >> CLASS_ALIGNMENT_SHIFT).wrapping_mul(CLASS_HASH_MULTIPLIER) >> (slots.leading_zeros() + 1)
}

/// Adds `class` to a table that is only ever filled. Gives whether it is in there now.
fn add_class(table: &[AtomicUsize], class: usize) -> bool {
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
fn has_class(table: &[AtomicUsize], class: usize) -> bool {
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

fn game(object: Id) -> MutexGuard<'static, Option<HashMap<Id, GameEntry>>> {
    let shard = ((object >> SHARD_PRIMARY_SHIFT) ^ (object >> SHARD_SECONDARY_SHIFT)) % GAME_SHARDS;
    GAME[shard].lock().unwrap_or_else(|poisoned| poisoned.into_inner())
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

/// What every host object's end shares: weak references go nil, its clean-up runs (if it
/// was counted), and its stored properties are dropped.
fn finish(object: Id, entry: Option<Entry>) {
    clear_weak(object);
    if let Some(entry) = entry {
        (entry.clean_up)(object);
    }
    properties::forget(object);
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
