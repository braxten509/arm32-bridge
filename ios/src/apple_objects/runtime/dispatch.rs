//! ARM64 Objective-C message dispatch trampolines, `+initialize`, KVO hooks, and Rust `send`.
//!
//! Re-exported by `apple_objects::runtime` for game `objc_msgSend` calls, framework stand-ins,
//! forwarding, and the 32-bit bridge. Uses `super`, `super::diagnostics`, `super::super::forward`,
//! `crate::loader::report`, and `crate::fw::{exception, object}`.
//!
//! Main parts, in order: cache constants and thread-local state, ARM64 assembly trampolines,
//! Rust-callable lookup and message send (`imp_for`, `responds`, `imp_to_tell`, `send`), `find_method`,
//! `#[no_mangle]` trampoline callbacks, `+initialize`, and KVO/word-call helpers.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, OnceLock};

use super::super::forward;
use super::diagnostics::{message_trace, missing_method, trace_message};
use super::{lock, sel, swift_classes, Class, Id, Imp, Init, Sel};
use crate::apple_system::threads::lasting::Lasting;

const FOUND_CACHE_SIZE: usize = 64;
const FOUND_CACHE_MASK: usize = FOUND_CACHE_SIZE - 1;
const CLASS_HASH_SHIFT: usize = 4;
const SELECTOR_HASH_SHIFT: usize = 3;
const MAX_WORD_ARGUMENTS: usize = 12;
/// How many of them fit in the registers after the receiver and the selector (x2-x7).
const REGISTER_WORD_ARGUMENTS: usize = 6;

static INIT_DONE: Condvar = Condvar::new();

/// Grows whenever a method is added or a class gets another parent: the only changes that make
/// a method found earlier the wrong one (an initialized class stays initialized).
pub(super) static METHODS_CHANGED: AtomicU64 = AtomicU64::new(0);

/// A thread's observed setters under way (innermost last): the object, the key,
/// and the setter's own code.
static KVO_SETTERS: Lasting<RefCell<Vec<(Id, String, Imp)>>> = Lasting::new();

thread_local! {
    /// This thread's recent `imp_for` answers for initialized classes:
    /// (class, selector, code, METHODS_CHANGED when found).
    static FOUND: [Cell<(Class, Sel, Imp, u64)>; FOUND_CACHE_SIZE] =
        const { [const { Cell::new((0, 0, 0, 0)) }; FOUND_CACHE_SIZE] };
}

std::arch::global_asm!(
    ".globl ios_objc_msgSend",
    ".p2align 2",
    "ios_objc_msgSend:",
    ".cfi_startproc",
    "cbz x0, 9f",
    "stp x29, x30, [sp, #-224]!",
    ".cfi_def_cfa_offset 224",
    ".cfi_offset x29, -224",
    ".cfi_offset x30, -216",
    "mov x29, sp",
    "stp x0, x1, [sp, #16]",
    "stp x2, x3, [sp, #32]",
    "stp x4, x5, [sp, #48]",
    "stp x6, x7, [sp, #64]",
    "str x8, [sp, #80]",
    "stp q0, q1, [sp, #96]",
    "stp q2, q3, [sp, #128]",
    "stp q4, q5, [sp, #160]",
    "stp q6, q7, [sp, #192]",
    "mov x2, x30",
    // The saved receiver: forwarding may replace it (see forward.rs).
    "add x3, sp, #16",
    "bl ios_objc_lookup",
    "mov x16, x0",
    "ldp q6, q7, [sp, #192]",
    "ldp q4, q5, [sp, #160]",
    "ldp q2, q3, [sp, #128]",
    "ldp q0, q1, [sp, #96]",
    "ldr x8, [sp, #80]",
    "ldp x6, x7, [sp, #64]",
    "ldp x4, x5, [sp, #48]",
    "ldp x2, x3, [sp, #32]",
    "ldp x0, x1, [sp, #16]",
    "ldp x29, x30, [sp], #224",
    ".cfi_def_cfa_offset 0",
    ".cfi_restore x29",
    ".cfi_restore x30",
    "br x16",
    "9:",
    "mov x1, #0",
    "movi d0, #0",
    "movi d1, #0",
    "movi d2, #0",
    "movi d3, #0",
    "ret",
    ".cfi_endproc",
    // objc_msgSendSuper2(struct { id receiver; Class current; } *, SEL, ...)
    ".globl ios_objc_msgSendSuper2",
    ".p2align 2",
    "ios_objc_msgSendSuper2:",
    ".cfi_startproc",
    "mov x9, #1",
    "b 8f",
    ".globl ios_objc_msgSendSuper",
    ".p2align 2",
    "ios_objc_msgSendSuper:",
    "mov x9, #0",
    "8:",
    "cbz x0, 7f",
    "ldr x10, [x0]",
    "cbz x10, 7f",
    "stp x29, x30, [sp, #-224]!",
    ".cfi_def_cfa_offset 224",
    ".cfi_offset x29, -224",
    ".cfi_offset x30, -216",
    "mov x29, sp",
    "stp x0, x1, [sp, #16]",
    "stp x2, x3, [sp, #32]",
    "stp x4, x5, [sp, #48]",
    "stp x6, x7, [sp, #64]",
    "str x8, [sp, #80]",
    "stp q0, q1, [sp, #96]",
    "stp q2, q3, [sp, #128]",
    "stp q4, q5, [sp, #160]",
    "stp q6, q7, [sp, #192]",
    "mov x2, x9",
    "mov x3, x30",
    // The saved x0 (the pair) becomes the receiver the method gets.
    "add x4, sp, #16",
    "bl ios_objc_lookup_super",
    "mov x16, x0",
    "ldp q6, q7, [sp, #192]",
    "ldp q4, q5, [sp, #160]",
    "ldp q2, q3, [sp, #128]",
    "ldp q0, q1, [sp, #96]",
    "ldr x8, [sp, #80]",
    "ldp x6, x7, [sp, #64]",
    "ldp x4, x5, [sp, #48]",
    "ldp x2, x3, [sp, #32]",
    "ldp x0, x1, [sp, #16]",
    "ldp x29, x30, [sp], #224",
    ".cfi_def_cfa_offset 0",
    ".cfi_restore x29",
    ".cfi_restore x30",
    "br x16",
    "7:",
    "mov x0, #0",
    "mov x1, #0",
    "movi d0, #0",
    "movi d1, #0",
    "movi d2, #0",
    "movi d3, #0",
    "ret",
    ".cfi_endproc",
    // A setter of an observed key, sent by objc_msgSend (see observed_setter
    // below): -willChangeValueForKey:, the setter with the caller's
    // registers, -didChangeValueForKey:, the setter's result registers back.
    ".globl ios_kvo_setter",
    ".p2align 2",
    "ios_kvo_setter:",
    "stp x29, x30, [sp, #-224]!",
    "mov x29, sp",
    "stp x0, x1, [sp, #16]",
    "stp x2, x3, [sp, #32]",
    "stp x4, x5, [sp, #48]",
    "stp x6, x7, [sp, #64]",
    "str x8, [sp, #80]",
    "stp q0, q1, [sp, #96]",
    "stp q2, q3, [sp, #128]",
    "stp q4, q5, [sp, #160]",
    "stp q6, q7, [sp, #192]",
    "bl ios_kvo_will",
    "mov x16, x0",
    "ldp q6, q7, [sp, #192]",
    "ldp q4, q5, [sp, #160]",
    "ldp q2, q3, [sp, #128]",
    "ldp q0, q1, [sp, #96]",
    "ldr x8, [sp, #80]",
    "ldp x6, x7, [sp, #64]",
    "ldp x4, x5, [sp, #48]",
    "ldp x2, x3, [sp, #32]",
    "ldp x0, x1, [sp, #16]",
    "blr x16",
    "stp x0, x1, [sp, #16]",
    "stp q0, q1, [sp, #96]",
    "stp q2, q3, [sp, #128]",
    "bl ios_kvo_did",
    "ldp q2, q3, [sp, #128]",
    "ldp q0, q1, [sp, #96]",
    "ldp x0, x1, [sp, #16]",
    "ldp x29, x30, [sp], #224",
    "ret",
);

extern "C" {
    fn ios_kvo_setter();
    pub fn ios_objc_msgSend();
    pub fn ios_objc_msgSendSuper2();
    pub fn ios_objc_msgSendSuper();
}

/// Finds the code for a message, for calls from our own Rust code.
pub fn imp_for(receiver: Id, selector: Sel) -> Option<Imp> {
    if receiver == 0 {
        return None;
    }
    let class = unsafe { *(receiver as *const usize) };
    let slot = found_slot(class, selector);
    let (cached_class, cached_selector, implementation, changes) = FOUND.with(|cache| cache[slot].get());
    if cached_class == class && cached_selector == selector && changes == METHODS_CHANGED.load(Ordering::Acquire) {
        return Some(implementation);
    }
    if !lock().classes.contains_key(&class) {
        swift_classes::realize_at_first_message(receiver);
    }
    let (isa, is_class) = {
        let mut runtime = lock();
        let (isa, is_class) = (runtime.class_of(receiver), runtime.is_class_object(receiver));
        // A parent's +initialize may finish its child first, so every class
        // up the chain must be Done.
        let start = if is_class { receiver } else { isa };
        let mut current = start;
        let known = runtime.chain_done.contains(&start);
        let all_done = known
            || loop {
                match runtime.classes.get(&current) {
                    Some(record) if record.init == Init::Done => current = record.superclass,
                    Some(_) => break false,
                    None => break current == 0,
                }
            };
        if all_done {
            if !known {
                runtime.chain_done.insert(start);
            }
            // Read under the lock, so no method was added in between.
            let changes = METHODS_CHANGED.load(Ordering::Acquire);
            let implementation = runtime.lookup(isa, selector)?;
            FOUND.with(|cache| cache[found_slot(isa, selector)].set((isa, selector, implementation, changes)));
            return Some(implementation);
        }
        (isa, is_class)
    };
    ensure_initialized(if is_class { receiver } else { isa });
    lock().lookup(isa, selector)
}

/// Whether an object wants a message, as Apple's libraries ask before they tell a delegate.
///
/// A program's own `respondsToSelector:` decides: go-betweens say yes to what they pass on.
pub fn responds(receiver: Id, selector_name: &str) -> bool {
    let selector = sel(selector_name);
    own_answer(receiver, selector).unwrap_or_else(|| imp_for(receiver, selector).is_some())
}

/// What a program's own `respondsToSelector:` says; nothing when the object has only ours.
fn own_answer(receiver: Id, selector: Sel) -> Option<bool> {
    static ASKED: OnceLock<Sel> = OnceLock::new();
    let asked = *ASKED.get_or_init(|| sel("respondsToSelector:"));
    let Some(found) = imp_for(receiver, asked) else {
        // An `NSProxy` passes on this question like any other.
        let passes_on = receiver != 0 && imp_for(receiver, sel("forwardInvocation:")).is_some();
        return passes_on.then(|| send(receiver, "respondsToSelector:", &[selector]) & 0xFF != 0);
    };
    if found == crate::apple::shared::object::plain_responds() {
        return None;
    }
    // SAFETY: every `respondsToSelector:` takes the object, its selector and the one asked about.
    let function: extern "C-unwind" fn(Id, Sel, Sel) -> u8 = unsafe { std::mem::transmute(found) };
    Some(function(receiver, asked, selector) != 0)
}

/// Finds the code for a message to a delegate: its own method, or the passing on of messages it says it wants.
pub fn imp_to_tell(receiver: Id, selector: Sel) -> Option<Imp> {
    match own_answer(receiver, selector) {
        Some(false) => None,
        Some(true) => Some(imp_for(receiver, selector).unwrap_or_else(crate::apple_objects::message_forward::address)),
        None => imp_for(receiver, selector),
    }
}

/// Sends a message from Rust with up to twelve pointer-sized arguments.
pub fn send(receiver: Id, selector_name: &str, arguments: &[usize]) -> usize {
    let selector = sel(selector_name);
    if receiver == 0 || crate::apple::core_data::exception::pending() {
        return 0;
    }
    let mut receiver = receiver;
    let implementation = match imp_for(receiver, selector) {
        Some(implementation) => implementation,
        None => {
            let (isa, is_class) = {
                let runtime = lock();
                (runtime.class_of(receiver), runtime.is_class_object(receiver))
            };
            // Forwarded like objc_msgSend's (the arguments are in registers alike).
            forward::after_miss(&mut receiver, isa, selector, 0)
                .unwrap_or_else(|| missing_method(isa, is_class, selector, 0))
        }
    };
    // A setter of an observed key: announced around the call (fw/object.rs).
    if crate::apple::shared::object::is_observed_setter(selector) {
        if let Some(key) = crate::apple::shared::object::observed_setter_key(receiver, selector_name) {
            crate::apple::shared::object::will_change(receiver, &key);
            let result = call_with_words(implementation, receiver, selector, arguments);
            crate::apple::shared::object::did_change(receiver, &key);
            return result;
        }
    }
    call_with_words(implementation, receiver, selector, arguments)
}

/// objc_msgSend's search: the method `*receiver` runs for `selector`, forwarded
/// when there is none (which may name another receiver; see forward.rs).
pub(crate) fn find_method(receiver: &mut Id, selector: Sel, caller: usize) -> Imp {
    let receiver_now = *receiver;
    let (isa, is_class) = class_for_message(receiver_now, selector, caller);
    let found = lock().lookup(isa, selector);
    match found {
        Some(implementation) => implementation,
        None => forward::after_miss(receiver, isa, selector, caller)
            .unwrap_or_else(|| missing_method(isa, is_class, selector, caller)),
    }
}

#[no_mangle]
extern "C-unwind" fn ios_objc_lookup(receiver: Id, selector: Sel, caller: usize, saved_receiver: *mut Id) -> Imp {
    let mut receiver = receiver;
    let implementation = find_method(&mut receiver, selector, caller);
    unsafe { *saved_receiver = receiver };
    observed_setter(receiver, selector, implementation).unwrap_or(implementation)
}

#[no_mangle]
extern "C-unwind" fn ios_objc_lookup_super(
    pair: *const [usize; 2],
    selector: Sel,
    second_form: usize,
    caller: usize,
    saved_receiver: *mut Id,
) -> Imp {
    let [mut receiver, current] = unsafe { *pair };
    let start = if second_form != 0 {
        lock()
            .classes
            .get(&current)
            .map(|record| record.superclass)
            .unwrap_or(0)
    } else {
        current
    };
    let is_class = lock().is_class_object(receiver);
    let found = lock().lookup(start, selector);
    let implementation = match found {
        Some(implementation) => implementation,
        None => forward::after_miss(&mut receiver, start, selector, caller)
            .unwrap_or_else(|| missing_method(start, is_class, selector, caller)),
    };
    unsafe { *saved_receiver = receiver };
    implementation
}

#[no_mangle]
extern "C" fn ios_kvo_will() -> Imp {
    let (object, key, implementation) = KVO_SETTERS
        .with(|stack| stack.borrow().last().cloned())
        .expect("a KVO setter was looked up");
    crate::apple::shared::object::will_change(object, &key);
    implementation
}

#[no_mangle]
extern "C" fn ios_kvo_did() {
    if let Some((object, key, _)) = KVO_SETTERS.with(|stack| stack.borrow_mut().pop()) {
        crate::apple::shared::object::did_change(object, &key);
    }
}

fn this_thread() -> u64 {
    unsafe { libc::pthread_self() as u64 }
}

/// Sends +initialize the first time a class is used: parents first, one
/// class at a time. Other threads wait until it finishes; the thread running
/// it may use the class meanwhile (as on Apple's runtime).
pub(crate) fn ensure_initialized(class: Class) {
    let chain: Vec<Class> = {
        let runtime = lock();
        let mut chain = Vec::new();
        let mut current = class;
        while current != 0 {
            match runtime.classes.get(&current) {
                Some(record) => {
                    if record.init != Init::Done {
                        chain.push(current);
                    }
                    current = record.superclass;
                }
                None => break,
            }
        }
        chain
    };
    let current_thread = this_thread();
    let initialize = sel("initialize");
    for &entry in chain.iter().rev() {
        let mut runtime = lock();
        loop {
            match runtime.classes[&entry].init {
                Init::Done => break,
                Init::Running(owner) if owner == current_thread => break,
                Init::Running(_) => {
                    runtime = INIT_DONE.wait(runtime).unwrap_or_else(|poisoned| poisoned.into_inner());
                }
                Init::No => {
                    runtime.classes.get_mut(&entry).unwrap().init = Init::Running(current_thread);
                    let meta = runtime.classes[&entry].partner;
                    let implementation = runtime.lookup(meta, initialize);
                    drop(runtime);
                    swift_classes::set_up_swift_class(entry);
                    if let Some(implementation) = implementation {
                        let initializer: extern "C" fn(Id, Sel) -> Id = unsafe { std::mem::transmute(implementation) };
                        initializer(entry, initialize);
                    }
                    runtime = lock();
                    runtime.classes.get_mut(&entry).unwrap().init = Init::Done;
                    INIT_DONE.notify_all();
                    break;
                }
            }
        }
    }
}

/// objc_msgSend's code for a setter of a key someone observes on
/// `receiver`: ios_kvo_setter, which announces the change around `implementation`,
/// as Apple's KVO subclass does (see fw/object.rs).
fn observed_setter(receiver: Id, selector: Sel, implementation: Imp) -> Option<Imp> {
    if !crate::apple::shared::object::is_observed_setter(selector) {
        return None;
    }
    let name = lock().sel_name(selector);
    let key = crate::apple::shared::object::observed_setter_key(receiver, &name)?;
    KVO_SETTERS.with(|stack| stack.borrow_mut().push((receiver, key, implementation)));
    Some(ios_kvo_setter as Imp)
}

/// The receiver's class (initialized) and whether the receiver is a class.
fn class_for_message(receiver: Id, selector: Sel, caller: usize) -> (Class, bool) {
    let (isa, is_class, known) = {
        let runtime = lock();
        let isa = runtime.class_of(receiver);
        let record = runtime.classes.get(&isa);
        (isa, record.map(|entry| entry.meta).unwrap_or(false), record.is_some())
    };
    if !known && swift_classes::realize_at_first_message(receiver) {
        return class_for_message(receiver, selector, caller);
    }
    if !known {
        let name = lock().sel_name(selector);
        crate::log!("STOP: message {name} sent to {receiver:#x}, which is not an object we know (isa {isa:#x})");
        crate::log!("  call chain:{}", crate::loader::report::call_chain());
        crate::loader::report::finish(1);
    }
    ensure_initialized(if is_class { receiver } else { isa });
    if let Some(pattern) = message_trace() {
        trace_message(pattern, isa, is_class, selector, caller);
    }
    (isa, is_class)
}

fn found_slot(class: Class, selector: Sel) -> usize {
    ((class >> CLASS_HASH_SHIFT) ^ (selector >> SELECTOR_HASH_SHIFT)) & FOUND_CACHE_MASK
}

/// Calls `implementation` with every argument register x2-x7 set: the words sent, then zeros.
///
/// A method that takes more arguments than were sent (such as a 32-bit game method typed
/// with three objects, called through `performSelector:withObject:`) reads nil for the rest
/// instead of stale register values. Extra registers are harmless to methods taking fewer.
/// Words after the sixth go on the stack, where the called method looks for them.
fn call_with_words(implementation: Imp, receiver: Id, selector: Sel, arguments: &[usize]) -> usize {
    assert!(arguments.len() <= MAX_WORD_ARGUMENTS, "send: too many arguments");
    let mut words = [0usize; MAX_WORD_ARGUMENTS];
    words[..arguments.len()].copy_from_slice(arguments);
    if arguments.len() > REGISTER_WORD_ARGUMENTS {
        return unsafe { call_with_stack_words(implementation, receiver, selector, &words) };
    }
    unsafe {
        std::mem::transmute::<Imp, extern "C-unwind" fn(Id, Sel, usize, usize, usize, usize, usize, usize) -> usize>(
            implementation,
        )(
            receiver, selector, words[0], words[1], words[2], words[3], words[4], words[5],
        )
    }
}

/// Calls `implementation` with six words in registers and six on the stack.
#[cold]
unsafe fn call_with_stack_words(
    implementation: Imp,
    receiver: Id,
    selector: Sel,
    words: &[usize; MAX_WORD_ARGUMENTS],
) -> usize {
    type ManyWords = extern "C-unwind" fn(
        Id,
        Sel,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
    ) -> usize;
    let [first, second, third, fourth, fifth, sixth, seventh, eighth, ninth, tenth, eleventh, twelfth] = *words;
    std::mem::transmute::<Imp, ManyWords>(implementation)(
        receiver, selector, first, second, third, fourth, fifth, sixth, seventh, eighth, ninth, tenth, eleventh,
        twelfth,
    )
}
