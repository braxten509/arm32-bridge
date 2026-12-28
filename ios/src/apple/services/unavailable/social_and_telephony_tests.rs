//! Unit tests for Phase 8 offline-safe service frameworks and Security helpers.
//!
//! Run by Cargo tests as a companion module of `crate::apple::services::unavailable`. Verifies
//! `ADClient`, `TWRequest`, `SLComposeViewController`, `SLRequest`, `CTTelephonyNetworkInfo`,
//! `CTCarrier`, `GKLocalPlayer`/`GKLeaderboard`/`GKAchievement`, `CMMotionManager`,
//! `CLLocationManager`, and `SecRandomCopyBytes`.
//!
//! Uses `crate::apple::core_data::{run_loop, string}`, `crate::apple::services::system`,
//! `crate::apple_objects::runtime`, and `crate::loader::run`.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Once;

use crate::apple::core_data::{run_loop, string};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::run;

static ATTRIBUTION_CALLED: AtomicBool = AtomicBool::new(false);
static ATTRIBUTION_VALUE: AtomicUsize = AtomicUsize::new(99);
static REQUEST_ERROR_RECEIVED: AtomicBool = AtomicBool::new(false);

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RangeValue {
    location: usize,
    length: usize,
}

#[repr(C)]
struct OneArgBlock {
    isa: usize,
    flags: i32,
    reserved: i32,
    invoke: extern "C" fn(*const OneArgBlock, usize),
}

#[repr(C)]
struct ThreeArgBlock {
    isa: usize,
    flags: i32,
    reserved: i32,
    invoke: extern "C" fn(*const ThreeArgBlock, Id, Id, Id),
}

fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
}

#[own_test]
fn ad_client_twitter_social_and_telephony_classes_answer_offline() {
    setup();
    let client = runtime::send(runtime::class_named("ADClient"), "sharedClient", &[]);
    assert_ne!(client, 0);
    assert_eq!(
        runtime::send(runtime::class_named("ADClient"), "sharedClient", &[]),
        client
    );

    ATTRIBUTION_CALLED.store(false, Ordering::SeqCst);
    ATTRIBUTION_VALUE.store(99, Ordering::SeqCst);
    extern "C" fn record_attribution(_: *const OneArgBlock, attributed: usize) {
        ATTRIBUTION_CALLED.store(true, Ordering::SeqCst);
        ATTRIBUTION_VALUE.store(attributed, Ordering::SeqCst);
    }
    let attribution_block = OneArgBlock {
        isa: 0,
        flags: 1 << 28,
        reserved: 0,
        invoke: record_attribution,
    };
    runtime::send(
        client,
        "determineAppInstallationAttributionWithCompletionHandler:",
        &[&attribution_block as *const OneArgBlock as usize],
    );

    let url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::make("https://api.example.com/status")],
    );
    let twitter = runtime::send(
        runtime::send(runtime::class_named("TWRequest"), "alloc", &[]),
        "initWithURL:parameters:requestMethod:",
        &[url, 0, 1],
    );
    assert_eq!(runtime::send(twitter, "requestMethod", &[]), 1);
    let signed = runtime::send(twitter, "signedURLRequest", &[]);
    assert_ne!(signed, 0);

    let social = runtime::send(
        runtime::class_named("SLRequest"),
        "requestForServiceType:requestMethod:URL:parameters:",
        &[string::make("com.apple.social.twitter"), 2, url, 0],
    );
    assert_eq!(runtime::send(social, "requestMethod", &[]), 2);
    assert_ne!(runtime::send(social, "preparedURLRequest", &[]), 0);

    REQUEST_ERROR_RECEIVED.store(false, Ordering::SeqCst);
    extern "C" fn record_request(_: *const ThreeArgBlock, data: Id, response: Id, error: Id) {
        assert_eq!(data, 0);
        assert_eq!(response, 0);
        REQUEST_ERROR_RECEIVED.store(error != 0, Ordering::SeqCst);
    }
    let request_block = ThreeArgBlock {
        isa: 0,
        flags: 1 << 28,
        reserved: 0,
        invoke: record_request,
    };
    runtime::send(
        social,
        "performRequestWithHandler:",
        &[&request_block as *const ThreeArgBlock as usize],
    );

    for _ in 0..4 {
        run_loop::run_main_loop_briefly();
    }
    assert!(ATTRIBUTION_CALLED.load(Ordering::SeqCst));
    assert_eq!(ATTRIBUTION_VALUE.load(Ordering::SeqCst), 0);
    assert!(REQUEST_ERROR_RECEIVED.load(Ordering::SeqCst));

    let compose_class = runtime::class_named("SLComposeViewController");
    let service = string::make("com.apple.social.facebook");
    assert_eq!(
        runtime::send(compose_class, "isAvailableForServiceType:", &[service]) & 0xFF,
        0
    );
    let compose = runtime::send(compose_class, "composeViewControllerForServiceType:", &[service]);
    assert_ne!(compose, 0);
    assert_eq!(
        string::get(runtime::send(compose, "serviceType", &[])),
        "com.apple.social.facebook"
    );

    let telephony = runtime::send(
        runtime::send(runtime::class_named("CTTelephonyNetworkInfo"), "alloc", &[]),
        "init",
        &[],
    );
    let carrier = runtime::send(telephony, "subscriberCellularProvider", &[]);
    assert_ne!(carrier, 0);
    assert_eq!(runtime::send(carrier, "carrierName", &[]), 0);
    assert_eq!(runtime::send(carrier, "allowsVOIP", &[]) & 0xFF, 1);
    assert_eq!(runtime::send(telephony, "currentRadioAccessTechnology", &[]), 0);
}

#[own_test]
fn game_center_motion_and_location_missing_selectors_round_trip() {
    let _motion_guard = crate::apple::services::system::MOTION_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    setup();
    let local = runtime::send(runtime::class_named("GKLocalPlayer"), "localPlayer", &[]);
    assert_eq!(runtime::send(local, "friends", &[]), 0);
    assert!(runtime::responds(
        local,
        "loadDefaultLeaderboardCategoryIDWithCompletionHandler:"
    ));
    assert!(runtime::responds(
        local,
        "setDefaultLeaderboardCategoryID:completionHandler:"
    ));

    let board = runtime::send(
        runtime::send(runtime::class_named("GKLeaderboard"), "alloc", &[]),
        "init",
        &[],
    );
    let get_range_selector = runtime::sel("range");
    let get_range: extern "C" fn(Id, Sel) -> RangeValue =
        unsafe { std::mem::transmute(runtime::imp_for(board, get_range_selector).expect("range")) };
    assert_eq!(
        get_range(board, get_range_selector),
        RangeValue {
            location: 1,
            length: 25
        }
    );
    let set_range_selector = runtime::sel("setRange:");
    let set_range: extern "C" fn(Id, Sel, RangeValue) =
        unsafe { std::mem::transmute(runtime::imp_for(board, set_range_selector).expect("setRange:")) };
    set_range(
        board,
        set_range_selector,
        RangeValue {
            location: 5,
            length: 10,
        },
    );
    assert_eq!(
        get_range(board, get_range_selector),
        RangeValue {
            location: 5,
            length: 10
        }
    );
    assert_eq!(runtime::send(board, "timeScope", &[]), 2);
    runtime::send(board, "setCategory:", &[string::make("high_scores")]);
    assert_eq!(string::get(runtime::send(board, "category", &[])), "high_scores");

    let motion = runtime::send(
        runtime::send(runtime::class_named("CMMotionManager"), "alloc", &[]),
        "init",
        &[],
    );
    let set_interval_selector = runtime::sel("setAccelerometerUpdateInterval:");
    let set_interval: extern "C" fn(Id, Sel, f64) =
        unsafe { std::mem::transmute(runtime::imp_for(motion, set_interval_selector).expect("setInterval")) };
    let get_interval_selector = runtime::sel("accelerometerUpdateInterval");
    let get_interval: extern "C" fn(Id, Sel) -> f64 =
        unsafe { std::mem::transmute(runtime::imp_for(motion, get_interval_selector).expect("getInterval")) };
    set_interval(motion, set_interval_selector, 0.02);
    assert_eq!(get_interval(motion, get_interval_selector), 0.02);
    runtime::send(motion, "setShowsDeviceMovementDisplay:", &[1]);
    assert_eq!(runtime::send(motion, "showsDeviceMovementDisplay", &[]) & 0xFF, 1);
    assert_ne!(runtime::class_named("CMAttitude"), 0);
    assert_ne!(runtime::class_named("CMDeviceMotion"), 0);

    let location = runtime::send(
        runtime::send(runtime::class_named("CLLocationManager"), "alloc", &[]),
        "init",
        &[],
    );
    runtime::send(location, "setActivityType:", &[3]);
    assert_eq!(runtime::send(location, "activityType", &[]), 3);
    runtime::send(location, "setHeadingOrientation:", &[2]);
    assert_eq!(runtime::send(location, "headingOrientation", &[]), 2);
    runtime::send(location, "setPausesLocationUpdatesAutomatically:", &[0]);
    assert_eq!(
        runtime::send(location, "pausesLocationUpdatesAutomatically", &[]) & 0xFF,
        0
    );

    let mut sample = [0u8; 32];
    assert_eq!(
        crate::apple::core_data::security_key::sec_random_copy_bytes(0, sample.len(), sample.as_mut_ptr()),
        0
    );
    assert!(sample.iter().any(|&byte| byte != 0));
}
