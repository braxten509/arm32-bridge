//! LocalAuthentication (`LAContext`): no passcode or biometry is set up, so every policy fails.
//!
//! Used by `super::register`. Uses `super::super::extras`, `crate::apple::media::media`,
//! `crate::apple::shared`, `crate::apple_objects::runtime`, `crate::apple_system::mach`, and the loader.
//!
//! Main parts, in order: error constants, `register`, and `LAContext` methods.

use super::super::extras;
use crate::apple::media::media;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::define_property;
use crate::apple::shared::stubs;
use crate::apple::shared::user_check;
use crate::apple_objects::runtime::{Id, Sel};
use crate::apple_system::mach::{self, block_copy, block_release, BlockHeader};
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;

/// LocalAuthentication domain, policies, and error codes.
const LA_ERROR_DOMAIN: &str = "com.apple.LocalAuthentication";
const LA_POLICY_DEVICE_OWNER_AUTHENTICATION: isize = 2;
const LA_ERROR_PASSCODE_NOT_SET: isize = -5;
const LA_ERROR_BIOMETRY_NOT_AVAILABLE: isize = -6;
const LA_BIOMETRY_NONE: isize = 0;

/// Registers `LAContext`; AuthenticationServices is in `services::authentication_services`.
pub(super) fn register(_registry: &mut Registry) {
    register_local_authentication();
}

fn register_local_authentication() {
    let context = define_class("LAContext", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        context,
        &[
            ("canEvaluatePolicy:error:", la_can_evaluate_policy as usize),
            ("evaluatePolicy:localizedReason:reply:", la_evaluate_policy as usize),
            (
                "evaluateAccessControl:operation:localizedReason:reply:",
                la_evaluate_access_control as usize,
            ),
            ("invalidate", stubs::return_nothing as usize),
            ("biometryType", la_biometry_type as usize),
            ("localizedFallbackTitle", la_fallback_title as usize),
            ("setLocalizedFallbackTitle:", la_set_fallback_title as usize),
            ("localizedCancelTitle", la_cancel_title as usize),
            ("setLocalizedCancelTitle:", la_set_cancel_title as usize),
            ("localizedReason", la_reason as usize),
            ("setLocalizedReason:", la_set_reason as usize),
            (
                "touchIDAuthenticationAllowableReuseDuration",
                la_reuse_duration as usize,
            ),
            (
                "setTouchIDAuthenticationAllowableReuseDuration:",
                la_set_reuse_duration as usize,
            ),
            ("maxBiometryLockoutAttempts", la_max_lockout as usize),
            ("setMaxBiometryLockoutAttempts:", la_set_max_lockout as usize),
            ("evaluatedPolicyDomainState", stubs::return_nil as usize),
            ("interactionNotAllowed", la_interaction_not_allowed as usize),
            ("setInteractionNotAllowed:", la_set_interaction_not_allowed as usize),
            ("isCredentialSet:", la_is_credential_set as usize),
            ("setCredential:type:", la_set_credential as usize),
        ],
    );
}

define_property!(
    la_fallback_title,
    la_set_fallback_title,
    "localizedFallbackTitle",
    copy,
    0
);
define_property!(la_cancel_title, la_set_cancel_title, "localizedCancelTitle", copy, 0);
define_property!(la_reason, la_set_reason, "localizedReason", copy, 0);
define_property!(la_reuse_duration, la_set_reuse_duration, "reuseDuration", f64, 0.0);
define_property!(la_max_lockout, la_set_max_lockout, "maxBiometryLockoutAttempts", id, 0);
define_property!(
    la_interaction_not_allowed,
    la_set_interaction_not_allowed,
    "interactionNotAllowed",
    bool,
    false
);

fn la_error_for_policy(policy: isize) -> Id {
    let (code, message) = if policy == LA_POLICY_DEVICE_OWNER_AUTHENTICATION {
        (LA_ERROR_PASSCODE_NOT_SET, "Passcode is not set on this device.")
    } else {
        (
            LA_ERROR_BIOMETRY_NOT_AVAILABLE,
            "Biometry is not available on this device.",
        )
    };
    extras::error(LA_ERROR_DOMAIN, code, message)
}

extern "C" fn la_can_evaluate_policy(_this: Id, _: Sel, policy: isize, error_out: *mut Id) -> bool {
    let can_check = user_check::check_owner().is_ok();
    if !can_check && !error_out.is_null() {
        let error = la_error_for_policy(policy);
        unsafe { *error_out = counted::autorelease(error) };
    }
    can_check
}

fn dispatch_la_failure(policy: isize, reply: usize) {
    if reply == 0 {
        return;
    }
    let copied = block_copy(reply as *mut BlockHeader) as usize;
    let payload = Box::into_raw(Box::new((copied, policy))) as usize;
    let work = media::make_callback(payload, |raw_payload| {
        let (handler, policy_kind) = *unsafe { Box::from_raw(raw_payload as *mut (usize, isize)) };
        let error = la_error_for_policy(policy_kind);
        let header = handler as *const BlockHeader;
        let invoke: extern "C" fn(usize, bool, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(handler, false, error);
        counted::release(error);
        block_release(handler as *mut BlockHeader);
    });
    mach::dispatch_async(mach::dispatch_get_global_queue(0, 0), work);
}

extern "C" fn la_evaluate_policy(_this: Id, _: Sel, policy: isize, _reason: Id, reply: usize) {
    dispatch_la_failure(policy, reply);
}

extern "C" fn la_evaluate_access_control(
    _this: Id,
    _: Sel,
    _access_control: Id,
    _operation: isize,
    _reason: Id,
    reply: usize,
) {
    dispatch_la_failure(LA_POLICY_DEVICE_OWNER_AUTHENTICATION, reply);
}

extern "C" fn la_biometry_type(_this: Id, _: Sel) -> isize {
    LA_BIOMETRY_NONE
}

extern "C" fn la_is_credential_set(_this: Id, _: Sel, _credential_type: isize) -> bool {
    false
}

extern "C" fn la_set_credential(_this: Id, _: Sel, _credential: Id, _credential_type: isize) -> bool {
    false
}
