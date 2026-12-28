//! LocalAuthentication's `LAContext`: checking the owner by finger, face or the phone's lock.
//!
//! Used by `apple::register` and by `unavailable::local_auth_modern` (`LARight`). Uses `shared::user_check`,
//! which puts up the phone's prompt. Without a phone nobody can be checked, so every policy fails as on an
//! iPhone with neither a passcode nor Face ID.
//!
//! Main parts, in order: errors, `register`, what may be checked, checking, ending a context, and `check`, for
//! other kinds of authorization.

use std::sync::{Arc, Mutex};

use crate::apple::core_data::{collections, data, string};
use crate::apple::services::core_location::info_text;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_new};
use crate::apple::shared::user_check::{self, Demand, Method, Prompt};
use crate::apple::shared::{counted, stubs};
use crate::apple_objects::runtime::{self, Id, Sel};

const ERROR_DOMAIN: &str = "com.apple.LocalAuthentication";
// `LAPolicy`: finger or face; also the phone's lock; and two that need a watch or another companion.
const BIOMETRICS: isize = 1;
const DEVICE_OWNER: isize = 2;
const WITH_WATCH: isize = 3;
const WITH_BIOMETRICS_OR_WATCH: isize = 4;
// `LAError` codes.
const SYSTEM_CANCEL: isize = -4;
const PASSCODE_NOT_SET: isize = -5;
const BIOMETRY_NOT_AVAILABLE: isize = -6;
const APP_CANCEL: isize = -9;
const INVALID_CONTEXT: isize = -10;
const NO_COMPANION: isize = -11;
const NOT_INTERACTIVE: isize = -1004;
/// `LABiometryTypeFaceID`.
const FACE: isize = 2;
const DOMAIN_STATE_BYTES: usize = 32;

/// What each code says: for the programmer (`NSDebugDescription`), and for the player.
fn words(code: isize) -> (&'static str, &'static str) {
    match code {
        -2 => ("Canceled by user.", "Authentication canceled."),
        -3 => (
            "Fallback authentication mechanism selected.",
            "Fallback authentication mechanism selected.",
        ),
        -4 => ("Canceled by system.", "Authentication canceled."),
        -5 => ("Passcode is not set.", "Passcode is not set on this device."),
        -6 => (
            "Biometry is not available.",
            "Biometry is not available on this device.",
        ),
        -7 => ("No identities are enrolled.", "Biometry is not enrolled."),
        -8 => ("Biometry is locked out.", "Biometry is locked out."),
        -9 => ("Canceled by app.", "Authentication canceled."),
        INVALID_CONTEXT => ("Invalid context.", "Authentication failure."),
        NO_COMPANION => ("No paired companion.", "Companion is not available."),
        NOT_INTERACTIVE => ("User interaction required.", "Authentication failure."),
        _ => ("Application retry limit exceeded.", "Authentication failure."),
    }
}

/// A new `NSError` of LocalAuthentication's, to go with the pool.
pub(super) fn error(code: isize) -> Id {
    let (for_programmer, for_player) = words(code);
    let pairs = [
        ("NSDebugDescription", for_programmer),
        ("NSLocalizedDescription", for_player),
    ]
    .map(|(key, value)| (string::hand_out(key), string::hand_out(value)));
    let information = collections::dictionary_from(&pairs);
    let made = runtime::send(
        runtime::class_named("NSError"),
        "errorWithDomain:code:userInfo:",
        &[string::hand_out(ERROR_DOMAIN), code as usize, information],
    );
    counted::release(information);
    made
}

/// Makes `LAContext`; AuthenticationServices is in `services::authentication_services`.
pub fn register() {
    let context = define_class("LAContext", "NSObject", 8);
    methods(
        context,
        &[
            ("canEvaluatePolicy:error:", can_evaluate as usize),
            ("evaluatePolicy:localizedReason:reply:", evaluate as usize),
            (
                "evaluateAccessControl:operation:localizedReason:reply:",
                evaluate_access_control as usize,
            ),
            ("invalidate", invalidate as usize),
            ("biometryType", biometry_type as usize),
            ("localizedFallbackTitle", fallback_title as usize),
            ("setLocalizedFallbackTitle:", set_fallback_title as usize),
            ("localizedCancelTitle", cancel_title as usize),
            ("setLocalizedCancelTitle:", set_cancel_title as usize),
            ("localizedReason", reason as usize),
            ("setLocalizedReason:", set_reason as usize),
            ("touchIDAuthenticationAllowableReuseDuration", reuse_duration as usize),
            (
                "setTouchIDAuthenticationAllowableReuseDuration:",
                set_reuse_duration as usize,
            ),
            ("maxBiometryLockoutAttempts", max_lockout as usize),
            ("setMaxBiometryLockoutAttempts:", set_max_lockout as usize),
            ("evaluatedPolicyDomainState", domain_state as usize),
            ("interactionNotAllowed", interaction_not_allowed as usize),
            ("setInteractionNotAllowed:", set_interaction_not_allowed as usize),
            ("isCredentialSet:", stubs::return_false as usize),
            ("setCredential:type:", stubs::return_false as usize),
        ],
    );
}

define_property!(fallback_title, set_fallback_title, "localizedFallbackTitle", copy, 0);
define_property!(cancel_title, set_cancel_title, "localizedCancelTitle", copy, 0);
define_property!(reason, set_reason, "localizedReason", copy, 0);
define_property!(reuse_duration, set_reuse_duration, "reuseDuration", f64, 0.0);
define_property!(max_lockout, set_max_lockout, "maxBiometryLockoutAttempts", id, 0);
define_property!(
    interaction_not_allowed,
    set_interaction_not_allowed,
    "interactionNotAllowed",
    bool,
    false
);

// ----- What may be checked -----

fn is_set(context: Id, key: &'static str) -> bool {
    property_get(context, key).is_some_and(|value| value != 0)
}

/// Raises as Apple does for a policy it does not know, and says whether it did.
fn unknown_policy(policy: isize) -> bool {
    if (BIOMETRICS..=WITH_BIOMETRICS_OR_WATCH).contains(&policy) {
        return false;
    }
    collections::raise_named(
        "NSInvalidArgumentException",
        format!(
            "Error Domain={ERROR_DOMAIN} Code=-1001 \"Unknown policy: '{policy}'\" \
             UserInfo={{NSDebugDescription=Unknown policy: '{policy}', NSLocalizedDescription=Authentication failure.}}"
        ),
    );
    true
}

/// 0 when the policy can be checked now, else why not.
fn standing(policy: isize) -> isize {
    let without_phone = if policy == DEVICE_OWNER {
        PASSCODE_NOT_SET
    } else {
        BIOMETRY_NOT_AVAILABLE
    };
    match user_check::could_check(policy) {
        None => without_phone,
        Some(_) if policy == WITH_WATCH || policy == WITH_BIOMETRICS_OR_WATCH => NO_COMPANION,
        // Face ID needs the game's reason for it, as on an iPhone.
        Some(0) if policy == BIOMETRICS && !face_explained() => BIOMETRY_NOT_AVAILABLE,
        Some(code) => code,
    }
}

fn face_explained() -> bool {
    if user_check::biometry_type() != FACE || !info_text("NSFaceIDUsageDescription").is_empty() {
        return true;
    }
    crate::log!("Face ID: the game gives no purpose text in its Info.plist, so it is refused");
    false
}

extern "C" fn can_evaluate(this: Id, _: Sel, policy: isize, error_out: *mut Id) -> bool {
    let set = |code: isize| {
        if !error_out.is_null() {
            // SAFETY: the game gave a place for the error.
            unsafe { *error_out = if code == 0 { 0 } else { error(code) } };
        }
    };
    if is_set(this, "invalidated") {
        set(INVALID_CONTEXT);
        return false;
    }
    if unknown_policy(policy) {
        return false;
    }
    property_set(this, "biometryType", user_check::biometry_type() as u64);
    let code = standing(policy);
    set(code);
    if code == 0 {
        // Android does not say when fingers or faces change: the state stays the same.
        let state = data::make(&[user_check::biometry_type() as u8; DOMAIN_STATE_BYTES]);
        property_set_new(this, "domainState", state);
    }
    code == 0
}

extern "C" fn biometry_type(this: Id, _: Sel) -> isize {
    property_get(this, "biometryType").unwrap_or(0) as isize
}

extern "C" fn domain_state(this: Id, _: Sel) -> Id {
    property_get(this, "domainState").unwrap_or(0) as Id
}

// ----- Checking -----

/// Tells the game's reply, on a queue of its own as Apple does.
///
/// A success is looked at again right before it is given: `invalidate` may have come in between.
fn reply(context: Id, done: DoneBlock, code: isize) {
    counted::keep(context);
    done_blocks::run(0, move || {
        let code = if code == 0 && is_set(context, "invalidated") {
            user_check::forget(context);
            APP_CANCEL
        } else {
            code
        };
        counted::release(context);
        let error = if code == 0 { 0 } else { error(code) };
        done.give(&[usize::from(code == 0), error]);
    });
}

fn text(object: Id) -> String {
    if object == 0 {
        String::new()
    } else {
        string::get(object)
    }
}

/// Puts up the prompts for what is demanded, one after the other, and answers `done` once.
fn check_context(context: Id, demand: Demand, why: String, block: usize) {
    let Some(done) = DoneBlock::new(block, &[]) else {
        return;
    };
    if is_set(context, "invalidated") {
        return reply(context, done, INVALID_CONTEXT);
    }
    property_set(context, "biometryType", user_check::biometry_type() as u64);
    let code = standing(demand.method.policy());
    if code != 0 {
        return reply(context, done, code);
    }
    if is_set(context, "interactionNotAllowed") {
        return reply(context, done, NOT_INTERACTIVE);
    }
    let first = demand.passcode_too.then_some(Method::Passcode);
    let methods: Vec<Method> = first.into_iter().chain([demand.method]).collect();
    counted::keep(context);
    ask_next(context, methods, why, done);
}

/// Asks for the first of `methods`; the context is held until `done` is answered.
fn ask_next(context: Id, mut methods: Vec<Method>, why: String, done: DoneBlock) {
    let method = methods.remove(0);
    let number = user_check::next_prompt();
    property_set(context, "prompt", number);
    let prompt = Prompt {
        method,
        reason: why.clone(),
        fallback: text(property_get(context, "localizedFallbackTitle").unwrap_or(0) as Id),
        cancel: text(property_get(context, "localizedCancelTitle").unwrap_or(0) as Id),
        number,
    };
    // The answer comes once, or not at all when the prompt could not be sent.
    let waiting = Arc::new(Mutex::new(Some(done)));
    let answering = waiting.clone();
    let sent = user_check::authenticate(&prompt, None, move |code, _| {
        let Some(done) = take(&answering) else {
            return;
        };
        let ended = is_set(context, "invalidated");
        if ended {
            finish(context, done, APP_CANCEL);
        } else if code == 0 && !methods.is_empty() {
            ask_next(context, methods, why, done);
        } else {
            if code == 0 {
                user_check::remember(context, method);
            }
            finish(context, done, code);
        }
    });
    if !sent {
        if let Some(done) = take(&waiting) {
            finish(context, done, SYSTEM_CANCEL);
        }
    }
}

fn take(waiting: &Mutex<Option<DoneBlock>>) -> Option<DoneBlock> {
    waiting.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take()
}

fn finish(context: Id, done: DoneBlock, code: isize) {
    reply(context, done, code);
    counted::release(context);
}

fn reason_given(why: Id) -> Option<String> {
    let why = text(why);
    if why.is_empty() {
        collections::raise_named(
            "NSInvalidArgumentException",
            "Non-empty localizedReason must be provided.".to_string(),
        );
        return None;
    }
    Some(why)
}

extern "C" fn evaluate(this: Id, _: Sel, policy: isize, why: Id, block: usize) {
    let Some(why) = reason_given(why) else {
        return;
    };
    if !unknown_policy(policy) {
        let method = if policy == DEVICE_OWNER {
            Method::Any
        } else {
            Method::Biometry
        };
        let demand = Demand {
            method,
            passcode_too: false,
        };
        // The watch and companion policies end in `standing`, which answers for them.
        if policy == WITH_WATCH || policy == WITH_BIOMETRICS_OR_WATCH {
            if let Some(done) = DoneBlock::new(block, &[]) {
                return reply(this, done, standing(policy));
            }
            return;
        }
        check_context(this, demand, why, block);
    }
}

extern "C" fn evaluate_access_control(this: Id, _: Sel, control: Id, _operation: isize, why: Id, block: usize) {
    let Some(why) = reason_given(why) else {
        return;
    };
    let flags =
        crate::apple::core_data::security::access_control::access_control_parts(control).map_or(0, |(_, flags)| flags);
    // A control that asks nothing still has the owner say yes, as `evaluateAccessControl` does.
    let demand = user_check::demand(flags).unwrap_or(Demand {
        method: Method::Any,
        passcode_too: false,
    });
    check_context(this, demand, why, block);
}

// ----- Ending a context -----

extern "C" fn invalidate(this: Id, _: Sel) {
    property_set(this, "invalidated", 1);
    if let Some(number) = property_get(this, "prompt") {
        user_check::cancel(number);
    }
}

// ----- Other kinds of authorization -----

/// Checks the owner for `LARight` by `method`: `then` hears 0 or the `LAError` code.
pub(super) fn check(why: String, method: Method, then: impl FnOnce(isize) + Send + 'static) {
    let code = standing(method.policy());
    if code != 0 {
        return then(code);
    }
    let prompt = Prompt {
        method,
        reason: why,
        fallback: String::new(),
        cancel: String::new(),
        number: user_check::next_prompt(),
    };
    // A phone said above that it could check, so it takes the prompt.
    user_check::authenticate(&prompt, None, move |code, _| then(code));
}
