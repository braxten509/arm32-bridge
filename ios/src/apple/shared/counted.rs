//! Real reference counting, weak references, and autorelease pools for selected Apple objects.
//!
//! Used by `crate::apple_objects` ARC hooks, `crate::apple::shared::{object, properties}`,
//! `crate::apple_system::mach`, framework picture/audio classes, and the 32-bit bridge. Uses
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, `super::object`, and `crate::fw`.
//!
//! Host objects that hold large buffers (images, contexts) or active playback (`AVAudioPlayer`)
//! are tracked here and run clean-up at zero, while 32-bit game objects are counted and sent
//! `-dealloc` at safe points. All other objects cost only a lock-free class check on retain/release.
//!
//! Main parts, in order: constants, entry and hook types, global/thread-local state, host-object
//! counting, 32-bit game-object counting, weak references, autorelease pools, private helpers,
//! and unit tests.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once, OnceLock};

use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_release, BlockHeader};

/// Maximum number of host classes whose instances use real reference counting.
const MAX_COUNTED_CLASSES: usize = 256;
/// Low-bit alignment mask for real heap object pointers (filters tagged pointers).
const POINTER_ALIGNMENT_MASK: usize = 7;
/// Open-addressing slot count for mirror classes belonging to a 32-bit game.
const GAME_CLASS_SLOTS: usize = 16384;
/// Number of hash bits addressing `GAME_CLASSES` (`1 << 14 == 16384`).
const GAME_CLASS_SLOT_BITS: usize = 14;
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
static CLASSES: [AtomicUsize; MAX_COUNTED_CLASSES] = [const { AtomicUsize::new(0) }; MAX_COUNTED_CLASSES];
/// Called by `keep` for every kept object (see `set_keep_hook`).
static KEEP_HOOK: OnceLock<fn(Id)> = OnceLock::new();
/// Open-addressing table of 32-bit game mirror class pointers, filled once per class.
static GAME_CLASSES: [AtomicUsize; GAME_CLASS_SLOTS] = [const { AtomicUsize::new(0) }; GAME_CLASS_SLOTS];
static GAME: [Mutex<Option<HashMap<Id, GameEntry>>>; GAME_SHARDS] = [const { Mutex::new(None) }; GAME_SHARDS];
/// Bridge `-dealloc` callback and readiness check (see `set_dealloc_hook`).
static DEALLOC_HOOK: Mutex<Option<(DeallocHook, DeallocReady)>> = Mutex::new(None);
/// Weak-reference slot addresses registered for each counted host object.
static WEAK: Mutex<Option<HashMap<Id, Vec<usize>>>> = Mutex::new(None);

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
    for slot in &CLASSES {
        match slot.compare_exchange(0, class, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return,
            Err(existing) if existing == class => return,
            Err(_) => {}
        }
    }
    panic!("counted: too many counted classes");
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

/// Adds one reference for a tracked host object or a 32-bit game object, returning `object`.
pub fn retain(object: Id) -> Id {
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

/// Releases one reference of a tracked host object or queues a 32-bit game object for `-dealloc`.
pub fn release(object: Id) {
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
        clear_weak(object);
        (entry.clean_up)(object);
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
    let mut slot_index = class_slot(class);
    for _ in 0..GAME_CLASS_SLOTS {
        match GAME_CLASSES[slot_index].compare_exchange(0, class, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return,
            Err(existing) if existing == class => return,
            Err(_) => slot_index = (slot_index + 1) % GAME_CLASS_SLOTS,
        }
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
    let old = unsafe { std::mem::replace(&mut *location, object) };
    let tracks_old = counted_class(old) || game_class_of(old);
    let tracks_new = counted_class(object) || game_class_of(object);
    if tracks_old || tracks_new {
        let table = guard.get_or_insert_with(HashMap::new);
        if let Some(list) = table.get_mut(&old) {
            list.retain(|&slot| slot != location as usize);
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
        }
    }
    object
}

/// Implements `objc_loadWeakRetained`: returns the retained object (+1), or nil once freed.
pub fn load_weak_retained(location: *const Id) -> Id {
    if location.is_null() {
        return 0;
    }
    // Under the weak lock, so the object cannot be cleared halfway through loading.
    let _guard = weak();
    let object = unsafe { *location };
    if object == 0 {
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
            Some(block) if block & BLOCK_MARK != 0 => block_release((block & !BLOCK_MARK) as *mut BlockHeader),
            Some(object) if counted_class(object) => release(object),
            Some(object) => game_release(object),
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

/// Checks without locking whether `object` is an instance of a counted host class.
#[inline]
fn counted_class(object: Id) -> bool {
    if object == 0 || object & POINTER_ALIGNMENT_MASK != 0 || (object as isize) < 0 {
        return false;
    }
    let class_pointer = unsafe { *(object as *const usize) };
    CLASSES.iter().any(|slot| {
        let stored = slot.load(Ordering::Relaxed);
        stored != 0 && stored == class_pointer
    })
}

fn class_slot(class: usize) -> usize {
    (class >> CLASS_ALIGNMENT_SHIFT).wrapping_mul(CLASS_HASH_MULTIPLIER)
        >> (usize::BITS as usize - GAME_CLASS_SLOT_BITS)
}

/// Checks without locking whether `object` is an instance of a registered 32-bit game class.
#[inline]
fn game_class_of(object: Id) -> bool {
    if object == 0 || object & POINTER_ALIGNMENT_MASK != 0 || (object as isize) < 0 {
        return false;
    }
    let class_pointer = unsafe { *(object as *const usize) };
    let mut slot_index = class_slot(class_pointer);
    for _ in 0..GAME_CLASS_SLOTS {
        match GAME_CLASSES[slot_index].load(Ordering::Relaxed) {
            0 => return false,
            stored if stored == class_pointer => return true,
            _ => slot_index = (slot_index + 1) % GAME_CLASS_SLOTS,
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

#[cfg(test)]
mod tests {
    use super::*;

    const FAKE_COUNTED_CLASS: usize = 0x7000_0000;
    const FAKE_UNCOUNTED_CLASS: usize = 0x1234;
    const STRESS_THREADS: usize = 8;
    const STRESS_ITERATIONS: usize = 2000;

    static CLEANED: Mutex<Vec<Id>> = Mutex::new(Vec::new());

    fn note(object: Id) {
        CLEANED.lock().unwrap().push(object);
    }

    fn cleaned(object: Id) -> usize {
        CLEANED.lock().unwrap().iter().filter(|&&entry| entry == object).count()
    }

    /// Allocates a fake object of a counted class (only its leading class pointer is read).
    fn fake_object() -> Id {
        count_class(FAKE_COUNTED_CLASS);
        Box::leak(Box::new(FAKE_COUNTED_CLASS)) as *mut usize as Id
    }

    #[test]
    fn counts_pools_and_holders_free_once_at_the_right_time() {
        let (image, kept) = (fake_object(), fake_object());
        let other = Box::leak(Box::new(FAKE_UNCOUNTED_CLASS)) as *mut usize as Id;
        track(image, note);
        // A factory's result: +1 and autoreleased, then retained by its user.
        let mark = pool_mark();
        autorelease(image);
        retain(image);
        pool_drain(mark);
        assert_eq!(count(image), Some(1));
        release(image);
        assert_eq!(cleaned(image), 1);
        release(image); // extra releases do nothing more
        assert_eq!(cleaned(image), 1);
        // Kept by a holder: survives its creator's release and the pool.
        track(kept, note);
        let token = pool_push();
        autorelease(kept);
        keep(kept);
        pool_pop(token);
        assert_eq!((count(kept), cleaned(kept)), (Some(1), 0));
        // Objects that are not listed are left alone.
        retain(other);
        release(other);
        assert_eq!(count(other), None);
        // A weak reference: loading it gives +1; once the object goes it reads nil.
        let weak_target = fake_object();
        track(weak_target, note);
        let mut slot: Id = 0;
        store_weak(&mut slot, weak_target);
        assert_eq!(load_weak_retained(&slot), weak_target);
        assert_eq!(count(weak_target), Some(2));
        release(weak_target);
        release(weak_target);
        assert_eq!((slot, load_weak_retained(&slot)), (0, 0));
        store_weak(&mut slot, 0);
    }

    #[test]
    fn counting_from_many_threads_frees_exactly_once() {
        let object = fake_object();
        track(object, note);
        let threads: Vec<_> = (0..STRESS_THREADS)
            .map(|_| {
                std::thread::spawn(move || {
                    for _ in 0..STRESS_ITERATIONS {
                        retain(object);
                        release(object);
                    }
                })
            })
            .collect();
        for handle in threads {
            handle.join().unwrap();
        }
        assert_eq!((count(object), cleaned(object)), (Some(1), 0));
        release(object);
        assert_eq!(cleaned(object), 1);
    }
}
