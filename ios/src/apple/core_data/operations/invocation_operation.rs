//! Foundation `NSInvocationOperation` stand-in executing target/selector or `NSInvocation` work.
//!
//! Registered by `super::register` as a counted subclass of `NSOperation`. Stores its invocation
//! or target payload in a side table so `NSOperation`'s boxed `Operation` slot at offset 8 stays
//! intact and releases retained references on teardown outside the table mutex.
//!
//! Uses `super::INSTANCE_SIZE`, `crate::apple::core_data::{collections, invocation, string}`,
//! `crate::apple::shared::{counted, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `InvocationPayload` state table, `register`, payload/boxing helpers,
//! and `NSInvocationOperation` Objective-C methods (`init*`, `dealloc`, `invocation`, `main`,
//! `result`).

use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::sync::Mutex;

use super::INSTANCE_SIZE;
use crate::apple::core_data::{collections, invocation, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

struct InvocationPayload {
    invocation: Id,
    target: Id,
    selector: Sel,
    argument: Id,
    has_argument: bool,
    ran: bool,
    is_void: bool,
    result: Id,
    result_owned: bool,
}

impl Drop for InvocationPayload {
    fn drop(&mut self) {
        for object in [self.invocation, self.target, self.argument] {
            if object != 0 {
                counted::release(object);
            }
        }
        if self.result_owned && self.result != 0 {
            counted::release(self.result);
        }
    }
}

static PAYLOADS: Mutex<Option<HashMap<Id, InvocationPayload>>> = Mutex::new(None);

/// Registers the counted `NSInvocationOperation` subclass of `NSOperation`.
pub(super) fn register() {
    let class = define_class("NSInvocationOperation", "NSOperation", INSTANCE_SIZE);
    counted::count_class(class);
    methods(
        class,
        &[
            ("initWithTarget:selector:object:", init_with_target as usize),
            ("initWithInvocation:", init_with_invocation as usize),
            ("dealloc", dealloc as usize),
            ("invocation", get_invocation as usize),
            ("main", main as usize),
            ("result", result as usize),
        ],
    );
}

fn keep_if_nonzero(object: Id) -> Id {
    if object != 0 {
        counted::keep(object);
    }
    object
}

fn cleanup_payload(this: Id) {
    let removed = PAYLOADS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&this));
    // Drop outside `PAYLOADS` lock so nested releases cannot deadlock.
    drop(removed);
}

fn store_payload(this: Id, payload: InvocationPayload) {
    counted::track(this, cleanup_payload);
    let previous = PAYLOADS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(this, payload);
    drop(previous);
}

fn build_invocation(target: Id, selector: Sel, argument: Id, has_argument: bool) -> Id {
    if target == 0 || selector == 0 {
        return 0;
    }
    let signature = runtime::send(target, "methodSignatureForSelector:", &[selector]);
    if signature == 0 {
        return 0;
    }
    let invocation_class = runtime::class_named("NSInvocation");
    let created = runtime::send(invocation_class, "invocationWithMethodSignature:", &[signature]);
    if created == 0 {
        return 0;
    }
    runtime::send(created, "setTarget:", &[target]);
    runtime::send(created, "setSelector:", &[selector]);
    if has_argument {
        invocation::invocation_set_object_argument(created, 2, argument);
    }
    runtime::send(created, "retainArguments", &[]);
    created
}

fn bare_encoding(raw: &str) -> &str {
    raw.trim_start_matches(['r', 'n', 'N', 'o', 'O', 'R', 'V'])
}

fn signature_return_type(signature: Id) -> Option<String> {
    if signature == 0 {
        return None;
    }
    let raw = runtime::send(signature, "methodReturnType", &[]) as *const libc::c_char;
    if raw.is_null() {
        return None;
    }
    let text = unsafe { CStr::from_ptr(raw) }.to_str().ok()?;
    Some(bare_encoding(text).to_string())
}

fn box_value_bytes(bytes: &[u8], encoding: &str) -> Id {
    let Ok(encoding_text) = CString::new(encoding) else {
        return 0;
    };
    let value_class = runtime::class_named("NSValue");
    if value_class == 0 || bytes.is_empty() {
        return 0;
    }
    runtime::send(
        value_class,
        "valueWithBytes:objCType:",
        &[bytes.as_ptr() as usize, encoding_text.as_ptr() as usize],
    )
}

fn run_invocation_result(target_invocation: Id) -> (bool, Id, bool) {
    runtime::send(target_invocation, "invoke", &[]);
    let Some((bytes, encoding)) = invocation::invocation_return_bytes(target_invocation) else {
        let signature = runtime::send(target_invocation, "methodSignature", &[]);
        let encoding = signature_return_type(signature).unwrap_or_default();
        if encoding.starts_with('v') {
            return (true, 0, false);
        }
        return (false, 0, false);
    };
    match encoding.as_bytes().first().copied().unwrap_or(b'v') {
        b'v' => (true, 0, false),
        b'@' | b'#' => {
            let object = invocation::invocation_return_object(target_invocation);
            (false, keep_if_nonzero(object), object != 0)
        }
        _ => {
            let boxed = box_value_bytes(&bytes, &encoding);
            (false, keep_if_nonzero(boxed), boxed != 0)
        }
    }
}

fn run_direct_result(target: Id, selector: Sel, argument: Id, has_argument: bool) -> (bool, Id, bool) {
    let selector_name = runtime::lock().sel_name(selector);
    let signature = runtime::send(target, "methodSignatureForSelector:", &[selector]);
    let encoding = signature_return_type(signature);
    let returned = if has_argument {
        runtime::send(target, &selector_name, &[argument])
    } else {
        runtime::send(target, &selector_name, &[])
    };
    match encoding {
        Some(text) => match text.as_bytes().first().copied().unwrap_or(b'v') {
            b'v' => (true, 0, false),
            b'@' | b'#' => (false, keep_if_nonzero(returned), returned != 0),
            _ => {
                let bytes = returned.to_le_bytes();
                let boxed = box_value_bytes(&bytes, &text);
                (false, keep_if_nonzero(boxed), boxed != 0)
            }
        },
        None => {
            // Host selector registered without a type signature: only retain known live objects
            // so returning an aligned scalar integer can never be dereferenced as a pointer.
            let owned = counted::is_known_live(returned);
            if owned {
                counted::keep(returned);
            }
            (false, returned, owned)
        }
    }
}

extern "C" fn init_with_target(this: Id, _: Sel, target: Id, selector: Sel, argument: Id) -> Id {
    if target == 0 || selector == 0 {
        counted::release(this);
        return 0;
    }
    let selector_name = runtime::lock().sel_name(selector);
    let colons = selector_name.bytes().filter(|&byte| byte == b':').count();
    if colons > 1 {
        counted::release(this);
        return 0;
    }
    let has_argument = colons == 1;
    let stored_argument = if has_argument { keep_if_nonzero(argument) } else { 0 };
    store_payload(
        this,
        InvocationPayload {
            invocation: 0,
            target: keep_if_nonzero(target),
            selector,
            argument: stored_argument,
            has_argument,
            ran: false,
            is_void: false,
            result: 0,
            result_owned: false,
        },
    );
    this
}

extern "C" fn init_with_invocation(this: Id, _: Sel, source: Id) -> Id {
    if source == 0 {
        counted::release(this);
        return 0;
    }
    runtime::send(source, "retainArguments", &[]);
    store_payload(
        this,
        InvocationPayload {
            invocation: keep_if_nonzero(source),
            target: 0,
            selector: 0,
            argument: 0,
            has_argument: false,
            ran: false,
            is_void: false,
            result: 0,
            result_owned: false,
        },
    );
    this
}

extern "C" fn dealloc(this: Id, _: Sel) {
    cleanup_payload(this);
}

extern "C" fn get_invocation(this: Id, _: Sel) -> Id {
    let snapshot = {
        let guard = PAYLOADS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(payload) = guard.as_ref().and_then(|table| table.get(&this)) else {
            return 0;
        };
        if payload.invocation != 0 {
            return payload.invocation;
        }
        (
            keep_if_nonzero(payload.target),
            payload.selector,
            keep_if_nonzero(payload.argument),
            payload.has_argument,
        )
    };
    let created = build_invocation(snapshot.0, snapshot.1, snapshot.2, snapshot.3);
    if snapshot.0 != 0 {
        counted::release(snapshot.0);
    }
    if snapshot.2 != 0 {
        counted::release(snapshot.2);
    }
    if created == 0 {
        return 0;
    }
    let mut guard = PAYLOADS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(payload) = guard.as_mut().and_then(|table| table.get_mut(&this)) {
        if payload.invocation == 0 {
            payload.invocation = keep_if_nonzero(created);
        }
        return payload.invocation;
    }
    created
}

extern "C" fn main(this: Id, _: Sel) {
    let snapshot = {
        let guard = PAYLOADS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(payload) = guard.as_ref().and_then(|table| table.get(&this)) else {
            return;
        };
        (
            keep_if_nonzero(payload.invocation),
            keep_if_nonzero(payload.target),
            payload.selector,
            keep_if_nonzero(payload.argument),
            payload.has_argument,
        )
    };
    let (target_invocation, target, selector, argument, has_argument) = snapshot;
    let (is_void, output, output_owned) = if target_invocation != 0 {
        run_invocation_result(target_invocation)
    } else if target != 0 && selector != 0 {
        run_direct_result(target, selector, argument, has_argument)
    } else {
        (true, 0, false)
    };
    for held in [target_invocation, target, argument] {
        if held != 0 {
            counted::release(held);
        }
    }
    let previous = {
        let mut guard = PAYLOADS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(payload) = guard.as_mut().and_then(|table| table.get_mut(&this)) {
            payload.ran = true;
            payload.is_void = is_void;
            let old = payload.result_owned.then_some(payload.result).filter(|&id| id != 0);
            payload.result = if is_void { 0 } else { output };
            payload.result_owned = !is_void && output_owned;
            old
        } else {
            output_owned.then_some(output).filter(|&id| id != 0)
        }
    };
    if let Some(old) = previous {
        counted::release(old);
    }
}

extern "C" fn result(this: Id, _: Sel) -> Id {
    if runtime::send(this, "isCancelled", &[]) & 0xFF != 0 {
        collections::raise_named(
            "NSInvocationOperationCancelledException",
            "*** -[NSInvocationOperation result]: operation was cancelled".into(),
        );
        return 0;
    }
    if runtime::send(this, "isFinished", &[]) & 0xFF == 0 {
        return 0;
    }
    let (ran, is_void, value, owned) = {
        let guard = PAYLOADS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(payload) = guard.as_ref().and_then(|table| table.get(&this)) else {
            return 0;
        };
        let value = payload.result;
        if payload.result_owned && value != 0 {
            counted::keep(value);
        }
        (payload.ran, payload.is_void, value, payload.result_owned)
    };
    if !ran {
        return 0;
    }
    if is_void {
        collections::raise_named(
            "NSInvocationOperationVoidResultException",
            format!(
                "*** -[{} result]: method has void return type",
                string::describe_class_of(this)
            ),
        );
        return 0;
    }
    if owned && value != 0 {
        counted::autorelease(value)
    } else {
        value
    }
}
