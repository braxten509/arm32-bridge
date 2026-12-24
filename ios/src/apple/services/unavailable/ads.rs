//! iAd, AdSupport (`ASIdentifierManager`), and AppTrackingTransparency (`ATTrackingManager`) stand-ins.
//!
//! Used by `super::register`. Banner and interstitial ads report `ADErrorInventoryUnavailable`
//! to their delegates, `ADClient` says no ad led to the install, `ASIdentifierManager` returns
//! the all-zero Limit Ad Tracking UUID, and `ATTrackingManager` reports tracking denied.
//!
//! Uses `super::{delegate, get_id}`, `super::super::extras`, `crate::apple::media::media`,
//! `crate::apple::shared::{object, properties, stubs}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, `crate::apple::core_data::string`, and `crate::loader::symbols`.
//!
//! Main parts, in order: ad error and banner-size constants, `register`, iAd banner and
//! interstitial handlers, `ADClient` attribution handlers, `ASIdentifierManager`, and
//! `ATTrackingManager`.

use std::sync::OnceLock;

use super::super::extras;
use super::{delegate, get_id};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::media::media;
use crate::apple::screens::controls::{call_block_later, call_block_later_releasing, later, tell};
use crate::apple::screens::views::{screen_points, view_state_mut};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::apple_system::mach;
use crate::loader::symbols::{leak, Registry};

/// `ADErrorInventoryUnavailable`: reported by iAd when no ad is available.
const AD_INVENTORY_UNAVAILABLE: isize = 3;
const AD_ERROR_DOMAIN: &str = "ADErrorDomain";
/// `ADClientErrorLimitAdTracking`: no install details while Limit Ad Tracking is on.
const AD_CLIENT_LIMIT_AD_TRACKING: isize = 1;
const AD_CLIENT_ERROR_DOMAIN: &str = "ADClientErrorDomain";
const AD_CONSTANTS: &[(&str, &str)] = &[
    ("ADBannerContentSizeIdentifier320x50", "ADBannerContentSize320x50"),
    ("ADBannerContentSizeIdentifier480x32", "ADBannerContentSize480x32"),
    ("ADBannerContentSizeIdentifierLandscape", "ADBannerContentSizeLandscape"),
    ("ADBannerContentSizeIdentifierPortrait", "ADBannerContentSizePortrait"),
];
const MEDIUM_RECTANGLE_AD_TYPE: isize = 1;
const MEDIUM_RECTANGLE_WIDTH: f64 = 300.0;
const MEDIUM_RECTANGLE_HEIGHT: f64 = 250.0;
const LANDSCAPE_BANNER_HEIGHT: f64 = 32.0;
const PORTRAIT_BANNER_HEIGHT: f64 = 50.0;
const ZERO_ADVERTISING_UUID: &str = "00000000-0000-0000-0000-000000000000";
/// `ATTrackingManagerAuthorizationStatusDenied`.
const TRACKING_DENIED: usize = 2;

/// The exported error-domain strings, made once. Errors reuse these objects, so games that compare
/// domains by pointer match them.
static AD_DOMAIN: OnceLock<Id> = OnceLock::new();
static CLIENT_DOMAIN: OnceLock<Id> = OnceLock::new();

/// Registers iAd string constants and `ASIdentifierManager`, `ADBannerView`, `ADInterstitialAd`, and
/// `ADClient`.
pub(super) fn register(registry: &mut Registry) {
    for (name, value) in AD_CONSTANTS {
        registry.data(name, leak(string::make(value)));
    }
    registry.data("ADErrorDomain", leak(domain(&AD_DOMAIN, AD_ERROR_DOMAIN)));
    registry.data(
        "ADClientErrorDomain",
        leak(domain(&CLIENT_DOMAIN, AD_CLIENT_ERROR_DOMAIN)),
    );
    let ads = define_class("ASIdentifierManager", "NSObject", 8);
    class_methods(ads, &[("sharedManager", shared_identifier_manager as usize)]);
    methods(
        ads,
        &[
            ("advertisingIdentifier", advertising_identifier as usize),
            ("isAdvertisingTrackingEnabled", stubs::return_false as usize),
        ],
    );

    let banner = define_class("ADBannerView", "UIView", 16);
    class_methods(
        banner,
        &[(
            "sizeFromBannerContentSizeIdentifier:",
            banner_size_for_identifier as usize,
        )],
    );
    methods(
        banner,
        &[
            ("initWithFrame:", banner_init_with_frame as usize),
            ("initWithAdType:", banner_init_with_type as usize),
            ("adType", banner_type as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", banner_set_delegate as usize),
            ("isBannerLoaded", stubs::return_false as usize),
            ("isBannerViewActionInProgress", stubs::return_false as usize),
            ("cancelBannerViewAction", stubs::return_nothing as usize),
            ("setRequiredContentSizeIdentifiers:", stubs::ignore_object as usize),
            ("requiredContentSizeIdentifiers", stubs::return_nil as usize),
            ("setCurrentContentSizeIdentifier:", stubs::ignore_object as usize),
            ("currentContentSizeIdentifier", stubs::return_nil as usize),
            ("advertisingSection", stubs::return_nil as usize),
            ("setAdvertisingSection:", stubs::ignore_object as usize),
        ],
    );

    let interstitial = define_class("ADInterstitialAd", "NSObject", 8);
    methods(
        interstitial,
        &[
            ("delegate", delegate as usize),
            ("setDelegate:", interstitial_set_delegate as usize),
            ("isLoaded", stubs::return_false as usize),
            ("isActionInProgress", stubs::return_false as usize),
            ("cancelAction", stubs::return_nothing as usize),
            ("presentFromViewController:", stubs::ignore_object as usize),
            ("presentInView:", stubs::return_false_for_object as usize),
        ],
    );

    let client = define_class("ADClient", "NSObject", 8);
    class_methods(client, &[("sharedClient", shared_ad_client as usize)]);
    methods(
        client,
        &[
            (
                "determineAppInstallationAttributionWithCompletionHandler:",
                client_install_attribution as usize,
            ),
            ("lookupAdConversionDetails:", client_conversion_details as usize),
            (
                "requestAttributionDetailsWithBlock:",
                client_attribution_details as usize,
            ),
            ("addClientToSegments:replaceExisting:", client_add_to_segments as usize),
        ],
    );

    let tracking = define_class("ATTrackingManager", "NSObject", 8);
    class_methods(
        tracking,
        &[
            ("trackingAuthorizationStatus", tracking_status as usize),
            (
                "requestTrackingAuthorizationWithCompletionHandler:",
                tracking_request_authorization as usize,
            ),
        ],
    );
}

/// The exported error-domain string `name` kept in `slot`.
fn domain(slot: &'static OnceLock<Id>, name: &str) -> Id {
    *slot.get_or_init(|| string::make(name))
}

/// A new "no ad available" error, for the caller to release once it has been passed on.
fn no_ad_error() -> Id {
    extras::error_in(
        domain(&AD_DOMAIN, AD_ERROR_DOMAIN),
        AD_INVENTORY_UNAVAILABLE,
        "Ad inventory unavailable",
    )
}

/// Tells `delegate_object` (if it is still the delegate of `this`) that no ad came, with a new
/// error that is let go of afterwards. `note` goes to the log.
fn tell_no_ad(this: Id, delegate_object: Id, message: &str, note: &str) {
    if get_id(this, "delegate") == delegate_object {
        crate::log!("{note}");
        let error = no_ad_error();
        tell(delegate_object, message, &[this, error]);
        runtime::send(error, "release", &[]);
    }
}

/// Computes the iAd banner size for this screen: 300x250 medium rect or full-width banner.
fn banner_size(kind: isize) -> Size {
    if kind == MEDIUM_RECTANGLE_AD_TYPE {
        return Size {
            width: MEDIUM_RECTANGLE_WIDTH,
            height: MEDIUM_RECTANGLE_HEIGHT,
        };
    }
    let (width, height, _) = screen_points();
    Size {
        width,
        height: if width > height {
            LANDSCAPE_BANNER_HEIGHT
        } else {
            PORTRAIT_BANNER_HEIGHT
        },
    }
}

fn banner_setup(this: Id, kind: isize) -> Id {
    property_set(this, "adType", kind as u64);
    property_set(this, "notDrawn", 1);
    view_state_mut(this).frame.size = banner_size(kind);
    this
}

fn super_init_frame(this: Id, frame: Rect) -> Id {
    let selector = runtime::sel("initWithFrame:");
    let view = runtime::class_named("UIView"); // before taking the lock: it locks too
    let implementation = lock().lookup(view, selector).expect("UIView initWithFrame:");
    let init_frame: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(implementation) };
    init_frame(this, selector, frame)
}

extern "C" fn banner_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, frame);
    banner_setup(this, 0)
}

extern "C" fn banner_init_with_type(this: Id, _: Sel, kind: isize) -> Id {
    super_init_frame(this, Rect::default());
    banner_setup(this, kind)
}

extern "C" fn banner_type(this: Id, _: Sel) -> isize {
    property_get(this, "adType").unwrap_or(0) as isize
}

/// Reports ad failure asynchronously once a banner delegate is attached.
extern "C" fn banner_set_delegate(this: Id, _: Sel, delegate_object: Id) {
    property_set(this, "delegate", delegate_object as u64);
    if delegate_object == 0 {
        return;
    }
    later(move || {
        tell_no_ad(
            this,
            delegate_object,
            "bannerView:didFailToReceiveAdWithError:",
            "ad banner: no ads here, telling the game none was received",
        );
    });
}

extern "C" fn banner_size_for_identifier(_: Class, _: Sel, _identifier: Id) -> Size {
    banner_size(0)
}

extern "C" fn interstitial_set_delegate(this: Id, _: Sel, delegate_object: Id) {
    property_set(this, "delegate", delegate_object as u64);
    if delegate_object == 0 {
        return;
    }
    later(move || {
        tell_no_ad(
            this,
            delegate_object,
            "interstitialAd:didFailWithError:",
            "full-screen ad: no ads here, telling the game it failed",
        );
    });
}

/// Returns the all-zero advertising UUID reported when Limit Ad Tracking is enabled.
extern "C" fn advertising_identifier(_this: Id, _: Sel) -> Id {
    extras::uuid_from_string(ZERO_ADVERTISING_UUID)
}

extern "C" fn shared_identifier_manager(_: Class, _: Sel) -> Id {
    static MANAGER: OnceLock<usize> = OnceLock::new();
    *MANAGER.get_or_init(|| runtime::alloc_instance(runtime::class_named("ASIdentifierManager")))
}

extern "C" fn shared_ad_client(_: Class, _: Sel) -> Id {
    static CLIENT: OnceLock<usize> = OnceLock::new();
    *CLIENT.get_or_init(|| runtime::alloc_instance(runtime::class_named("ADClient")))
}

/// `-determineAppInstallationAttributionWithCompletionHandler:`: the block hears `NO`, since no
/// iAd advertisement led to this install.
extern "C" fn client_install_attribution(_this: Id, _: Sel, handler: usize) {
    call_block_later(handler, [0, 0, 0]);
}

/// `-lookupAdConversionDetails:`: the purchase date (Apple never leaves it nil) is when the app was
/// installed here; the ad impression date is nil, since no advertisement led to this install.
extern "C" fn client_conversion_details(_this: Id, _: Sel, handler: usize) {
    if handler != 0 {
        let purchased = install_date();
        call_block_later_releasing(handler, [purchased, 0, 0], vec![purchased]);
    }
}

/// When this app was installed: its folder's last change, or now if that cannot be read.
fn install_date() -> Id {
    let changed = std::fs::metadata(crate::loader::app_folder())
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok());
    match changed {
        Some(since_1970) => extras::date_from_unix_seconds(since_1970.as_secs_f64()),
        None => extras::date(extras::now_since_2001()),
    }
}

/// `-requestAttributionDetailsWithBlock:`: no details and Apple's Limit Ad Tracking error, matching
/// the tracking switch `ASIdentifierManager` reports.
extern "C" fn client_attribution_details(_this: Id, _: Sel, handler: usize) {
    if handler == 0 {
        return;
    }
    let error = extras::error_in(
        domain(&CLIENT_DOMAIN, AD_CLIENT_ERROR_DOMAIN),
        AD_CLIENT_LIMIT_AD_TRACKING,
        "Limit Ad Tracking is enabled",
    );
    call_block_later_releasing(handler, [0, error, 0], vec![error]);
}

/// `-addClientToSegments:replaceExisting:`: there are no advertising segments to join here.
extern "C" fn client_add_to_segments(_this: Id, _: Sel, _segments: Id, _replace: u8) {}

extern "C" fn tracking_status(_: Class, _: Sel) -> usize {
    TRACKING_DENIED
}

/// Dispatches `ATTrackingManagerAuthorizationStatusDenied` asynchronously on a global queue.
extern "C" fn tracking_request_authorization(_: Class, _: Sel, handler: usize) {
    if handler == 0 {
        return;
    }
    let copied = mach::block_copy(handler as *mut _) as usize;
    let work = media::make_callback(copied, |block| {
        let header = block as *const mach::BlockHeader;
        let invoke: extern "C" fn(usize, usize) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, TRACKING_DENIED);
        mach::block_release(block as *mut _);
    });
    mach::dispatch_async(mach::dispatch_get_global_queue(0, 0), work);
}
