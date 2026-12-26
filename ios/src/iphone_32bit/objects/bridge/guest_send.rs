//! Guest-initiated Objective-C message sending (`objc_msgSend` and its super/stret variants).
//!
//! Used by `functions`, `forward`, `wire`, `bridge::lifecycle`, and unit tests to dispatch
//! 32-bit guest messages with KVO notifications, cached fast paths, and direct-jump handoff.
//!
//! Uses `arm32_bridge::engine::runtime`, `crate::apple`, `crate::apple_objects`,
//! `crate::iphone_32bit::{apple, game_fixes}` (the handle table, for dispatch objects' retain and
//! release), and sibling `bridge` and `objects` modules.
//!
//! Main parts, in order: thread-local jump and throw state, public jump/throw/send entry points,
//! internal throw helper, KVO setter detection, core dispatch (`send_unobserved`), and cached
//! host and game call helpers.

use std::cell::Cell;
use std::sync::{Arc, Mutex};

use arm32_bridge::engine::runtime as engine_runtime;

use crate::apple::core_data::exception;
use crate::apple::shared::{counted, object as shared_object};
use crate::apple_objects::runtime;
use crate::iphone_32bit::apple as guest_apple;
use crate::iphone_32bit::game_fixes;

use super::super::classes::{CachedSend, HostSend, Lookup, Super};
use super::super::convert::{self, CallPlan, GuestRet};
use super::super::encoding::{Signature, Ty};
use super::super::{forward, functions, mirror};
use super::block_signatures::fallback_block_signature;
use super::blocks::{end_wrapper_scope, set_guest_fallback_signature, wrapper_mark};
use super::lanes::{count_forwarded, count_looked_up, count_message, offer_to_lane, Route};
use super::lifecycle::{class_to_initialize, construct_pending, destruct, initialize};
use super::lookup::{host_signature, Target};
use super::proxies::Session;
use super::specials::{try_special_host_send, SpecialOutcome};
use super::{lock, u32_at, Bridge, GuestSide, SendKind, Special};

thread_local! {
    /// An exception game code raised (`-raise`, `+raise:format:`) for the
    /// runtime function handler to throw in the guest (it has the engine).
    static PENDING_THROW: Cell<Option<u32>> = const { Cell::new(None) };
    /// Set by the `objc_msgSend` stand-ins (`wire.rs`) for the message they send;
    /// the first send on this thread takes it, so nested sends never see it.
    static MAY_JUMP: Cell<bool> = const { Cell::new(false) };
    /// The game method that message goes to, and its `r0-r3`, for the stand-in
    /// to jump into (see `allow_jump`).
    static JUMP: Cell<Option<(u32, [u32; 4])>> = const { Cell::new(None) };
}

/// Controls whether the next guest send may hand off a plain game method to the stand-in.
///
/// When enabled, the `objc_msgSend` stand-in jumps directly into the target
/// method with the caller's stack intact, matching Apple's runtime so variadic
/// arguments beyond the method's static signature reach it unchanged.
pub fn allow_jump(on: bool) {
    MAY_JUMP.with(|flag| flag.set(on));
}

/// The game method to jump into `(imp, r0-r3)`, when the message left one.
pub fn take_jump() -> Option<(u32, [u32; 4])> {
    JUMP.with(|slot| slot.take())
}

/// The exception a message just raised on this thread, to be thrown.
pub fn take_pending_throw() -> Option<u32> {
    PENDING_THROW.with(|slot| slot.take())
}

/// `objc_msgSend` and friends. `words`: the call's argument words by index
/// (`r0-r3`, then the guest stack).
pub fn send_from_guest(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    kind: SendKind,
    words: &dyn Fn(u32) -> u32,
) -> Result<GuestRet, String> {
    let may_jump = MAY_JUMP.with(|flag| flag.take());
    // A setter of a key something observes on the receiver: announced
    // around the call, as Apple's KVO does (`apple::shared::object`). Not for
    // super calls: the setter the game sent already announces it.
    if kind == SendKind::Normal && shared_object::kvo_active() {
        if let Some((object, key)) = observed_setter(bridge, guest, words) {
            shared_object::will_change(object, &key);
            let result = send_unobserved(bridge, guest, kind, words, false);
            shared_object::did_change(object, &key);
            return result;
        }
    }
    send_unobserved(bridge, guest, kind, words, may_jump)
}

/// Throws `exception_object` (a host `NSException`) in the guest, as `-raise` does.
pub(crate) fn throw_in_guest(
    bridge: &mut Bridge,
    guest: &dyn GuestSide,
    exception_object: usize,
) -> Result<GuestRet, String> {
    let guest_exception = bridge.guest_object(guest, exception_object)?;
    set_pending_throw(guest_exception);
    Ok(GuestRet { r0: 0, r1: 0 })
}

pub(super) fn set_pending_throw(exception_object: u32) {
    PENDING_THROW.with(|slot| slot.set(Some(exception_object)));
}

/// The receiver (as the host knows it) and key, when this message is the
/// setter of an observed key.
fn observed_setter(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    words: &dyn Fn(u32) -> u32,
) -> Option<(runtime::Id, String)> {
    let (object, name) = {
        let mut state = lock(bridge);
        let receiver = words(0);
        if receiver == 0 || !shared_object::kvo_active() {
            return None;
        }
        if !shared_object::is_observed_setter(state.host_sel(guest, words(1))) {
            return None;
        }
        let name = state.selector_text(guest, words(1));
        if !(name.starts_with("set") || name.starts_with("_set")) {
            return None;
        }
        let name = name.to_string();
        (state.host_object(receiver)?, name)
    };
    let key = shared_object::observed_setter_key(object, &name)?;
    Some((object, key))
}

fn send_unobserved(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    kind: SendKind,
    words: &dyn Fn(u32) -> u32,
    may_jump: bool,
) -> Result<GuestRet, String> {
    let stret = matches!(kind, SendKind::Stret | SendKind::Super2Stret);
    let first = u32::from(stret);
    let mut state = lock(bridge);
    let selector = words(first + 1);
    // A message a game method answered before: straight to it, without the
    // lookups by name below (most of a busy game's message time).
    if matches!(kind, SendKind::Normal | SendKind::Stret) && !runtime::message_trace_on() {
        let receiver = words(first);
        if receiver != 0 {
            let isa = u32_at(guest, receiver);
            if let Some(send) = state.classes.cached_send(isa, selector) {
                if kind == SendKind::Normal {
                    offer_to_lane(&mut state, guest, isa, selector, send.imp);
                }
                drop(state);
                count_message(Route::CachedGame);
                return call_game_method(guest, send, words, may_jump);
            }
            if let Some(host) = state.classes.cached_host_send(isa, selector) {
                let host_receiver = state.host_object_for(guest, receiver)?;
                drop(state);
                if let Some(implementation) = runtime::imp_for(host_receiver, host.sel) {
                    count_message(Route::CachedHost);
                    return call_remembered_host(bridge, guest, words, &host, implementation);
                }
                state = lock(bridge);
            }
            if let Some(forwarder) = state.classes.cached_forward(isa, selector) {
                drop(state);
                count_message(Route::Forwarded);
                return forward::forward_remembered(bridge, guest, kind, words, receiver, forwarder);
            }
        }
    }
    let name = state.selector_name(guest, selector);
    // The class the lookup starts at (a super call's starting superclass).
    let start;
    // `(class, selector)` when the answer may be remembered: a game method
    // found in the game's own class chain, for a class whose `+initialize` is done.
    let mut cacheable = None;
    let (receiver, target) = match kind {
        SendKind::Normal | SendKind::Stret => {
            let receiver = words(first);
            if receiver == 0 {
                return Ok(GuestRet {
                    r0: if stret { words(0) } else { 0 },
                    r1: 0,
                });
            }
            // An ad service's class: nothing is done, as if it were nil.
            if state.ad_services.contains(&receiver) {
                return Ok(GuestRet {
                    r0: if stret { words(0) } else { 0 },
                    r1: 0,
                });
            }
            let isa = u32_at(guest, receiver);
            start = isa;
            if state.special(isa).is_some_and(Special::is_block) {
                drop(state);
                let context = functions::Ctx { bridge, g: guest };
                let result_word = match name.as_str() {
                    "copy" | "retain" => functions::block_copy(&context, receiver)?,
                    "release" => {
                        functions::block_release(&context, receiver)?;
                        0
                    }
                    "autorelease" | "self" => receiver,
                    other => return Err(format!("message {other} to a block")),
                };
                return Ok(GuestRet { r0: result_word, r1: 0 });
            }
            // Dispatch queues, groups, semaphores and sources cross as class-less handles. Apple's
            // are Objective-C objects, so blocks that capture one (and older code) retain and
            // release them with messages; here they last as long as the program, as on the 64-bit
            // side, so those messages change nothing.
            if isa == 0 && guest_apple::handle_to_host(receiver) != 0 {
                match name.as_str() {
                    "retain" | "autorelease" | "self" => return Ok(GuestRet { r0: receiver, r1: 0 }),
                    "release" => return Ok(GuestRet { r0: 0, r1: 0 }),
                    _ => {}
                }
            }
            if let Some(class) = class_to_initialize(&state, isa) {
                drop(state);
                initialize(bridge, guest, class)?;
                state = lock(bridge);
            }
            let target = state.resolve(isa, &name)?;
            if matches!(target, Target::Guest { .. })
                && matches!(state.classes.lookup(isa, &name), Lookup::Guest(_))
                && class_to_initialize(&state, isa).is_none()
            {
                cacheable = Some(isa);
            }
            (receiver, target)
        }
        SendKind::Super2 | SendKind::Super2Stret => {
            let pair = words(first);
            let (receiver, current) = (u32_at(guest, pair), u32_at(guest, pair + 4));
            let record = state
                .classes
                .class(current)
                .ok_or_else(|| format!("super call {name} from unknown class {current:#x}"))?;
            let (meta, superclass) = (record.meta, record.superclass.clone());
            start = match &superclass {
                Super::Game(parent) => *parent,
                Super::Framework(class) => {
                    let (class_address, metaclass_address) = state.framework_class(guest, class);
                    if meta {
                        metaclass_address
                    } else {
                        class_address
                    }
                }
                Super::None => return Err(format!("super call {name} from a root class")),
            };
            let target = match superclass {
                Super::Game(parent) => state.resolve_super(parent, &name)?,
                Super::Framework(class) => state.framework_target(&class, meta, &name, true)?,
                Super::None => return Err(format!("super call {name} from a root class")),
            };
            (receiver, target)
        }
    };
    // Test switch `IOS_TRACE_MESSAGES`: the same `"-[Class selector]"` lines the
    // host's messages get, with the guest's class names, and the first two
    // argument words (as numbers and as floats); a traced game method's
    // answer is logged too (it runs nested, not jumped into, for that).
    let mut traced = None;
    if runtime::message_trace_on() {
        let (class_name, class_is_meta) = state.class_display(u32_at(guest, receiver));
        if let Some(text) = runtime::traced_message_text(&class_name, class_is_meta, &name) {
            let (first_arg, second_arg) = (words(first + 2), words(first + 3));
            crate::log!(
                "32-bit message {text} ({first_arg:#x} {}, {second_arg:#x} {})",
                f32::from_bits(first_arg),
                f32::from_bits(second_arg)
            );
            traced = Some(text);
        }
    }
    let receiver_word = first;
    let get = |i: u32| if i == receiver_word { receiver } else { words(i) };
    let via_super_send = matches!(kind, SendKind::Super2 | SendKind::Super2Stret);
    match &target {
        _ if via_super_send => count_message(Route::Super),
        Target::Guest { .. } => {
            count_looked_up(&state, u32_at(guest, receiver), &name, "game ");
            count_message(Route::Game);
        }
        Target::Host { .. } => {
            count_looked_up(&state, u32_at(guest, receiver), &name, "host ");
            count_message(Route::Host);
        }
        Target::Missing(_) => {}
    }
    match target {
        Target::Missing(error) => {
            count_forwarded(&state, u32_at(guest, receiver), &name);
            drop(state);
            forward::forward_message(bridge, guest, kind, words, receiver, start, &error)
        }
        Target::Guest { imp, types } => {
            let send = CachedSend {
                imp,
                words: Signature::parse_method(&types)?.guest_total_words(),
            };
            // A game method a fix follows (`game_fixes.rs`) is not remembered,
            // so each call comes back here.
            let fixed = game_fixes::follows(&name, || state.class_display(u32_at(guest, receiver)).0);
            if let Some(isa) = cacheable.filter(|_| !fixed) {
                state.classes.remember_send(isa, selector, send);
                if kind == SendKind::Normal && traced.is_none() {
                    offer_to_lane(&mut state, guest, isa, selector, imp);
                }
            }
            drop(state);
            let result = call_game_method(guest, send, &get, may_jump && !fixed && traced.is_none())?;
            if let Some(text) = &traced {
                crate::log!(
                    "32-bit message {text} answered {:#x} {}",
                    result.r0,
                    f32::from_bits(result.r0)
                );
            }
            if fixed {
                game_fixes::after_message(bridge, guest, receiver, get(first + 2))?;
            }
            Ok(result)
        }
        Target::Host { class, meta, via_super } => {
            let mut state =
                match try_special_host_send(bridge, state, guest, receiver, first, &class, meta, &name, &get)? {
                    SpecialOutcome::Handled(result) => return Ok(result),
                    SpecialOutcome::Continue(guard) => guard,
                };
            // No host method: Apple's forwarding (`forward.rs`).
            let host_receiver = state.host_object_for(guest, receiver)?;
            let host_selector = state.host_sel(guest, selector);
            drop(state);
            let implementation = if via_super {
                let host_class = Bridge::host_class_named(&class, meta);
                runtime::lock().lookup(host_class, host_selector)
            } else {
                runtime::imp_for(host_receiver, host_selector)
            };
            let Some(implementation) = implementation else {
                if engine_runtime::stats_enabled() {
                    count_forwarded(&lock(bridge), u32_at(guest, receiver), &name);
                }
                let error = format!(
                    "{}{}[{class} {name}]: not implemented by the host layer",
                    super::MISSING_METHOD,
                    if meta { "+" } else { "-" }
                );
                return forward::forward_message(bridge, guest, kind, words, receiver, start, &error);
            };
            state = lock(bridge);
            // The framework's `-dealloc` of a game object: its C++ ivars go first.
            let game_dealloc = name == "dealloc"
                && state
                    .classes
                    .class(u32_at(guest, receiver))
                    .is_some_and(|record| !record.meta);
            if game_dealloc {
                drop(state);
                destruct(bridge, guest, receiver)?;
                functions::object_dying(&functions::Ctx { bridge, g: guest }, receiver)?;
                state = lock(bridge);
            }
            let mark = wrapper_mark();
            let (signature, options) = host_signature(&state, host_receiver, (&class, meta), &name)?;
            // A plain message (no block to move, no bytes to copy, not a
            // dealloc or super call): remembered for `call_remembered_host`.
            let plain = !via_super
                && !game_dealloc
                && !options.host_bytes
                && !matches!(
                    name.as_str(),
                    "bytes" | "mutableBytes" | "respondsToSelector:" | "instancesRespondToSelector:"
                )
                && !signature.args.contains(&Ty::Block);
            if plain && matches!(kind, SendKind::Normal | SendKind::Stret) {
                let isa = u32_at(guest, receiver);
                if let (None, Ok(plan)) = (class_to_initialize(&state, isa), CallPlan::new(&signature, options)) {
                    let plan = Arc::new(plan);
                    let send = HostSend {
                        sel: host_selector,
                        signature: Arc::new(signature.clone()),
                        options,
                        plan,
                    };
                    state.classes.remember_host_send(isa, selector, send);
                }
            }
            // The host may keep a block argument: stack blocks move to the heap first.
            let mut replaced: Vec<(u32, u32)> = Vec::new();
            let block_arguments: Vec<(usize, u32)> = signature
                .args
                .iter()
                .zip(signature.guest_arg_words())
                .enumerate()
                .filter(|(_, (kind, _))| **kind == Ty::Block)
                .map(|(argument_index, (_, at))| (argument_index, at))
                .collect();
            if !block_arguments.is_empty() {
                let stack_isa = state.special_isa(Special::StackBlock);
                drop(state);
                let context = functions::Ctx { bridge, g: guest };
                for &(_, at) in &block_arguments {
                    let block = get(at);
                    if block != 0 && stack_isa.is_some_and(|isa| u32_at(guest, block) == isa) {
                        replaced.push((at, functions::block_copy(&context, block)?));
                    }
                }
                state = lock(bridge);
            }
            let get = |i: u32| {
                replaced
                    .iter()
                    .find(|entry| entry.0 == i)
                    .map(|entry| entry.1)
                    .unwrap_or_else(|| get(i))
            };
            let call = convert::prepare_host_call(
                &signature,
                options,
                &get,
                &mut Session {
                    bridge: &mut state,
                    guest,
                },
            )?;
            for (argument_index, at) in block_arguments {
                let block = get(at);
                if block != 0 {
                    if let Some(fallback) = fallback_block_signature(&class, &name, argument_index) {
                        set_guest_fallback_signature(state.id, mark, block, fallback);
                    }
                }
            }
            let host_receiver = call.args.x[0] as usize;
            drop(state);
            // An exception the host method raises is thrown in the game once it returns.
            let (mut host_ret, raised) = exception::catching(|| mirror::call_host(implementation, &call.args));
            // What the call let go of for the last time deallocs before the game goes on.
            counted::dealloc_pending();
            // `-bytes` / `-mutableBytes`: data bytes live in guest memory (`apple::core_data::data`)
            // and pass as they are; bytes in host memory get a guest copy
            // (writes through a `mutableBytes` copy would not reach the host object).
            // `-length` first, unlocked: a game subclass may answer it in guest code.
            let pointer = host_ret.x[0] as usize;
            let in_host = pointer != 0 && guest.guest_address(pointer).is_none();
            let host_bytes = matches!(name.as_str(), "bytes" | "mutableBytes") && in_host;
            let length = if host_bytes {
                runtime::send(host_receiver, "length", &[])
            } else {
                0
            };
            // A `host-bytes` result (`-decodeBytesForKey:returnedLength:`): the
            // count is in the out-parameter; each call gets its own copy, kept
            // until the receiver is finished with (see `release_host_copies`).
            let counted_length = (options.host_bytes && in_host).then(|| call.first_out_value().unwrap_or(0) as usize);
            let mut state = lock(bridge);
            if host_bytes {
                let copy = state.guest_buffer(guest, host_receiver, length as u32);
                guest.write(copy, unsafe {
                    std::slice::from_raw_parts(pointer as *const u8, length)
                });
                host_ret.x[0] = guest.host_address(copy) as u64;
            }
            if let Some(length) = counted_length {
                let copy = guest.alloc(length.max(1) as u32);
                guest.write(copy, unsafe {
                    std::slice::from_raw_parts(pointer as *const u8, length)
                });
                state.kept_copies.entry(host_receiver).or_default().push(copy);
                host_ret.x[0] = guest.host_address(copy) as u64;
            }
            let result = convert::finish_host_call(
                call,
                &host_ret,
                &mut Session {
                    bridge: &mut state,
                    guest,
                },
            )?;
            if game_dealloc {
                state.forget(guest, receiver);
            }
            if let Some(exception_object) = raised {
                let guest_exception = state.guest_object(guest, exception_object)?;
                set_pending_throw(guest_exception);
            }
            drop(state);
            construct_pending(bridge, guest)?;
            // The heap copies made above: a host wrapper holds its own reference.
            let context = functions::Ctx { bridge, g: guest };
            for (_, copy) in replaced {
                functions::block_release(&context, copy)?;
            }
            end_wrapper_scope(guest, mark)?;
            Ok(result)
        }
    }
}

/// A message `remember_host_send` kept, to the host method `implementation`:
/// the plain part of the host call in `send_unobserved`.
fn call_remembered_host(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    words: &dyn Fn(u32) -> u32,
    host: &HostSend,
    implementation: usize,
) -> Result<GuestRet, String> {
    let mark = wrapper_mark();
    let mut state = lock(bridge);
    let call = convert::prepare_planned(
        &host.signature,
        &host.plan,
        host.options,
        words,
        &mut Session {
            bridge: &mut state,
            guest,
        },
    )?;
    drop(state);
    let (host_ret, raised) = exception::catching(|| mirror::call_host(implementation, &call.args));
    // What the call let go of for the last time deallocs before the game goes on.
    counted::dealloc_pending();
    let mut state = lock(bridge);
    let result = convert::finish_host_call(
        call,
        &host_ret,
        &mut Session {
            bridge: &mut state,
            guest,
        },
    )?;
    if let Some(exception_object) = raised {
        let guest_exception = state.guest_object(guest, exception_object)?;
        set_pending_throw(guest_exception);
    }
    drop(state);
    construct_pending(bridge, guest)?;
    end_wrapper_scope(guest, mark)?;
    Ok(result)
}

/// Runs a game method with the message's argument words, or leaves it to
/// the caller to jump into when it may (see `allow_jump`).
fn call_game_method(
    guest: &dyn GuestSide,
    send: CachedSend,
    words: &dyn Fn(u32) -> u32,
    may_jump: bool,
) -> Result<GuestRet, String> {
    if may_jump {
        JUMP.with(|slot| slot.set(Some((send.imp, [0, 1, 2, 3].map(words)))));
        return Ok(GuestRet { r0: 0, r1: 0 });
    }
    let call_words: Vec<u32> = (0..send.words).map(words).collect();
    let raw = guest.call(send.imp, &call_words)?;
    Ok(GuestRet {
        r0: raw as u32,
        r1: (raw >> 32) as u32,
    })
}
