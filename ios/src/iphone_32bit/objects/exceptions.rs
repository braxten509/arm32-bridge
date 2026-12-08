//! Objective-C exceptions for 32-bit games using Apple's armv7 SjLj unwinding layout.
//!
//! Used by `iphone_32bit/mod.rs`, `objects::wire`, and `objects::functions` to wire guest
//! exception throwing, catching, uncaught-handler callbacks, and host-to-guest SjLj barriers.
//! Uses `super::functions`, `crate::iphone_32bit`, and `arm32_bridge::engine::runtime`.
//!
//! - `objc_exception_throw(object)` allocates a C++ exception holding `{ object, type_info }`
//!   and tail-calls the guest's `__cxa_throw` so unwinding stays in guest code.
//! - `objc_ehtype_vtable` answers catch-clause checks through [`do_catch`], while
//!   `__objc_personality_v0`, `objc_begin_catch`, `objc_end_catch`, `objc_exception_rethrow`,
//!   and `objc_terminate` bind directly to `libguest32cxx.so` (libc++abi).
//! - Uncaught Objective-C exceptions call the game's `NSSetUncaughtExceptionHandler` callback
//!   before faulting, matching `apple::core_data::exception::uncaught`.
//!
//! Main parts, in order: runtime symbol constants and statics, the SjLj `Barrier` type, public
//! setup/throw/catch/terminate entry points, and private guest-memory helpers.

use super::functions::{class_name, describe_exception, superclass, Ctx};
use crate::iphone_32bit::{alloc_permanent, cstring_permanent};
use arm32_bridge::engine::runtime::{self, mem, GuestCpu, Ret, Uc};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::OnceLock;

/// Program imports bound directly to the guest C++ runtime's exports: `(import, export)`.
const ALIASES: [(&str, &str); 5] = [
    ("__objc_personality_v0", "__gxx_personality_sj0"),
    ("objc_begin_catch", "__cxa_begin_catch"),
    ("objc_end_catch", "__cxa_end_catch"),
    ("objc_exception_rethrow", "__cxa_rethrow"),
    ("objc_terminate", "_ZSt9terminatev"),
];

/// Engine-level function name for `objc_exception_throw`, registered by `wire.rs`.
pub const THROW: &str = "objc_exception_throw";
/// Engine-level stub name answering false for unused `objc_ehtype_vtable` slots.
pub const ANSWER_FALSE: &str = "gamebridge_objc_ehtype_false";
/// Engine-level stub name for the `objc_ehtype_vtable` `can_catch` slot.
pub const DO_CATCH: &str = "gamebridge_objc_ehtype_do_catch";
/// Engine-level stub name for the installed `std::terminate` handler.
pub const TERMINATE: &str = "gamebridge_objc_terminate";
/// Engine-level stub name for the host-to-guest SjLj barrier personality.
pub const BARRIER: &str = "gamebridge_sjlj_barrier";

/// Byte offset from `objc_ehtype_vtable` base to the pointer stored in `type_info`.
const VTABLE_ADDRESS_OFFSET: u32 = 8;
/// Byte size of the `{ object, type_info_vtable, name, class }` exception payload.
const EXCEPTION_RECORD_SIZE: u32 = 16;
/// Maximum superclass chain hops when matching an exception class in [`do_catch`].
const MAX_SUPERCLASS_HOPS: usize = 64;
/// Byte offset of slot 18 in the thread TLS block holding the SjLj list head.
const TLS_SJLJ_LIST_OFFSET: u32 = 18 * 4;
/// Safety margin below `stack_top` placed in a barrier's jump buffer.
const BARRIER_STACK_MARGIN: u32 = 64;

/// Size and field offsets of `_Unwind_FunctionContext` (`prev`, `resumeLocation`,
/// `resumeParameters[4]`, `personality`, `lsda`, and jump buffer `(r7, pc, sp)`).
const CONTEXT_SIZE: u32 = 48;
const ESCAPED: u32 = 8;
const PERSONALITY: u32 = 24;
const JUMP_BUFFER: u32 = 32;

/// Unwind action bit indicating the search phase.
const SEARCH_PHASE: u32 = 1;
/// `_URC_HANDLER_FOUND`: barrier personality claims the exception during search.
const URC_HANDLER_FOUND: u32 = 6;
/// `_URC_INSTALL_CONTEXT`: barrier personality redirects unwinding to the return trap.
const URC_INSTALL_CONTEXT: u32 = 7;

/// The game's uncaught exception handler (a guest function address; 0 means none).
static UNCAUGHT: AtomicU32 = AtomicU32::new(0);
/// The previous `std::terminate` handler before ours (called for C++ exceptions).
static OLD_TERMINATE: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// Barrier contexts free for reuse (allocated in permanent guest memory).
    static FREE_BARRIERS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

/// An SjLj context for one host-to-guest call that stops guest unwinding at the boundary.
///
/// Without this barrier, a thrown game exception could `longjmp` past host frames into an outer
/// game frame, leaving the host call unfinished. Its personality catches every exception and
/// lands the unwinder on the call's return trap.
pub struct Barrier {
    address: u32,
    top: u32,
    previous: u32,
}

impl Barrier {
    /// Registers a barrier context for the guest call about to run on `engine`.
    pub fn push(engine: &Uc) -> Barrier {
        let address = FREE_BARRIERS
            .with(|barriers| barriers.borrow_mut().pop())
            .unwrap_or_else(|| alloc_permanent(CONTEXT_SIZE, 8));
        let top = engine.get_data().tls_block + TLS_SJLJ_LIST_OFFSET;
        let memory = mem();
        let previous = memory.read_u32(top);
        unsafe { std::ptr::write_bytes(memory.host(address), 0, CONTEXT_SIZE as usize) };
        memory.write_u32(address, previous);
        // Stub addresses live for the process; only the context and return trap change per call.
        static PERSONALITY_STUB: OnceLock<u32> = OnceLock::new();
        memory.write_u32(
            address + PERSONALITY,
            *PERSONALITY_STUB.get_or_init(|| runtime::stub_for(BARRIER)),
        );
        memory.write_u32(address + JUMP_BUFFER + 4, runtime::next_return_trap(engine));
        memory.write_u32(
            address + JUMP_BUFFER + 8,
            engine.get_data().stack_top - BARRIER_STACK_MARGIN,
        );
        memory.write_u32(top, address);
        Barrier { address, top, previous }
    }

    /// Unregisters the barrier and returns the escaped `_Unwind_Exception` address, if any.
    pub fn pop(self) -> Option<u32> {
        let memory = mem();
        let escaped = memory.read_u32(self.address + ESCAPED);
        memory.write_u32(self.top, self.previous);
        FREE_BARRIERS.with(|barriers| barriers.borrow_mut().push(self.address));
        (escaped != 0).then_some(escaped)
    }
}

/// Records the guest function installed via `NSSetUncaughtExceptionHandler`.
pub fn set_uncaught_handler(handler: u32) {
    UNCAUGHT.store(handler, Ordering::SeqCst);
}

/// Returns the guest function installed via `NSSetUncaughtExceptionHandler` (0 if none).
pub fn uncaught_handler() -> u32 {
    UNCAUGHT.load(Ordering::SeqCst)
}

/// Builds and caches `objc_ehtype_vtable` in permanent guest memory.
///
/// Follows Apple's objc4 layout: offset, RTTI, two destructors, two legacy `type_info` slots,
/// `can_catch`, and three lookup slots that answer false. Guest code points 8 bytes past base.
pub fn vtable() -> u32 {
    static VTABLE: OnceLock<u32> = OnceLock::new();
    *VTABLE.get_or_init(|| {
        let answer_false = runtime::stub_for(ANSWER_FALSE);
        // Use a real class type_info as RTTI so C++ dynamic_cast finds no match safely.
        let rtti = export("_ZTISt9type_info").unwrap_or(0);
        write_words(&[
            0,
            rtti,
            answer_false,
            answer_false,
            answer_false,
            answer_false,
            runtime::stub_for(DO_CATCH),
            answer_false,
            answer_false,
            answer_false,
        ])
    })
}

/// Returns `OBJC_EHTYPE_id`, the `type_info` for `@catch (id e)` that catches every ObjC object.
pub fn id_type() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| write_words(&[vtable() + VTABLE_ADDRESS_OFFSET, cstring_permanent("id"), 0]))
}

/// Allocates a framework class's exception `type_info` (such as `OBJC_EHTYPE_$_NSException`).
pub fn framework_type(name: &'static str, class: u32) -> u32 {
    write_words(&[vtable() + VTABLE_ADDRESS_OFFSET, cstring_permanent(name), class])
}

/// Binds exception runtime aliases to `libguest32cxx.so` and installs our terminate handler.
///
/// Runs once the guest C++ runtime is loaded, before loading the 32-bit game binary.
pub fn setup(engine: &mut Uc) -> Result<(), String> {
    {
        let mut shared = runtime::shared();
        for (import_name, target_name) in ALIASES {
            let address = *shared
                .guest_exports
                .get(target_name)
                .ok_or_else(|| format!("the C++ runtime has no {target_name}"))?;
            shared.guest_exports.entry(import_name.to_string()).or_insert(address);
            for library in ["/usr/lib/libobjc.A.dylib", "/usr/lib/libobjc.dylib"] {
                shared
                    .macho_exports
                    .entry(library.to_owned())
                    .or_default()
                    .insert(import_name.to_owned(), address);
            }
        }
    }
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    if !INSTALLED.swap(true, Ordering::SeqCst) {
        let set_terminate = export("_ZSt13set_terminatePFvvE").ok_or("the C++ runtime has no std::set_terminate")?;
        let previous_handler = runtime::call_guest(engine, set_terminate, &[runtime::stub_for(TERMINATE)])? as u32;
        OLD_TERMINATE.store(previous_handler, Ordering::SeqCst);
    }
    Ok(())
}

/// Implements `objc_exception_throw(object)` by tail-calling `__cxa_throw`.
///
/// Allocates Apple's 16-byte exception record through `__cxa_allocate_exception` and redirects
/// `LR` to `__cxa_throw(record, &record->type_info, 0)` so SjLj unwinding stays in guest code.
pub fn throw(engine: &mut Uc, context: &Ctx, object: u32) -> Ret {
    let (Some(allocate), Some(cxa_throw)) = (export("__cxa_allocate_exception"), export("__cxa_throw")) else {
        runtime::stop_with_fault(
            engine,
            format!(
                "the game threw an Objective-C exception ({}), with no C++ runtime",
                describe_exception(context, object)
            ),
        );
        return Ret::Void;
    };
    let record = match runtime::call_guest(engine, allocate, &[EXCEPTION_RECORD_SIZE]) {
        Ok(record) => record as u32,
        Err(error) => {
            runtime::stop_with_fault(engine, format!("objc_exception_throw: {error}"));
            return Ret::Void;
        }
    };
    let class = if object == 0 { 0 } else { context.word(object) };
    let name = context.name(&class_name(context, class));
    for (i, word) in [object, vtable() + VTABLE_ADDRESS_OFFSET, name, class]
        .iter()
        .enumerate()
    {
        mem().write_u32(record + 4 * i as u32, *word);
    }
    engine.set_reg(0, record);
    engine.set_reg(1, record + 4);
    engine.set_reg(2, 0);
    // The stand-in returns to LR: __cxa_throw never returns once SjLj unwinding starts.
    engine.set_reg(runtime::LR, cxa_throw);
    Ret::Jumped
}

/// Implements `objc_ehtype_vtable`'s `can_catch` check for Objective-C `@catch` clauses.
///
/// Matches `thrown_type` against `catch_type` (any class in the superclass chain, or
/// `OBJC_EHTYPE_id`). As in objc4, replaces `*adjusted` with the thrown exception object itself
/// so `objc_begin_catch` returns the object directly.
pub fn do_catch(context: &Ctx, catch_type: u32, thrown_type: u32, adjusted: u32) -> bool {
    if thrown_type == 0 || context.word(thrown_type) != vtable() + VTABLE_ADDRESS_OFFSET {
        return false; // A C++ exception.
    }
    let object = context.word(context.word(adjusted));
    context.set_word(adjusted, object);
    if catch_type == id_type() {
        return true;
    }
    let wanted = context.word(catch_type + 8);
    let wanted_name = if wanted == 0 {
        context.cstr(context.word(catch_type + 4))
    } else {
        String::new()
    };
    let mut class = if object == 0 { 0 } else { context.word(object) };
    for _ in 0..MAX_SUPERCLASS_HOPS {
        if class == 0 {
            break;
        }
        if class == wanted || (wanted == 0 && class_name(context, class) == wanted_name) {
            return true;
        }
        class = superclass(context, class);
    }
    false
}

/// Personality routine for [`Barrier`] contexts during SjLj unwinding.
///
/// Claims the exception in the search phase (`_URC_HANDLER_FOUND`), then records the exception
/// pointer on the barrier context and returns `_URC_INSTALL_CONTEXT` in the unwind phase.
pub fn barrier_personality(actions: u32, exception: u32, unwind_context: u32) -> u32 {
    if actions & SEARCH_PHASE != 0 {
        return URC_HANDLER_FOUND;
    }
    mem().write_u32(unwind_context + ESCAPED, exception);
    URC_INSTALL_CONTEXT
}

/// Extracts and finishes an Objective-C exception that escaped a host-to-guest call.
///
/// Calls `__cxa_begin_catch`, inspects the thrown type, and ends the catch so host code can
/// propagate it when `carried` is true. Non-ObjC exceptions or uncarried escapes invoke
/// [`terminate`] and return the fault message.
pub fn take_escaped(engine: &mut Uc, context: &Ctx, exception: u32, carried: bool) -> Result<u32, String> {
    let (Some(begin_catch), Some(current_type), Some(end_catch)) = (
        export("__cxa_begin_catch"),
        export("__cxa_current_exception_type"),
        export("__cxa_end_catch"),
    ) else {
        return Err("a game exception escaped, with no C++ runtime".into());
    };
    runtime::call_guest(engine, begin_catch, &[exception])?;
    let thrown_type = runtime::call_guest(engine, current_type, &[])? as u32;
    // objc_exception_throw's record { object, type_info... }: type_info sits at record + 4.
    let is_objc = thrown_type != 0 && context.word(thrown_type) == vtable() + VTABLE_ADDRESS_OFFSET;
    if !is_objc || !carried {
        terminate(engine, context);
        return Err(engine
            .get_data()
            .fault
            .clone()
            .unwrap_or_else(|| "an uncaught game exception".into()));
    }
    let object = context.word(thrown_type - 4);
    runtime::call_guest(engine, end_catch, &[])?;
    Ok(object)
}

/// Handles uncaught Objective-C and C++ exceptions for the installed `std::terminate` hook.
///
/// Objective-C exceptions invoke the game's uncaught handler (if set) and stop the guest with a
/// descriptive fault; C++ exceptions chain to the previous terminate handler before faulting.
pub fn terminate(engine: &mut Uc, context: &Ctx) -> Ret {
    let thrown_type =
        match export("__cxa_current_exception_type").map(|function| runtime::call_guest(engine, function, &[])) {
            Some(Ok(type_address)) => type_address as u32,
            _ => 0,
        };
    if thrown_type != 0 && context.word(thrown_type) == vtable() + VTABLE_ADDRESS_OFFSET {
        let object = context.word(thrown_type - 4);
        let handler = uncaught_handler();
        if handler != 0 {
            crate::log!("uncaught Objective-C exception: calling the game's uncaught exception handler");
            if let Err(error) = runtime::call_guest(engine, handler, &[object]) {
                crate::log!("the game's uncaught exception handler failed: {error}");
            }
        }
        runtime::stop_with_fault(
            engine,
            format!(
                "uncaught Objective-C exception: {}",
                describe_exception(context, object)
            ),
        );
        return Ret::Void;
    }
    let previous_handler = OLD_TERMINATE.load(Ordering::SeqCst);
    if previous_handler != 0 {
        let _ = runtime::call_guest(engine, previous_handler, &[]);
    }
    runtime::stop_with_fault(engine, "std::terminate: an uncaught C++ exception".into());
    Ret::Void
}

fn export(name: &str) -> Option<u32> {
    runtime::shared().guest_exports.get(name).copied()
}

fn write_words(values: &[u32]) -> u32 {
    let address = alloc_permanent(values.len() as u32 * 4, 4);
    for (i, value) in values.iter().enumerate() {
        mem().write_u32(address + 4 * i as u32, *value);
    }
    address
}
