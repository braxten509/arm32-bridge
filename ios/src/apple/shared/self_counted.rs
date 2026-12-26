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

/// A class's methods for its count, as `note_class` is given them.
#[derive(Clone, Copy, Default)]
pub struct OwnMethods {
    pub retain: usize,
    pub release: usize,
    pub retain_weakly: usize,
    pub autorelease: usize,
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
static BLOCK_AUTORELEASE: AtomicUsize = AtomicUsize::new(0);
static BLOCK_DEFAULTS: std::sync::OnceLock<OwnMethods> = std::sync::OnceLock::new();

static RETAIN: AtomicUsize = AtomicUsize::new(0);
static RELEASE: AtomicUsize = AtomicUsize::new(0);
static AUTORELEASE: AtomicUsize = AtomicUsize::new(0);
static RETAIN_WEAKLY: AtomicUsize = AtomicUsize::new(0);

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
    if for_block {
        let defaults = BLOCK_DEFAULTS.get().copied().unwrap_or_default();
        let custom_or = |custom: usize, fallback| if custom != 0 { custom } else { fallback };
        BLOCKS
            .retain
            .store(custom_or(own.retain, defaults.retain), Ordering::Relaxed);
        BLOCKS
            .release
            .store(custom_or(own.release, defaults.release), Ordering::Relaxed);
        BLOCKS
            .retain_weakly
            .store(custom_or(own.retain_weakly, defaults.retain_weakly), Ordering::Relaxed);
        BLOCK_AUTORELEASE.store(own.autorelease, Ordering::Relaxed);
        return;
    }
    if parent.is_none()
        && own.retain == 0
        && own.release == 0
        && own.autorelease == 0
        && own.retain_weakly == 0
        && listed(class).is_none()
    {
        return;
    }
    let Some(slot) = slot_of(class) else {
        crate::log!("too many classes count their own references; {class:#x} is left out");
        return;
    };
    let inherited = |own: usize, field: fn(&Slot) -> &AtomicUsize| match own {
        0 => parent.map_or(0, |slot| field(slot).load(Ordering::Relaxed)),
        own => own,
    };
    slot.retain
        .store(inherited(own.retain, |slot| &slot.retain), Ordering::Relaxed);
    slot.release
        .store(inherited(own.release, |slot| &slot.release), Ordering::Relaxed);
    slot.retain_weakly.store(
        inherited(own.retain_weakly, |slot| &slot.retain_weakly),
        Ordering::Relaxed,
    );
    autorelease_method(slot).store(inherited(own.autorelease, autorelease_method), Ordering::Relaxed);
    slot.class.store(class, Ordering::Release);
    ANY.store(true, Ordering::Release);
}

/// Names the class of blocks on the heap and what counts their references.
pub fn note_blocks(class: Class, own: OwnMethods) {
    let _ = BLOCK_DEFAULTS.set(own);
    BLOCK_AUTORELEASE.store(own.autorelease, Ordering::Relaxed);
    BLOCKS.retain.store(own.retain, Ordering::Relaxed);
    BLOCKS.release.store(own.release, Ordering::Relaxed);
    BLOCKS.retain_weakly.store(own.retain_weakly, Ordering::Relaxed);
    BLOCKS.class.store(class, Ordering::Release);
}

/// Whether this is a block on the heap.
pub fn is_block(object: Id) -> bool {
    own_slot(object).is_some_and(|slot| std::ptr::eq(slot, &BLOCKS))
}

/// Remembers the selectors the methods are called with.
pub fn note_selectors(retain: Sel, release: Sel, retain_weakly: Sel, autorelease: Sel) {
    AUTORELEASE.store(autorelease, Ordering::Relaxed);
    RETAIN.store(retain, Ordering::Relaxed);
    RELEASE.store(release, Ordering::Relaxed);
    RETAIN_WEAKLY.store(retain_weakly, Ordering::Relaxed);
}

/// Whether the object's class counts references itself.
#[inline]
pub fn counts_itself(object: Id) -> bool {
    own_slot(object).is_some_and(Slot::counts)
}

/// Calls the object's own `-retain`; false if its class has none.
#[inline]
pub fn retain(object: Id) -> bool {
    call(object, |slot| &slot.retain, &RETAIN).is_some()
}

/// Keeps an object for good where our code stores it plainly.
///
/// Our own objects live forever (or are counted by their owner), but the game's would end under us.
pub fn hold(object: Id) -> Id {
    if !retain(object) {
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
    call(object, |slot| &slot.release, &RELEASE).is_some()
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

fn autorelease_method(slot: &Slot) -> &AtomicUsize {
    if std::ptr::eq(slot, &BLOCKS) {
        &BLOCK_AUTORELEASE
    } else {
        let offset = std::ptr::from_ref(slot).addr() - CLASSES.as_ptr().addr();
        &AUTORELEASE_METHODS[offset / size_of::<Slot>()]
    }
}

/// Asks the object for one more reference on behalf of a weak one.
///
/// `Some(false)` means that it is already ending; `None` that its class does not say.
pub fn retain_weakly(object: Id) -> Option<bool> {
    call(object, |slot| &slot.retain_weakly, &RETAIN_WEAKLY).map(|answer| answer as u8 != 0)
}

#[inline]
fn call(object: Id, method: fn(&Slot) -> &AtomicUsize, selector: &AtomicUsize) -> Option<usize> {
    let implementation = method(own_slot(object)?).load(Ordering::Relaxed);
    if implementation == 0 {
        return None;
    }
    let implementation: extern "C" fn(Id, Sel) -> usize = unsafe { std::mem::transmute(implementation) };
    Some(implementation(object, selector.load(Ordering::Relaxed)))
}
