//! Offline stand-ins for iAd attribution, Twitter/Social requests, and CoreTelephony.
//!
//! Provides `ADClient`, `TWRequest`, `SLComposeViewController`, `SLRequest`,
//! `CTTelephonyNetworkInfo`, and `CTCarrier` so games run offline without missing-class errors.
//! Registered by `super::register`. Exported string constants already live in `sdk_constants.tsv`.
//!
//! Uses `super::super::extras`, `crate::apple::core_data::{run_loop, string}`,
//! `crate::apple::shared::{counted, object, properties, stubs}`, `crate::apple_objects::runtime`,
//! and `crate::apple_system::mach`.
//!
//! Main parts, in order: error constants and singletons, `register`, `ADClient`, `TWRequest` and
//! `SLRequest`, `SLComposeViewController`, and `CTTelephonyNetworkInfo` / `CTCarrier`.

use std::sync::OnceLock;

use super::super::extras;
use crate::apple::core_data::{run_loop, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const AD_CLIENT_ERROR_DOMAIN: &str = "ADClientErrorDomain";
/// `ADClientErrorLimitAdTracking` / attribution unavailable offline.
const AD_CLIENT_UNAVAILABLE: isize = 1;
const SOCIAL_ERROR_DOMAIN: &str = "NSURLErrorDomain";
/// `NSURLErrorNotConnectedToInternet`.
const OFFLINE_ERROR_CODE: isize = -1009;
const METHOD_POST: isize = 1;
const METHOD_DELETE: isize = 2;
const METHOD_PUT: isize = 3;

static SHARED_AD_CLIENT: OnceLock<Id> = OnceLock::new();

/// Registers `ADClient`, `TWRequest`, `SLComposeViewController`, `SLRequest`,
/// `CTTelephonyNetworkInfo`, and `CTCarrier`.
pub(super) fn register() {
    register_ad_client();
    register_social_and_twitter();
    register_telephony();
}

fn register_ad_client() {
    let client = define_class("ADClient", "NSObject", 8);
    class_methods(client, &[("sharedClient", shared_ad_client as usize)]);
    methods(
        client,
        &[
            (
                "determineAppInstallationAttributionWithCompletionHandler:",
                ad_client_determine_attribution as usize,
            ),
            ("lookupAdConversionDetails:", ad_client_lookup_conversion as usize),
            ("addClientToSegments:replaceExisting:", ad_client_add_segments as usize),
            (
                "requestAttributionDetailsWithBlock:",
                ad_client_request_details as usize,
            ),
        ],
    );
}

fn register_social_and_twitter() {
    let twitter_request = define_class("TWRequest", "NSObject", 8);
    methods(
        twitter_request,
        &[
            ("initWithURL:parameters:requestMethod:", twitter_request_init as usize),
            ("account", request_account as usize),
            ("setAccount:", request_set_account as usize),
            ("requestMethod", request_method as usize),
            ("URL", request_url as usize),
            ("parameters", request_parameters as usize),
            ("addMultiPartData:withName:type:", stubs::ignore_three_objects as usize),
            ("signedURLRequest", request_prepared_url_request as usize),
            ("performRequestWithHandler:", request_perform as usize),
        ],
    );

    let compose = define_class("SLComposeViewController", "UIViewController", 8);
    class_methods(
        compose,
        &[
            ("isAvailableForServiceType:", compose_is_available as usize),
            ("composeViewControllerForServiceType:", compose_for_service as usize),
        ],
    );
    methods(
        compose,
        &[
            ("serviceType", compose_service_type as usize),
            ("completionHandler", compose_completion as usize),
            ("setCompletionHandler:", compose_set_completion as usize),
            ("setInitialText:", yes_with_object as usize),
            ("addImage:", yes_with_object as usize),
            ("addURL:", yes_with_object as usize),
            ("removeAllImages", stubs::return_true as usize),
            ("removeAllURLs", stubs::return_true as usize),
            ("gamebridgeAnswerShown", compose_answer_shown as usize),
            ("dealloc", compose_dealloc as usize),
        ],
    );

    let social_request = define_class("SLRequest", "NSObject", 8);
    class_methods(
        social_request,
        &[(
            "requestForServiceType:requestMethod:URL:parameters:",
            social_request_make as usize,
        )],
    );
    methods(
        social_request,
        &[
            ("account", request_account as usize),
            ("setAccount:", request_set_account as usize),
            ("requestMethod", request_method as usize),
            ("URL", request_url as usize),
            ("parameters", request_parameters as usize),
            ("addMultipartData:withName:type:", stubs::ignore_three_objects as usize),
            ("addMultipartData:withName:type:filename:", ignore_four_objects as usize),
            ("preparedURLRequest", request_prepared_url_request as usize),
            ("performRequestWithHandler:", request_perform as usize),
        ],
    );
}

fn register_telephony() {
    let carrier = define_class("CTCarrier", "NSObject", 8);
    methods(
        carrier,
        &[
            ("carrierName", stubs::return_nil as usize),
            ("mobileCountryCode", stubs::return_nil as usize),
            ("mobileNetworkCode", stubs::return_nil as usize),
            ("isoCountryCode", stubs::return_nil as usize),
            ("allowsVOIP", stubs::return_true as usize),
        ],
    );

    let network_info = define_class("CTTelephonyNetworkInfo", "NSObject", 8);
    counted::count_class(network_info);
    methods(
        network_info,
        &[
            ("init", telephony_init as usize),
            ("subscriberCellularProvider", telephony_carrier as usize),
            (
                "subscriberCellularProviderDidUpdateNotifier",
                telephony_notifier as usize,
            ),
            (
                "setSubscriberCellularProviderDidUpdateNotifier:",
                telephony_set_notifier as usize,
            ),
            ("currentRadioAccessTechnology", stubs::return_nil as usize),
            ("dealloc", telephony_dealloc as usize),
        ],
    );
}

fn replace_copied_block(this: Id, key: &'static str, block: usize) {
    let previous = property_get(this, key).unwrap_or(0) as usize;
    let copied = if block == 0 {
        0
    } else {
        block_copy(block as *mut BlockHeader) as usize
    };
    property_set(this, key, copied as u64);
    if previous != 0 {
        block_release(previous as *mut BlockHeader);
    }
}

fn call_super_dealloc(this: Id, parent_name: &str) {
    let selector = runtime::sel("dealloc");
    let parent = runtime::class_named(parent_name);
    let implementation = runtime::lock().lookup(parent, selector);
    if let Some(implementation) = implementation {
        let super_dealloc: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(implementation) };
        super_dealloc(this, selector);
    }
}

fn post_block_one_word(handler: usize, first: usize) {
    if handler == 0 {
        return;
    }
    let copied = block_copy(handler as *mut BlockHeader) as usize;
    if copied == 0 {
        return;
    }
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let header = copied as *const BlockHeader;
        let invoke: extern "C" fn(usize, usize) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(copied, first);
        block_release(copied as *mut BlockHeader);
    })));
}

fn post_block_with_owned_error(handler: usize, error: Id, three_arguments: bool) {
    if handler == 0 {
        if error != 0 {
            counted::release(error);
        }
        return;
    }
    let copied = block_copy(handler as *mut BlockHeader) as usize;
    if copied == 0 {
        if error != 0 {
            counted::release(error);
        }
        return;
    }
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let header = copied as *const BlockHeader;
        if three_arguments {
            let invoke: extern "C" fn(usize, Id, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
            invoke(copied, 0, 0, error);
        } else {
            let invoke: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
            invoke(copied, 0, error);
        }
        block_release(copied as *mut BlockHeader);
        if error != 0 {
            counted::release(error);
        }
    })));
}

extern "C" fn shared_ad_client(_: Class, _: Sel) -> Id {
    *SHARED_AD_CLIENT.get_or_init(|| runtime::alloc_instance(runtime::class_named("ADClient")))
}

extern "C" fn ad_client_determine_attribution(_: Id, _: Sel, handler: usize) {
    post_block_one_word(handler, 0);
}

extern "C" fn ad_client_lookup_conversion(_: Id, _: Sel, handler: usize) {
    post_block_with_owned_error(handler, 0, false);
}

extern "C" fn ad_client_add_segments(_: Id, _: Sel, _segments: Id, _replace: bool) {}

extern "C" fn ad_client_request_details(_: Id, _: Sel, handler: usize) {
    let error = extras::error(
        AD_CLIENT_ERROR_DOMAIN,
        AD_CLIENT_UNAVAILABLE,
        "Ad attribution unavailable offline",
    );
    post_block_with_owned_error(handler, error, false);
}

extern "C" fn twitter_request_init(this: Id, _: Sel, url: Id, parameters: Id, method: isize) -> Id {
    property_set_object(this, "url", url);
    property_set_object(this, "parameters", parameters);
    property_set(this, "requestMethod", method as u64);
    this
}

extern "C" fn social_request_make(
    class: Class,
    _: Sel,
    service_type: Id,
    method: isize,
    url: Id,
    parameters: Id,
) -> Id {
    let request = runtime::alloc_instance(class);
    property_set_object(request, "serviceType", service_type);
    property_set_object(request, "url", url);
    property_set_object(request, "parameters", parameters);
    property_set(request, "requestMethod", method as u64);
    counted::autorelease(request)
}

extern "C" fn request_account(this: Id, _: Sel) -> Id {
    property_get(this, "account").unwrap_or(0) as Id
}

extern "C" fn request_set_account(this: Id, _: Sel, account: Id) {
    property_set_object(this, "account", account);
}

extern "C" fn request_method(this: Id, _: Sel) -> isize {
    property_get(this, "requestMethod").unwrap_or(0) as isize
}

extern "C" fn request_url(this: Id, _: Sel) -> Id {
    property_get(this, "url").unwrap_or(0) as Id
}

extern "C" fn request_parameters(this: Id, _: Sel) -> Id {
    property_get(this, "parameters").unwrap_or(0) as Id
}

extern "C" fn request_prepared_url_request(this: Id, _: Sel) -> Id {
    let url = request_url(this, 0);
    if url == 0 {
        return 0;
    }
    let request = runtime::send(runtime::class_named("NSMutableURLRequest"), "requestWithURL:", &[url]);
    if request != 0 {
        let verb = match request_method(this, 0) {
            METHOD_POST => "POST",
            METHOD_DELETE => "DELETE",
            METHOD_PUT => "PUT",
            _ => "GET",
        };
        if runtime::responds(request, "setHTTPMethod:") {
            runtime::send(request, "setHTTPMethod:", &[string::make(verb)]);
        }
    }
    request
}

extern "C" fn request_perform(_: Id, _: Sel, handler: usize) {
    let error = extras::error(SOCIAL_ERROR_DOMAIN, OFFLINE_ERROR_CODE, "Offline");
    post_block_with_owned_error(handler, error, true);
}

extern "C" fn compose_is_available(_: Class, _: Sel, _service_type: Id) -> bool {
    false
}

extern "C" fn compose_for_service(class: Class, _: Sel, service_type: Id) -> Id {
    let controller = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    if controller == 0 {
        return 0;
    }
    property_set_object(controller, "serviceType", service_type);
    counted::autorelease(controller)
}

extern "C" fn compose_service_type(this: Id, _: Sel) -> Id {
    property_get(this, "serviceType").unwrap_or(0) as Id
}

extern "C" fn compose_completion(this: Id, _: Sel) -> usize {
    property_get(this, "completionHandler").unwrap_or(0) as usize
}

extern "C" fn compose_set_completion(this: Id, _: Sel, handler: usize) {
    replace_copied_block(this, "completionHandler", handler);
}

extern "C" fn compose_answer_shown(this: Id, _: Sel) {
    // SLComposeViewControllerResultCancelled = 0; clear after posting so captured state frees promptly.
    post_block_one_word(compose_completion(this, 0), 0);
    replace_copied_block(this, "completionHandler", 0);
}

extern "C" fn compose_dealloc(this: Id, _: Sel) {
    replace_copied_block(this, "completionHandler", 0);
    property_set_object(this, "serviceType", 0);
    call_super_dealloc(this, "UIViewController");
}

extern "C" fn yes_with_object(_: Id, _: Sel, _: Id) -> bool {
    true
}

extern "C" fn ignore_four_objects(_: Id, _: Sel, _: Id, _: Id, _: Id, _: Id) {}

extern "C" fn telephony_carrier(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "carrier").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let created = runtime::alloc_instance(runtime::class_named("CTCarrier"));
    property_set_object(this, "carrier", created);
    counted::release(created);
    created
}

extern "C" fn telephony_notifier(this: Id, _: Sel) -> usize {
    property_get(this, "updateNotifier").unwrap_or(0) as usize
}

extern "C" fn telephony_set_notifier(this: Id, _: Sel, block: usize) {
    replace_copied_block(this, "updateNotifier", block);
}

fn cleanup_telephony(this: Id) {
    replace_copied_block(this, "updateNotifier", 0);
    property_set_object(this, "carrier", 0);
}

extern "C" fn telephony_init(this: Id, _: Sel) -> Id {
    counted::track(this, cleanup_telephony);
    this
}

extern "C" fn telephony_dealloc(this: Id, _: Sel) {
    cleanup_telephony(this);
    call_super_dealloc(this, "NSObject");
}
