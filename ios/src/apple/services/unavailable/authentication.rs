//! LocalAuthentication (`LAContext`) and AuthenticationServices Sign-in stand-ins.
//!
//! Used by `super::register`. `LAContext` fails policies asynchronously on a global dispatch
//! queue, `ASAuthorizationAppleIDProvider` reports `NotFound`, `ASAuthorizationController` fails
//! its delegate on the main run loop, and `ASWebAuthenticationSession` cancels asynchronously.
//!
//! Uses `super::super::extras`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::media::media`, `crate::apple::screens::controls`,
//! `crate::apple::shared::{counted, object, properties, stubs}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: error constants, `register`, `LAContext` methods, Sign in with Apple
//! (`ASAuthorizationAppleIDProvider`, `ASAuthorizationAppleIDCredential`,
//! `ASAuthorizationController`), and `ASWebAuthenticationSession`.

use super::super::extras;
use crate::apple::core_data::{collections, string};
use crate::apple::media::media;
use crate::apple::screens::controls::{call_block_later_releasing, later, tell};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{self, block_copy, block_release, BlockHeader};
use crate::loader::symbols::{leak, Registry};

const OBJECT_INSTANCE_SIZE: usize = 8;

/// LocalAuthentication domain, policies, and error codes.
const LA_ERROR_DOMAIN: &str = "com.apple.LocalAuthentication";
const LA_POLICY_DEVICE_OWNER_AUTHENTICATION: isize = 2;
const LA_ERROR_PASSCODE_NOT_SET: isize = -5;
const LA_ERROR_BIOMETRY_NOT_AVAILABLE: isize = -6;
const LA_BIOMETRY_NONE: isize = 0;

/// AuthenticationServices error domains, codes, and credential states.
const AS_AUTHORIZATION_ERROR_DOMAIN: &str = "com.apple.AuthenticationServices.AuthorizationError";
const AS_AUTHORIZATION_ERROR_FAILED: isize = 1004;
const AS_CREDENTIAL_STATE_NOT_FOUND: isize = 2;
const AS_WEB_AUTH_ERROR_DOMAIN: &str = "com.apple.AuthenticationServices.WebAuthenticationSession";
const AS_WEB_AUTH_ERROR_CANCELED_LOGIN: isize = 1;

/// Registers `LAContext`, `ASAuthorizationScopeEmail`, and all AuthenticationServices classes.
pub(super) fn register(registry: &mut Registry) {
    registry.data("ASAuthorizationScopeEmail", leak(string::make("email")));
    register_local_authentication();
    register_apple_id_sign_in();
    register_web_authentication_session();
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

fn register_apple_id_sign_in() {
    let request = define_class("ASAuthorizationRequest", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(request, &[("provider", request_provider as usize)]);

    let apple_id_request = define_class(
        "ASAuthorizationAppleIDRequest",
        "ASAuthorizationRequest",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        apple_id_request,
        &[
            ("requestedScopes", request_scopes as usize),
            ("setRequestedScopes:", request_set_scopes as usize),
            ("requestedOperation", request_operation as usize),
            ("setRequestedOperation:", request_set_operation as usize),
            ("user", request_user as usize),
            ("setUser:", request_set_user as usize),
            ("state", request_state as usize),
            ("setState:", request_set_state as usize),
            ("nonce", request_nonce as usize),
            ("setNonce:", request_set_nonce as usize),
        ],
    );

    let provider = define_class("ASAuthorizationAppleIDProvider", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        provider,
        &[
            ("createRequest", provider_create_request as usize),
            (
                "getCredentialStateForUserID:completion:",
                provider_get_credential_state as usize,
            ),
        ],
    );

    let credential = define_class("ASAuthorizationAppleIDCredential", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        credential,
        &[
            ("user", credential_user as usize),
            ("authorizedScopes", credential_scopes as usize),
            ("authorizationCode", credential_code as usize),
            ("identityToken", credential_token as usize),
            ("email", credential_email as usize),
            ("fullName", credential_full_name as usize),
            ("realUserStatus", credential_real_user_status as usize),
            ("state", credential_state as usize),
        ],
    );

    let controller = define_class("ASAuthorizationController", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        controller,
        &[
            ("initWithAuthorizationRequests:", controller_init as usize),
            ("authorizationRequests", controller_requests as usize),
            ("delegate", controller_delegate as usize),
            ("setDelegate:", controller_set_delegate as usize),
            ("presentationContextProvider", controller_presentation_provider as usize),
            (
                "setPresentationContextProvider:",
                controller_set_presentation_provider as usize,
            ),
            ("performRequests", controller_perform_requests as usize),
            ("performAutoFillAssistedRequests", controller_perform_requests as usize),
            (
                "performRequestsWithOptions:",
                controller_perform_requests_options as usize,
            ),
            ("cancel", stubs::return_nothing as usize),
        ],
    );
}

fn register_web_authentication_session() {
    let session = define_class("ASWebAuthenticationSession", "NSObject", OBJECT_INSTANCE_SIZE);
    counted::count_class(session);
    methods(
        session,
        &[
            (
                "initWithURL:callbackURLScheme:completionHandler:",
                web_session_init as usize,
            ),
            (
                "presentationContextProvider",
                web_session_presentation_provider as usize,
            ),
            (
                "setPresentationContextProvider:",
                web_session_set_presentation_provider as usize,
            ),
            ("prefersEphemeralWebBrowserSession", web_session_ephemeral as usize),
            (
                "setPrefersEphemeralWebBrowserSession:",
                web_session_set_ephemeral as usize,
            ),
            ("canStart", stubs::return_false as usize),
            ("start", web_session_start as usize),
            ("cancel", web_session_cancel as usize),
            ("dealloc", web_session_dealloc as usize),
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

define_property!(request_scopes, request_set_scopes, "requestedScopes", copy, 0);
define_property!(request_operation, request_set_operation, "requestedOperation", copy, 0);
define_property!(request_user, request_set_user, "user", copy, 0);
define_property!(request_state, request_set_state, "state", copy, 0);
define_property!(request_nonce, request_set_nonce, "nonce", copy, 0);

define_property!(controller_delegate, controller_set_delegate, "delegate", assign, 0);
define_property!(
    controller_presentation_provider,
    controller_set_presentation_provider,
    "presentationContextProvider",
    assign,
    0
);

define_property!(
    web_session_presentation_provider,
    web_session_set_presentation_provider,
    "presentationContextProvider",
    assign,
    0
);
define_property!(
    web_session_ephemeral,
    web_session_set_ephemeral,
    "prefersEphemeralWebBrowserSession",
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
    if !error_out.is_null() {
        let error = la_error_for_policy(policy);
        unsafe { *error_out = counted::autorelease(error) };
    }
    false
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

extern "C" fn request_provider(this: Id, _: Sel) -> Id {
    property_get(this, "provider").unwrap_or(0) as Id
}

extern "C" fn provider_create_request(this: Id, _: Sel) -> Id {
    let request = runtime::alloc_instance(runtime::class_named("ASAuthorizationAppleIDRequest"));
    property_set_object(request, "provider", this);
    counted::autorelease(request)
}

extern "C" fn provider_get_credential_state(_this: Id, _: Sel, _user_id: Id, completion: usize) {
    if completion == 0 {
        return;
    }
    let copied = block_copy(completion as *mut BlockHeader) as usize;
    let work = media::make_callback(copied, |handler| {
        let header = handler as *const BlockHeader;
        let invoke: extern "C" fn(usize, isize, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(handler, AS_CREDENTIAL_STATE_NOT_FOUND, 0);
        block_release(handler as *mut BlockHeader);
    });
    mach::dispatch_async(mach::dispatch_get_global_queue(0, 0), work);
}

extern "C" fn credential_user(this: Id, _: Sel) -> Id {
    property_get(this, "user").unwrap_or(0) as Id
}

extern "C" fn credential_scopes(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "authorizedScopes").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let empty = collections::array_from(&[]);
    property_set_object(this, "authorizedScopes", empty);
    counted::release(empty);
    empty
}

extern "C" fn credential_code(this: Id, _: Sel) -> Id {
    property_get(this, "authorizationCode").unwrap_or(0) as Id
}

extern "C" fn credential_token(this: Id, _: Sel) -> Id {
    property_get(this, "identityToken").unwrap_or(0) as Id
}

extern "C" fn credential_email(this: Id, _: Sel) -> Id {
    property_get(this, "email").unwrap_or(0) as Id
}

extern "C" fn credential_full_name(this: Id, _: Sel) -> Id {
    property_get(this, "fullName").unwrap_or(0) as Id
}

extern "C" fn credential_real_user_status(this: Id, _: Sel) -> isize {
    property_get(this, "realUserStatus").unwrap_or(0) as isize
}

extern "C" fn credential_state(this: Id, _: Sel) -> Id {
    property_get(this, "state").unwrap_or(0) as Id
}

extern "C" fn controller_init(this: Id, _: Sel, requests: Id) -> Id {
    let items = if requests == 0 {
        Vec::new()
    } else {
        collections::array_items(requests)
    };
    let copy = collections::array_from(&items);
    property_set_object(this, "authorizationRequests", copy);
    counted::release(copy);
    this
}

extern "C" fn controller_requests(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "authorizationRequests").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let empty = collections::array_from(&[]);
    property_set_object(this, "authorizationRequests", empty);
    counted::release(empty);
    empty
}

extern "C" fn controller_perform_requests(this: Id, _: Sel) {
    crate::log!("authentication: Sign in with Apple requested; no Apple ID here, failing delegate");
    let controller = counted::retain(this);
    later(move || {
        let delegate = property_get(controller, "delegate").unwrap_or(0) as Id;
        let error = extras::error(
            AS_AUTHORIZATION_ERROR_DOMAIN,
            AS_AUTHORIZATION_ERROR_FAILED,
            "Sign in with Apple is not available on this device.",
        );
        tell(
            delegate,
            "authorizationController:didCompleteWithError:",
            &[controller, error],
        );
        counted::release(error);
        counted::release(controller);
    });
}

extern "C" fn controller_perform_requests_options(this: Id, selector: Sel, _options: usize) {
    controller_perform_requests(this, selector);
}

fn replace_session_handler(this: Id, handler: usize) -> usize {
    let previous = property_get(this, "completionHandler").unwrap_or(0) as usize;
    let copied = if handler == 0 {
        0
    } else {
        block_copy(handler as *mut BlockHeader) as usize
    };
    property_set(this, "completionHandler", copied as u64);
    previous
}

fn cleanup_web_session(this: Id) {
    let previous = replace_session_handler(this, 0);
    if previous != 0 {
        block_release(previous as *mut BlockHeader);
    }
    property_set_object(this, "url", 0);
    property_set_object(this, "callbackURLScheme", 0);
}

extern "C" fn web_session_init(this: Id, _: Sel, url: Id, scheme: Id, completion_handler: usize) -> Id {
    counted::track(this, cleanup_web_session);
    property_set_object(this, "url", url);
    if scheme != 0 {
        let copied_scheme = string::make(&string::get(scheme));
        property_set_object(this, "callbackURLScheme", copied_scheme);
        counted::release(copied_scheme);
    }
    let previous = replace_session_handler(this, completion_handler);
    if previous != 0 {
        block_release(previous as *mut BlockHeader);
    }
    this
}

extern "C" fn web_session_start(this: Id, _: Sel) -> bool {
    crate::log!("authentication: ASWebAuthenticationSession start requested; canceling asynchronously");
    let handler = replace_session_handler(this, 0);
    if handler != 0 {
        let error = extras::error(
            AS_WEB_AUTH_ERROR_DOMAIN,
            AS_WEB_AUTH_ERROR_CANCELED_LOGIN,
            "Authentication session was canceled.",
        );
        call_block_later_releasing(handler, [0, error, 0], vec![error]);
        block_release(handler as *mut BlockHeader);
    }
    true
}

extern "C" fn web_session_cancel(this: Id, _: Sel) {
    let handler = replace_session_handler(this, 0);
    if handler != 0 {
        let error = extras::error(
            AS_WEB_AUTH_ERROR_DOMAIN,
            AS_WEB_AUTH_ERROR_CANCELED_LOGIN,
            "Authentication session was canceled.",
        );
        call_block_later_releasing(handler, [0, error, 0], vec![error]);
        block_release(handler as *mut BlockHeader);
    }
}

extern "C" fn web_session_dealloc(this: Id, _: Sel) {
    cleanup_web_session(this);
    let selector = runtime::sel("dealloc");
    let parent = runtime::class_named("NSObject");
    let found = runtime::lock().lookup(parent, selector);
    if let Some(implementation) = found {
        let super_dealloc: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(implementation) };
        super_dealloc(this, selector);
    }
}
