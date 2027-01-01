//! Objects whose own class counts their references.
//!
//! Used by `super::counted` for every keep and release, and by `crate::apple_objects::runtime`,
//! which names each class here as it is registered. Uses only `crate::apple_objects::runtime` types.
//!
//! On an iPhone `objc_retain` calls a class's own `-retain` when it has one. Swift's objects do:
//! Swift frees them by a count of its own, so a keep it does not hear of leaves a dead object.
//!
//! Main parts, in order: the lock-free table of such classes, `note_class`, and the calls to an
//! object's own methods.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::apple_objects::runtime::{Class, Id, Sel};

/// Number of hash bits addressing `CLASSES`.
const SLOT_BITS: u32 = 16;
const SLOTS: usize = 1 << SLOT_BITS;
/// Shift removing the 8-byte alignment zeros before hashing a class pointer.
const CLASS_ALIGNMENT_SHIFT: usize = 3;
const HASH_MULTIPLIER: usize = 0x9e37_79b9_7f4a_7c15;

/// One class and its own (or inherited) `-retain`, `-release` and `-retainWeakReference`; 0 for
/// one it leaves to `NSObject`.
struct Slot {
    class: AtomicUsize,
    retain: AtomicUsize,
    release: AtomicUsize,
    retain_weakly: AtomicUsize,
}

impl Slot {
    /// Whether the class still has a method of its own (a disposed class has none).
    fn counts(&self) -> bool {
        self.retain.load(Ordering::Relaxed) != 0 || self.release.load(Ordering::Relaxed) != 0
    }
}

/// A class's own methods. A zero implementation uses our default;
/// an absent one inherits the superclass's choice.
#[derive(Clone, Copy, Default)]
pub struct OwnMethods {
    pub retain: Option<usize>,
    pub release: Option<usize>,
    pub retain_weakly: Option<usize>,
    pub try_retain: Option<usize>,
    pub allows_weak: Option<usize>,
    pub is_deallocating: Option<usize>,
    pub autorelease: Option<usize>,
}

static CLASSES: [Slot; SLOTS] = [const {
    Slot {
        class: AtomicUsize::new(0),
        retain: AtomicUsize::new(0),
        release: AtomicUsize::new(0),
        retain_weakly: AtomicUsize::new(0),
    }
}; SLOTS];
/// Whether the table holds anything, so that games without such classes pay almost nothing.
static ANY: AtomicBool = AtomicBool::new(false);
/// The class of blocks on the heap, apart from the table so that ordinary objects stay quick.
static BLOCKS: Slot = Slot {
    class: AtomicUsize::new(0),
    retain: AtomicUsize::new(0),
    release: AtomicUsize::new(0),
    retain_weakly: AtomicUsize::new(0),
};
/// Separate from the reference-counting slots to keep retain and release lookups unchanged.
static AUTORELEASE_METHODS: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
static TRY_RETAIN_METHODS: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
static ALLOWS_WEAK_METHODS: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
static IS_DEALLOCATING_METHODS: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
static BLOCK_AUTORELEASE: AtomicUsize = AtomicUsize::new(0);
static BLOCK_TRY_RETAIN: AtomicUsize = AtomicUsize::new(0);
static BLOCK_ALLOWS_WEAK: AtomicUsize = AtomicUsize::new(0);
static BLOCK_IS_DEALLOCATING: AtomicUsize = AtomicUsize::new(0);
static BLOCK_DEFAULTS: std::sync::OnceLock<OwnMethods> = std::sync::OnceLock::new();

static RETAIN: AtomicUsize = AtomicUsize::new(0);
static RELEASE: AtomicUsize = AtomicUsize::new(0);
static AUTORELEASE: AtomicUsize = AtomicUsize::new(0);
static RETAIN_WEAKLY: AtomicUsize = AtomicUsize::new(0);
static TRY_RETAIN: AtomicUsize = AtomicUsize::new(0);
static ALLOWS_WEAK: AtomicUsize = AtomicUsize::new(0);
static IS_DEALLOCATING: AtomicUsize = AtomicUsize::new(0);

/// The table's slot for `class`, or the empty one where it would go.
#[inline]
fn slot_of(class: Class) -> Option<&'static Slot> {
    let mut index = (class >> CLASS_ALIGNMENT_SHIFT).wrapping_mul(HASH_MULTIPLIER) >> (usize::BITS - SLOT_BITS);
    for _ in 0..SLOTS {
        let slot = &CLASSES[index];
        let stored = slot.class.load(Ordering::Acquire);
        if stored == class || stored == 0 {
            return Some(slot);
        }
        index = (index + 1) % SLOTS;
    }
    None
}

/// The slot of a class in the table. What was written before its name is seen with it.
#[inline]
fn listed(class: Class) -> Option<&'static Slot> {
    slot_of(class).filter(|slot| class != 0 && slot.class.load(Ordering::Acquire) == class)
}

/// The slot of the object's class, if that class counts references itself.
#[inline]
fn own_slot(object: Id) -> Option<&'static Slot> {
    if !super::counted::is_plausible_object(object) {
        return None;
    }
    let class = unsafe { (*(object as *const AtomicUsize)).load(Ordering::Relaxed) };
    if class != 0 && class == BLOCKS.class.load(Ordering::Acquire) {
        return Some(&BLOCKS);
    }
    if !ANY.load(Ordering::Relaxed) {
        return None;
    }
    listed(class)
}

/// Lists a class that has methods of its own for counting, or whose parent is listed.
///
/// The caller holds the runtime's lock, so only one thread writes at a time.
pub fn note_class(class: Class, superclass: Class, own: OwnMethods) {
    let for_block = class == BLOCKS.class.load(Ordering::Relaxed);
    let parent = if superclass != 0 && superclass == BLOCKS.class.load(Ordering::Relaxed) {
        Some(&BLOCKS)
    } else {
        listed(superclass)
    };
    // One already listed is written again: its memory may now hold another class.
    let keep = |own: Option<usize>, field: fn(&Slot) -> &AtomicUsize| {
        own.unwrap_or_else(|| parent.map_or(0, |slot| field(slot).load(Ordering::Relaxed)))
    };
    let methods = OwnMethods {
        retain: Some(keep(own.retain, |slot| &slot.retain)),
        release: Some(keep(own.release, |slot| &slot.release)),
        retain_weakly: Some(keep(own.retain_weakly, |slot| &slot.retain_weakly)),
        try_retain: Some(keep(own.try_retain, try_retain_method)),
        allows_weak: Some(keep(own.allows_weak, allows_weak_method)),
        is_deallocating: Some(keep(own.is_deallocating, is_deallocating_method)),
        autorelease: Some(keep(own.autorelease, autorelease_method)),
    };
    if for_block {
        let defaults = BLOCK_DEFAULTS.get().copied().unwrap_or_default();
        let fallback = |method: Option<usize>, default| method.filter(|&code| code != 0).or(default);
        write_methods(
            &BLOCKS,
            OwnMethods {
                retain: fallback(methods.retain, defaults.retain),
                release: fallback(methods.release, defaults.release),
                retain_weakly: fallback(methods.retain_weakly, defaults.retain_weakly),
                try_retain: fallback(methods.try_retain, defaults.try_retain),
                allows_weak: fallback(methods.allows_weak, defaults.allows_weak),
                is_deallocating: fallback(methods.is_deallocating, defaults.is_deallocating),
                autorelease: fallback(methods.autorelease, defaults.autorelease),
            },
        );
        return;
    }
    if [
        methods.retain,
        methods.release,
        methods.retain_weakly,
        methods.try_retain,
        methods.allows_weak,
        methods.is_deallocating,
        methods.autorelease,
    ]
    .into_iter()
    .all(|method| method == Some(0))
        && listed(class).is_none()
    {
        return;
    }
    let Some(slot) = slot_of(class) else {
        crate::log!("too many classes count their own references; {class:#x} is left out");
        return;
    };
    write_methods(slot, methods);
    slot.class.store(class, Ordering::Release);
    ANY.store(true, Ordering::Release);
}

/// Names the class of blocks on the heap and what counts their references.
pub fn note_blocks(class: Class, own: OwnMethods) {
    let _ = BLOCK_DEFAULTS.set(own);
    write_methods(&BLOCKS, own);
    BLOCKS.class.store(class, Ordering::Release);
}

fn write_methods(slot: &Slot, methods: OwnMethods) {
    slot.retain.store(methods.retain.unwrap_or(0), Ordering::Relaxed);
    slot.release.store(methods.release.unwrap_or(0), Ordering::Relaxed);
    slot.retain_weakly
        .store(methods.retain_weakly.unwrap_or(0), Ordering::Relaxed);
    try_retain_method(slot).store(methods.try_retain.unwrap_or(0), Ordering::Relaxed);
    allows_weak_method(slot).store(methods.allows_weak.unwrap_or(0), Ordering::Relaxed);
    is_deallocating_method(slot).store(methods.is_deallocating.unwrap_or(0), Ordering::Relaxed);
    autorelease_method(slot).store(methods.autorelease.unwrap_or(0), Ordering::Relaxed);
}

/// Whether this is a block (malloc block or another `NSBlock` subclass).
pub fn is_block(object: Id) -> bool {
    own_slot(object).is_some_and(|slot| {
        if std::ptr::eq(slot, &BLOCKS) {
            return true;
        }
        let block_release = BLOCKS.release.load(Ordering::Relaxed);
        block_release != 0 && slot.release.load(Ordering::Relaxed) == block_release
    })
}

/// Remembers the selectors the methods are called with.
pub fn note_selectors(retain: Sel, release: Sel, retain_weakly: Sel, autorelease: Sel) {
    AUTORELEASE.store(autorelease, Ordering::Relaxed);
    RETAIN.store(retain, Ordering::Relaxed);
    RELEASE.store(release, Ordering::Relaxed);
    RETAIN_WEAKLY.store(retain_weakly, Ordering::Relaxed);
}

/// Remembers the weak-reference helper selectors (`_tryRetain`, `allowsWeakReference`, `_isDeallocating`).
pub fn note_weak_selectors(try_retain: Sel, allows_weak: Sel, is_deallocating: Sel) {
    TRY_RETAIN.store(try_retain, Ordering::Relaxed);
    ALLOWS_WEAK.store(allows_weak, Ordering::Relaxed);
    IS_DEALLOCATING.store(is_deallocating, Ordering::Relaxed);
}

/// Whether the object's class counts references itself.
#[inline]
pub fn counts_itself(object: Id) -> bool {
    own_slot(object).is_some_and(Slot::counts)
}

/// Calls the object's own `-retain`, if its class has one.
#[inline]
pub fn retain(object: Id) -> Option<Id> {
    call_slot(object, own_slot(object)?, |slot| &slot.retain, &RETAIN)
}

/// Keeps an object for good where our code stores it plainly.
///
/// Our own objects live forever (or are counted by their owner), but the game's would end under us.
pub fn hold(object: Id) -> Id {
    if retain(object).is_none() {
        super::counted::game_retain(object);
    }
    object
}

/// Keeps one of the game's own objects until this thread's pool drains.
pub fn keep_for_pool(object: Id) {
    if counts_itself(object) || super::counted::game_count(object).is_some() {
        super::counted::autorelease(super::counted::retain(object));
    }
}

/// Calls the object's own `-release`; false if its class has none.
#[inline]
pub fn release(object: Id) -> bool {
    let Some(slot) = own_slot(object) else { return false };
    let implementation = slot.release.load(Ordering::Relaxed);
    if implementation == 0 {
        return false;
    }
    let implementation: extern "C-unwind" fn(Id, Sel) = unsafe { std::mem::transmute(implementation) };
    implementation(object, RELEASE.load(Ordering::Relaxed));
    true
}

/// Calls custom autorelease, or reports whether the default pool needs the object.
#[inline]
pub fn autorelease(object: Id) -> Result<Id, bool> {
    let Some(slot) = own_slot(object) else {
        return Err(false);
    };
    let implementation = autorelease_method(slot).load(Ordering::Relaxed);
    if implementation == 0 {
        return Err(slot.counts());
    }
    let implementation: extern "C-unwind" fn(Id, Sel) -> Id = unsafe { std::mem::transmute(implementation) };
    Ok(implementation(object, AUTORELEASE.load(Ordering::Relaxed)))
}

fn side_method(
    slot: &Slot,
    table: &'static [AtomicUsize; SLOTS],
    block_slot: &'static AtomicUsize,
) -> &'static AtomicUsize {
    if std::ptr::eq(slot, &BLOCKS) {
        block_slot
    } else {
        let offset = std::ptr::from_ref(slot).addr() - CLASSES.as_ptr().addr();
        &table[offset / size_of::<Slot>()]
    }
}

fn autorelease_method(slot: &Slot) -> &'static AtomicUsize {
    side_method(slot, &AUTORELEASE_METHODS, &BLOCK_AUTORELEASE)
}

fn try_retain_method(slot: &Slot) -> &'static AtomicUsize {
    side_method(slot, &TRY_RETAIN_METHODS, &BLOCK_TRY_RETAIN)
}

fn allows_weak_method(slot: &Slot) -> &'static AtomicUsize {
    side_method(slot, &ALLOWS_WEAK_METHODS, &BLOCK_ALLOWS_WEAK)
}

fn is_deallocating_method(slot: &Slot) -> &'static AtomicUsize {
    side_method(slot, &IS_DEALLOCATING_METHODS, &BLOCK_IS_DEALLOCATING)
}

/// How `weak_references::load_weak_retained` should retain a self-counted object or block.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WeakLoadKind {
    None,
    RetainWeakly,
    Retain,
}

/// Classifies `object` for weak loading in a single `own_slot` lookup.
#[inline]
pub fn weak_load_kind(object: Id) -> WeakLoadKind {
    let Some(slot) = own_slot(object) else {
        return WeakLoadKind::None;
    };
    if std::ptr::eq(slot, &BLOCKS)
        || slot.retain_weakly.load(Ordering::Relaxed) != 0
        || try_retain_method(slot).load(Ordering::Relaxed) != 0
    {
        return WeakLoadKind::RetainWeakly;
    }
    if slot.counts() {
        WeakLoadKind::Retain
    } else {
        WeakLoadKind::None
    }
}

/// Asks a class with custom `-allowsWeakReference` or `-_isDeallocating` whether a weak reference
/// may be formed to `object`. `None` when the class leaves weak storage to the root runtime.
pub fn allows_weak(object: Id) -> Option<bool> {
    let slot = own_slot(object)?;
    if let Some(answer) = call_slot(object, slot, allows_weak_method, &ALLOWS_WEAK) {
        return Some(answer as u8 != 0);
    }
    call_slot(object, slot, is_deallocating_method, &IS_DEALLOCATING).map(|answer| answer as u8 == 0)
}

/// Asks the object for one more reference on behalf of a weak one.
///
/// Prefers `-retainWeakReference` and falls back to `-_tryRetain`. `Some(false)` means that it
/// is already ending; `None` that its class does not override either.
pub fn retain_weakly(object: Id) -> Option<bool> {
    let slot = own_slot(object)?;
    if let Some(answer) = call_slot(object, slot, |slot| &slot.retain_weakly, &RETAIN_WEAKLY) {
        return Some(answer as u8 != 0);
    }
    call_slot(object, slot, try_retain_method, &TRY_RETAIN).map(|answer| answer as u8 != 0)
}

#[inline]
fn call_slot(object: Id, slot: &Slot, method: fn(&Slot) -> &AtomicUsize, selector: &AtomicUsize) -> Option<usize> {
    let implementation = method(slot).load(Ordering::Relaxed);
    if implementation == 0 {
        return None;
    }
    let implementation: extern "C-unwind" fn(Id, Sel) -> usize = unsafe { std::mem::transmute(implementation) };
    Some(implementation(object, selector.load(Ordering::Relaxed)))
}
