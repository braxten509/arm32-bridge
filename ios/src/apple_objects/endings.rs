//! How a 64-bit game's own objects end once nobody holds them any more.
//!
//! Installed by `loader::run` for 64-bit games. Uses `crate::apple::shared::{counted, game_objects}`
//! (who counts), `super::reflect::instances` (taking an object apart), `super::runtime` and
//! `crate::apple_system::heap`. `super::forward` asks it about messages to ended objects.
//!
//! An ended object gets its `-dealloc`, and all it held is let go. Its own small block then
//! becomes a remainder that answers every message with nil, as a cleared weak reference would.
//!
//! The block is used again only after many later objects ended, and only if none of our code can
//! still know its address: an object of a plain class whose address was never stored unkept.
//!
//! Main parts, in order: `install`, the ending of one object, remainders and their reuse, and the
//! answer to messages sent to them.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use rustc_hash::FxHashMap;

use super::reflect::instances;
use super::runtime::{self, lock, Class, Id, Imp, Runtime, Sel};
use crate::apple::core_data::invocation;
use crate::apple::shared::{counted, game_objects};
use crate::apple_system::heap;
use crate::apple_system::threads::lasting::Lasting;

/// Setting that leaves every object of the game alive, to see whether ending them causes a fault.
const KEEP_SETTING: &str = "IOS_KEEP_OBJECTS";
const REMAINDER_CLASS: &str = "GameBridgeEndedObject";
/// Bytes of a remainder that are its own: the class pointer.
const ISA_SIZE: usize = 8;
/// Bytes of remainders that wait before the oldest is used again.
const WAITING_BYTES: usize = 16 << 20;
/// At most this many different messages to ended objects are logged.
const LOGGED_MESSAGES: usize = 200;
/// A larger struct is returned in memory the caller set aside, unless it is all alike floats.
const REGISTER_RESULT_BYTES: usize = 16;
/// The largest such result `ios_answer_nil` clears; it has one instruction for each four bytes.
const CLEARED_BYTES: usize = 256;
const CLEARED_AT_ONCE: usize = 4;
const INSTRUCTION_BYTES: usize = 4;

/// The class of remainders; 0 while no object is ever ended.
static ENDED: AtomicUsize = AtomicUsize::new(0);
static REMAINDERS: Mutex<Option<Remainders>> = Mutex::new(None);

/// A thread's objects now running `-dealloc` inside `end`, so `-[NSObject dealloc]` lets `end` finish them.
static ENDING_IN_HOOK: Lasting<RefCell<Vec<Id>>> = Lasting::new();

/// Whether `object` is currently running `-dealloc` inside `end`.
pub(crate) fn is_ending_in_hook(object: Id) -> bool {
    ENDING_IN_HOOK.with(|stack| stack.borrow().contains(&object))
}

/// What is left of ended objects.
#[derive(Default)]
struct Remainders {
    /// What each one was, for the log.
    classes: FxHashMap<Id, Class>,
    /// Those whose block may be used again, oldest first, with their sizes.
    waiting: VecDeque<(Id, usize)>,
    waiting_bytes: usize,
    /// Whether each class descends from the game's classes and `NSObject` alone.
    plain: FxHashMap<Class, bool>,
    /// The messages sent to them so far, each with the size of the result its caller made room for.
    results: FxHashMap<(Class, Sel), usize>,
}

/// From now on this game's own objects end when their last holder lets go.
pub fn install() {
    if std::env::var_os(KEEP_SETTING).is_some_and(|value| !value.is_empty()) {
        crate::log!("the game's objects are all kept ({KEEP_SETTING})");
        return;
    }
    let ended = lock().define_class(REMAINDER_CLASS, 0, ISA_SIZE);
    ENDED.store(ended, Ordering::Release);
    counted::set_dealloc_hook(Arc::new(end), Arc::new(|| true));
    game_objects::count_from_birth();
}

/// Sends `-dealloc`, lets go of all the object held, and leaves the remainder.
///
/// The methods of our own classes named `-dealloc` do not all call `NSObject`'s, so the taking
/// apart is done here, after the whole chain has run.
fn end(object: Id) {
    let class = lock().class_of(object);
    let selector = runtime::sel("dealloc");
    if let Some(implementation) = runtime::imp_for(object, selector) {
        ENDING_IN_HOOK.with(|stack| stack.borrow_mut().push(object));
        let dealloc: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(implementation) };
        dealloc(object, selector);
        ENDING_IN_HOOK.with(|stack| {
            let mut stack = stack.borrow_mut();
            if let Some(position) = stack.iter().rposition(|&entry| entry == object) {
                stack.remove(position);
            }
        });
    }
    // The game may have freed it by hand in there (object_dispose).
    if game_objects::game_count(object).is_none() {
        return;
    }
    instances::destruct_instance(object);
    counted::wait_for_weak_loads(object);
    // One kept again while it was ending may still be known to whoever kept it.
    let reusable = !game_objects::is_named(object) && game_objects::game_count(object) == Some(0);
    leave_remainder(object, class, reusable);
    counted::forget_ending(object);
}

/// Turns a taken-apart object into a remainder, and frees the oldest ones that waited long enough.
fn leave_remainder(object: Id, class: Class, reusable: bool) {
    let size = heap::malloc_size(object as *const libc::c_void);
    let mut free = Vec::new();
    {
        let runtime = lock();
        let mut guard = remainders();
        let remainders = guard.get_or_insert_with(Remainders::default);
        let plain = *remainders
            .plain
            .entry(class)
            .or_insert_with(|| is_plain(&runtime, class));
        let isa = unsafe { &*(object as *const AtomicUsize) };
        isa.store(ENDED.load(Ordering::Relaxed), Ordering::Release);
        game_objects::note_remainder(object);
        remainders.classes.insert(object, class);
        if plain && reusable && size > 0 {
            remainders.waiting.push_back((object, size));
            remainders.waiting_bytes += size;
        }
        while remainders.waiting_bytes > WAITING_BYTES {
            let Some((oldest, size)) = remainders.waiting.pop_front() else {
                break;
            };
            remainders.waiting_bytes -= size;
            remainders.classes.remove(&oldest);
            free.push(oldest);
        }
    }
    // Remainders already ran `destruct_instance` + `wait_for_weak_loads` in `end()` before their
    // `isa` became `ENDED`, and `store_weak` refuses remainders, so no new weak pin can exist.
    for block in free {
        game_objects::end_object(block);
        heap::free(block as *mut libc::c_void);
    }
}

/// Whether a class has only the game's own classes above it, up to `NSObject`: our code keeps
/// nothing of its own about such an object.
fn is_plain(runtime: &Runtime, class: Class) -> bool {
    let mut current = class;
    while let Some(record) = runtime.classes.get(&current) {
        if !record.from_game {
            return record.superclass == 0;
        }
        current = record.superclass;
    }
    false
}

/// The code that answers a message to a remainder: nil, and zero in every other place for a result.
///
/// None when `receiver` is not a remainder. The first message of each kind is logged: on an
/// iPhone it would crash, so either the game or one of our classes let go too early.
pub(super) fn answer_for(receiver: Id, selector: Sel, caller: usize) -> Option<Imp> {
    if !game_objects::is_remainder(receiver) {
        return None;
    }
    let (class, known) = {
        let mut guard = remainders();
        let remainders = guard.get_or_insert_with(Remainders::default);
        let class = remainders.classes.get(&receiver).copied().unwrap_or(0);
        (class, remainders.results.get(&(class, selector)).copied())
    };
    let size = known.unwrap_or_else(|| {
        // Outside the lock: this asks the runtime.
        let size = room_for_result(class, selector);
        let mut guard = remainders();
        let results = &mut guard.get_or_insert_with(Remainders::default).results;
        let news = results.insert((class, selector), size).is_none() && results.len() <= LOGGED_MESSAGES;
        drop(guard);
        if news {
            log_message(receiver, class, selector, caller);
        }
        size
    });
    // One instruction clears each part; a smaller result starts further on.
    let skipped = (CLEARED_BYTES - size.min(CLEARED_BYTES)) / CLEARED_AT_ONCE;
    Some((ios_answer_nil as usize + skipped * INSTRUCTION_BYTES) as Imp)
}

fn log_message(receiver: Id, class: Class, selector: Sel, caller: usize) {
    let (class, message) = {
        let runtime = lock();
        (runtime.class_name(class), runtime.sel_name(selector))
    };
    let place = crate::loader::load::describe_address(caller);
    crate::log!("ended object: -[{class} {message}] sent to {receiver:#x} from {place}; it answers nil");
}

/// How many bytes the caller of a method set aside for its result; 0 when it comes in registers.
fn room_for_result(class: Class, selector: Sel) -> usize {
    let Some(types) = invocation::method_types(class, selector) else {
        return 0;
    };
    let signature = invocation::parse_signature(&types);
    match signature.parts.first() {
        Some((_, result)) if result.is_struct && result.floats.is_none() && result.size > REGISTER_RESULT_BYTES => {
            result.size
        }
        _ => 0,
    }
}

fn remainders() -> MutexGuard<'static, Option<Remainders>> {
    REMAINDERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

std::arch::global_asm!(
    ".globl ios_answer_nil",
    ".p2align 2",
    "ios_answer_nil:",
    ".set ios_cleared, {cleared}",
    ".rept {cleared} / {at_once}",
    ".set ios_cleared, ios_cleared - {at_once}",
    "str wzr, [x8, #ios_cleared]",
    ".endr",
    "mov x0, #0",
    "mov x1, #0",
    "movi d0, #0",
    "movi d1, #0",
    "movi d2, #0",
    "movi d3, #0",
    "ret",
    cleared = const CLEARED_BYTES,
    at_once = const CLEARED_AT_ONCE,
);

extern "C" {
    fn ios_answer_nil();
}
