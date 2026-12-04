//! Special framework message intercepts and host C function calls across the 32-bit bridge.
//!
//! Used by `bridge::guest_send` (for `methodForSelector:`, `NSException -raise`,
//! `NSMethodSignature`, `sortUsingFunction:context:`, and `getObjects:andKeys:`) and by
//! `functions` (`call_host_function`). Uses `crate::apple`, `crate::apple_objects`, and
//! sibling `bridge` and `objects` modules.
//!
//! Main parts, in order: `SpecialOutcome`, public `call_host_function`, internal
//! `try_special_host_send`, and collection helpers (`sort_with_game_function` and
//! `dictionary_objects_and_keys`).

use std::sync::{Mutex, MutexGuard};

use crate::apple::core_data::{collections, invocation};
use crate::apple::shared::object as shared_object;
use crate::apple_objects::{forward as host_forward, runtime};

use super::super::classes::Lookup;
use super::super::convert::{self, GuestRet, HostCallOptions};
use super::super::encoding::Signature;
use super::super::selectors::FrameworkSelectors;
use super::super::{forward, functions, mirror};
use super::blocks::{end_wrapper_scope, wrapper_mark};
use super::guest_send::{send_from_guest, set_pending_throw, throw_in_guest};
use super::lifecycle::construct_pending;
use super::lookup::{framework_row, is_exception_class, message_stub};
use super::proxies::Session;
use super::{guest_cstr, lock, u32_at, Bridge, GuestSide, SendKind};

/// Whether a host-targeted selector was handled directly or should proceed to normal dispatch.
pub(super) enum SpecialOutcome<'a> {
    Handled(GuestRet),
    Continue(MutexGuard<'a, Bridge>),
}

/// A guest call to a C function the host layer implements (`address`),
/// converted by `signature` (its arguments only, no `self`/`_cmd`).
pub fn call_host_function(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    address: usize,
    signature: &Signature,
    options: HostCallOptions,
    get: &dyn Fn(u32) -> u32,
) -> Result<GuestRet, String> {
    let mark = wrapper_mark();
    let call = convert::prepare_host_call(
        signature,
        options,
        get,
        &mut Session {
            bridge: &mut lock(bridge),
            guest,
        },
    )?;
    // Unlocked: the host may message game objects (`NSLog`'s `%@` asks for `-description`).
    let host_ret = mirror::call_host(address, &call.args);
    let result = convert::finish_host_call(
        call,
        &host_ret,
        &mut Session {
            bridge: &mut lock(bridge),
            guest,
        },
    );
    end_wrapper_scope(guest, mark)?;
    construct_pending(bridge, guest)?;
    result
}

/// Handles framework selectors that need guest-side semantics before calling the host runtime.
#[allow(clippy::too_many_arguments)]
pub(super) fn try_special_host_send<'a>(
    bridge: &'a Mutex<Bridge>,
    mut state: MutexGuard<'a, Bridge>,
    guest: &dyn GuestSide,
    receiver: u32,
    first: u32,
    class: &str,
    meta: bool,
    name: &str,
    get: &dyn Fn(u32) -> u32,
) -> Result<SpecialOutcome<'a>, String> {
    // `+instanceMethodForSelector:` / `-methodForSelector:`: the game calls
    // the answer itself, so it is guest code: a game method's own
    // function, else `objc_msgSend`'s stub (`stret`'s for struct results),
    // which reaches the method alike. (The host's answer is host code.)
    if matches!(name, "instanceMethodForSelector:" | "methodForSelector:") {
        let owner = if name == "instanceMethodForSelector:" {
            receiver
        } else {
            u32_at(guest, receiver)
        };
        let asked = state.selector_name(guest, get(first + 2));
        let implementation = match state.classes.lookup(owner, &asked) {
            Lookup::Guest(method) => method.imp,
            Lookup::Framework { class, .. } => {
                message_stub(guest, framework_row(&class, &asked).map(|entry| entry.encoding))
            }
            Lookup::Missing => message_stub(
                guest,
                FrameworkSelectors::builtin().get(&asked).map(|entry| entry.encoding),
            ),
        };
        return Ok(SpecialOutcome::Handled(GuestRet {
            r0: implementation,
            r1: 0,
        }));
    }
    // `NSException`'s `-raise` and `+raise:format:` from game code: thrown in
    // the guest, as `objc_exception_throw` throws (the host's own raise
    // would unwind host code).
    let raises = (name == "raise" && !meta) || (name == "raise:format:" && meta);
    if raises && is_exception_class(class) {
        drop(state);
        let exception_object = if meta {
            let (string_class, with_format) = {
                let mut guard = lock(bridge);
                (
                    guard.framework_class(guest, "NSString").0,
                    guard.guest_selector(guest, "stringWithFormat:"),
                )
            };
            // `[NSString stringWithFormat:format, ...]` with the same arguments.
            let format_args = |i: u32| match i {
                0 => string_class,
                1 => with_format,
                index => get(index + 1),
            };
            let reason = send_from_guest(bridge, guest, SendKind::Normal, &format_args)?.r0;
            let context = functions::Ctx { bridge, g: guest };
            context.send(
                receiver,
                "exceptionWithName:reason:userInfo:",
                &[get(first + 2), reason, 0],
            )?
        } else {
            receiver
        };
        set_pending_throw(exception_object);
        return Ok(SpecialOutcome::Handled(GuestRet { r0: 0, r1: 0 }));
    }
    // `-doesNotRecognizeSelector:` from game code: Apple's exception,
    // thrown in the guest like `-raise`.
    if name == "doesNotRecognizeSelector:" && !meta {
        let asked = state.selector_name(guest, get(first + 2));
        let host = state.host_object_for(guest, receiver)?;
        drop(state);
        let exception_object = shared_object::unrecognized_selector_exception(host, &asked);
        let guest_exception = lock(bridge).guest_object(guest, exception_object)?;
        set_pending_throw(guest_exception);
        return Ok(SpecialOutcome::Handled(GuestRet { r0: 0, r1: 0 }));
    }
    // Method signatures for game code have the armv7 layout, and the
    // root classes' `-forwardInvocation:` (see `forward.rs`).
    match name {
        "signatureWithObjCTypes:" if meta => {
            let types = guest_cstr(guest, get(first + 2));
            let signature = invocation::make_signature_in(&types, invocation::Layout::Armv7);
            return Ok(SpecialOutcome::Handled(GuestRet {
                r0: state.guest_object(guest, signature)?,
                r1: 0,
            }));
        }
        "methodSignatureForSelector:" | "instanceMethodSignatureForSelector:" => {
            let asked = state.selector_name(guest, get(first + 2));
            let host_receiver = state.host_object_for(guest, receiver)?;
            if name == "methodSignatureForSelector:" && !meta && host_forward::is_proxy_object(host_receiver) {
                drop(state);
                let exception_object = shared_object::proxy_abstract_exception("methodSignatureForSelector:");
                return Ok(SpecialOutcome::Handled(throw_in_guest(
                    &mut lock(bridge),
                    guest,
                    exception_object,
                )?));
            }
            // Of the receiver's own class, also from a super call (as Apple's).
            let owner = if name == "instanceMethodSignatureForSelector:" {
                receiver
            } else {
                u32_at(guest, receiver)
            };
            let signature = match state.armv7_method_types(owner, &asked) {
                Some(types) => invocation::make_signature_in(&types, invocation::Layout::Armv7),
                None => 0,
            };
            return Ok(SpecialOutcome::Handled(GuestRet {
                r0: state.guest_object(guest, signature)?,
                r1: 0,
            }));
        }
        "forwardInvocation:" if !meta => {
            drop(state);
            return Ok(SpecialOutcome::Handled(forward::root_forward_invocation(
                bridge,
                guest,
                receiver,
                get(first + 2),
            )?));
        }
        "sortUsingFunction:context:" | "sortedArrayUsingFunction:context:" if !meta => {
            drop(state);
            let in_place = name == "sortUsingFunction:context:";
            return Ok(SpecialOutcome::Handled(sort_with_game_function(
                bridge,
                guest,
                receiver,
                get(first + 2),
                get(first + 3),
                in_place,
            )?));
        }
        "getObjects:andKeys:" if !meta => {
            drop(state);
            return Ok(SpecialOutcome::Handled(dictionary_objects_and_keys(
                bridge,
                guest,
                receiver,
                get(first + 2),
                get(first + 3),
            )?));
        }
        _ => Ok(SpecialOutcome::Continue(state)),
    }
}

/// `-sortUsingFunction:context:` and `-sortedArrayUsingFunction:context:` on a
/// framework array: the comparator is game code, so the sort runs here and
/// calls it with the elements' guest ids (a stable merge sort, which any
/// comparator answer leaves whole).
fn sort_with_game_function(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    receiver: u32,
    function: u32,
    context: u32,
    in_place: bool,
) -> Result<GuestRet, String> {
    let array = lock(bridge).host_object_for(guest, receiver)?;
    let count = runtime::send(array, "count", &[]);
    let hosts: Vec<usize> = (0..count)
        .map(|i| runtime::send(array, "objectAtIndex:", &[i]))
        .collect();
    let guests = {
        let mut state = lock(bridge);
        hosts
            .iter()
            .map(|&host| state.guest_object(guest, host))
            .collect::<Result<Vec<u32>, String>>()?
    };
    // `NSComparisonResult`: `NSOrderedDescending` (1) puts the first after the second.
    let after = |x: usize, y: usize| -> Result<bool, String> {
        Ok(guest.call(function, &[guests[x], guests[y], context])? as u32 as i32 > 0)
    };
    let mut order: Vec<usize> = (0..hosts.len()).collect();
    let mut width = 1;
    while width < order.len() {
        let mut merged = Vec::with_capacity(order.len());
        for run in order.chunks(width * 2) {
            let (left, right) = run.split_at(width.min(run.len()));
            let (mut i, mut j) = (0, 0);
            while i < left.len() && j < right.len() {
                if after(left[i], right[j])? {
                    merged.push(right[j]);
                    j += 1;
                } else {
                    merged.push(left[i]);
                    i += 1;
                }
            }
            merged.extend_from_slice(&left[i..]);
            merged.extend_from_slice(&right[j..]);
        }
        order = merged;
        width *= 2;
    }
    let sorted = collections::array_from(&order.iter().map(|&i| hosts[i]).collect::<Vec<_>>());
    if in_place {
        runtime::send(array, "setArray:", &[sorted]);
        runtime::send(sorted, "release", &[]);
        return Ok(GuestRet { r0: 0, r1: 0 });
    }
    Ok(GuestRet {
        r0: lock(bridge).guest_object(guest, sorted)?,
        r1: 0,
    })
}

/// `-getObjects:andKeys:` on a framework dictionary: the game's two arrays get
/// as many guest ids as the dictionary holds (a row could only size them by
/// an integer argument, which this selector has none of). Either may be NULL.
fn dictionary_objects_and_keys(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    receiver: u32,
    objects: u32,
    keys: u32,
) -> Result<GuestRet, String> {
    let dictionary = lock(bridge).host_object_for(guest, receiver)?;
    let count = runtime::send(dictionary, "count", &[]);
    let (mut values, mut names) = (vec![0usize; count], vec![0usize; count]);
    runtime::send(
        dictionary,
        "getObjects:andKeys:",
        &[values.as_mut_ptr() as usize, names.as_mut_ptr() as usize],
    );
    let mut state = lock(bridge);
    for (output, hosts) in [(objects, &values), (keys, &names)] {
        if output == 0 {
            continue;
        }
        let guests = hosts
            .iter()
            .map(|&host| state.guest_object(guest, host))
            .collect::<Result<Vec<u32>, String>>()?;
        guest.write(
            output,
            &guests.iter().flat_map(|word| word.to_le_bytes()).collect::<Vec<_>>(),
        );
    }
    Ok(GuestRet { r0: 0, r1: 0 })
}
