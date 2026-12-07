//! Foundation `NSInvocationOperation` stand-in executing target/selector or `NSInvocation` work.
//!
//! Registered by `super::register` as a subclass of `NSOperation`. Stores its invocation/target
//! payload in a side table so `NSOperation`'s boxed `Operation` slot at offset 8 stays intact.
//!
//! Uses `super::INSTANCE_SIZE`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `InvocationPayload` state table, `register`, payload/invocation helpers,
//! and `NSInvocationOperation` Objective-C methods (`init*`, `invocation`, `main`, `result`).

use std::collections::HashMap;
use std::sync::Mutex;

use super::INSTANCE_SIZE;
use crate::apple::core_data::{collections, string};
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
}

impl Drop for InvocationPayload {
    fn drop(&mut self) {
        for object in [self.invocation, self.target, self.argument, self.result] {
            if object != 0 {
                counted::release(object);
            }
        }
    }
}

static PAYLOADS: Mutex<Option<HashMap<Id, InvocationPayload>>> = Mutex::new(None);

/// Registers the `NSInvocationOperation` subclass of `NSOperation`.
pub(super) fn register() {
    let class = define_class("NSInvocationOperation", "NSOperation", INSTANCE_SIZE);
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

fn store_payload(this: Id, payload: InvocationPayload) {
    PAYLOADS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(this, payload);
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
    let invocation = runtime::send(invocation_class, "invocationWithMethodSignature:", &[signature]);
    if invocation == 0 {
        return 0;
    }
    runtime::send(invocation, "setTarget:", &[target]);
    runtime::send(invocation, "setSelector:", &[selector]);
    if has_argument {
        let mut word = argument;
        runtime::send(
            invocation,
            "setArgument:atIndex:",
            &[(&mut word as *mut Id) as usize, 2],
        );
    }
    runtime::send(invocation, "retainArguments", &[]);
    invocation
}

fn return_type_byte(signature: Id) -> u8 {
    if signature == 0 {
        return b'@';
    }
    let raw = runtime::send(signature, "methodReturnType", &[]) as *const u8;
    if raw.is_null() {
        b'@'
    } else {
        unsafe { *raw }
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
        },
    );
    this
}

extern "C" fn init_with_invocation(this: Id, _: Sel, invocation: Id) -> Id {
    if invocation == 0 {
        counted::release(this);
        return 0;
    }
    runtime::send(invocation, "retainArguments", &[]);
    store_payload(
        this,
        InvocationPayload {
            invocation: keep_if_nonzero(invocation),
            target: 0,
            selector: 0,
            argument: 0,
            has_argument: false,
            ran: false,
            is_void: false,
            result: 0,
        },
    );
    this
}

extern "C" fn dealloc(this: Id, _: Sel) {
    if let Some(table) = PAYLOADS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&this);
    }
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
        (payload.target, payload.selector, payload.argument, payload.has_argument)
    };
    let created = build_invocation(snapshot.0, snapshot.1, snapshot.2, snapshot.3);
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
            payload.invocation,
            payload.target,
            payload.selector,
            payload.argument,
            payload.has_argument,
        )
    };
    let (invocation, target, selector, argument, has_argument) = snapshot;
    let (is_void, output) = if invocation != 0 {
        runtime::send(invocation, "invoke", &[]);
        let signature = runtime::send(invocation, "methodSignature", &[]);
        let code = return_type_byte(signature);
        if code == b'v' {
            (true, 0)
        } else {
            let mut value: Id = 0;
            if matches!(code, b'@' | b'#' | b'^' | b'*') {
                runtime::send(invocation, "getReturnValue:", &[(&mut value as *mut Id) as usize]);
            }
            (false, value)
        }
    } else if target != 0 && selector != 0 {
        let selector_name = runtime::lock().sel_name(selector);
        let signature = runtime::send(target, "methodSignatureForSelector:", &[selector]);
        let code = if signature != 0 {
            return_type_byte(signature)
        } else {
            b'@'
        };
        let returned = if has_argument {
            runtime::send(target, &selector_name, &[argument])
        } else {
            runtime::send(target, &selector_name, &[])
        };
        if code == b'v' {
            (true, 0)
        } else {
            (false, returned)
        }
    } else {
        (true, 0)
    };
    let mut guard = PAYLOADS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(payload) = guard.as_mut().and_then(|table| table.get_mut(&this)) {
        payload.ran = true;
        payload.is_void = is_void;
        if payload.result != 0 {
            counted::release(payload.result);
        }
        payload.result = if is_void { 0 } else { keep_if_nonzero(output) };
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
    let guard = PAYLOADS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(payload) = guard.as_ref().and_then(|table| table.get(&this)) else {
        return 0;
    };
    if !payload.ran {
        return 0;
    }
    if payload.is_void {
        drop(guard);
        collections::raise_named(
            "NSInvocationOperationVoidResultException",
            format!(
                "*** -[{} result]: method has void return type",
                string::describe_class_of(this)
            ),
        );
        return 0;
    }
    payload.result
}
