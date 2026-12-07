//! iAd (`ADBannerView`, `ADInterstitialAd`) and AdSupport (`ASIdentifierManager`) stand-ins.
//!
//! Used by `super::register`. Banner and interstitial ads report `ADErrorInventoryUnavailable`
//! to their delegates, and `ASIdentifierManager` returns the all-zero Limit Ad Tracking UUID.
//!
//! Uses `super::{delegate, get_id}`, `super::super::extras`,
//! `crate::apple::shared::{object, properties, stubs}`, `crate::apple_objects::runtime`,
//! and `crate::fw::{controls, geometry, uikit}`.
//!
//! Main parts, in order: ad error and banner-size constants, `register`, iAd banner and
//! interstitial handlers, and `ASIdentifierManager` singleton methods.

use std::sync::OnceLock;

use super::super::extras;
use super::{delegate, get_id};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::{later, tell};
use crate::apple::screens::views::{screen_points, view_state_mut};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

/// `ADErrorInventoryUnavailable`: reported by iAd when no ad is available.
const AD_INVENTORY_UNAVAILABLE: isize = 3;
const AD_ERROR_DOMAIN: &str = "ADErrorDomain";
const AD_CONSTANTS: &[(&str, &str)] = &[
    ("ADErrorDomain", AD_ERROR_DOMAIN),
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

/// Registers iAd string constants and `ASIdentifierManager`, `ADBannerView`, and `ADInterstitialAd`.
pub(super) fn register(registry: &mut Registry) {
    for (name, value) in AD_CONSTANTS {
        registry.data(name, leak(string::make(value)));
    }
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
}

fn no_ad_error() -> Id {
    extras::error(AD_ERROR_DOMAIN, AD_INVENTORY_UNAVAILABLE, "Ad inventory unavailable")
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
        if get_id(this, "delegate") == delegate_object {
            crate::log!("ad banner: no ads here, telling the game none was received");
            tell(
                delegate_object,
                "bannerView:didFailToReceiveAdWithError:",
                &[this, no_ad_error()],
            );
        }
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
        if get_id(this, "delegate") == delegate_object {
            crate::log!("full-screen ad: no ads here, telling the game it failed");
            tell(
                delegate_object,
                "interstitialAd:didFailWithError:",
                &[this, no_ad_error()],
            );
        }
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
