//! Skipping the ad services built into games: every message to one of their classes does nothing.
//!
//! Used by `super::loading` for 64-bit games and by the 32-bit bridge (`objects::bridge`) for older
//! ones. Uses the `super` runtime tables.
//!
//! Main parts, in order: the table of known ad services, `AdServices` (which of them a game
//! has), `starts_word`, the code that answers nothing, and `Runtime::skip_ad_services`.

use rustc_hash::FxHashSet as HashSet;

use super::{Class, Imp, Runtime};

/// The messages that make an object, which a class gets from `NSObject` unless it has its own.
const MAKES_OBJECTS: &[&str] = &["alloc", "allocWithZone:", "new"];

/// Each ad service: a class only it has, and how the names of its classes begin.
///
/// A beginning counts only when the game has that first class too, and only before a capital
/// letter, so a game's own class with a similar name is left alone.
const SERVICES: &[(&str, &[&str])] = &[
    ("ALSdk", &["AL", "ALC", "ALD", "MA"]),
    ("AdColony", &["AdColony"]),
    ("BUAdSDKManager", &["BU", "BUD", "BUFL"]),
    ("Chartboost", &["Chartboost", "CHB"]),
    ("DTBAds", &["DTB"]),
    (
        "FBAdSettings",
        &["FBAd", "FBAudienceNetwork", "FBInterstitial", "FBNative", "FBRewarded"],
    ),
    ("FlurryAds", &["FlurryAd"]),
    ("GADRequest", &["GAD", "GADM", "GAM"]),
    ("HeyzapAds", &["Heyzap", "HZ"]),
    ("HyprMX", &["HyprMX", "HYPR"]),
    ("IASDKCore", &["IA"]),
    ("IMAAdsLoader", &["IMA"]),
    ("IMSdk", &["IM"]),
    ("IronSource", &["IronSource", "IS", "ISLWS", "ISNAd", "Supersonic"]),
    ("MMAdView", &["MM"]),
    ("MTGSDK", &["MTG"]),
    ("MoPub", &["MoPub", "MP"]),
    ("OguryAds", &["Ogury", "OGA"]),
    ("PAGSdk", &["PAG"]),
    ("PHPublisherContentRequest", &["PHPublisher"]),
    ("RevMobAds", &["RevMob"]),
    ("SMAInterstitial", &["SMA"]),
    ("Tapjoy", &["Tapjoy", "TJ", "TJC"]),
    ("TapjoyConnect", &["Tapjoy", "TJ", "TJC"]),
    ("UnityAds", &["UnityAds", "UnityServices", "UADS", "USRV"]),
    ("VungleAds", &["Vungle"]),
    ("VungleSDK", &["Vungle"]),
];

std::arch::global_asm!(
    ".globl ios_ad_service_answer",
    ".p2align 2",
    // What a message to nil gives: zero as a word, a pair, a number or a few floats.
    "ios_ad_service_answer:",
    "mov x0, #0",
    "mov x1, #0",
    "movi d0, #0",
    "movi d1, #0",
    "movi d2, #0",
    "movi d3, #0",
    "ret",
);

extern "C" {
    fn ios_ad_service_answer();
}

/// The ad services one game has.
pub(crate) struct AdServices(Vec<&'static [&'static str]>);

impl AdServices {
    /// The services whose own class `has_class` finds in the game.
    ///
    /// `IOS_KEEP_ADS=1` leaves them all working, to compare the two.
    pub(crate) fn in_game(has_class: impl Fn(&str) -> bool) -> AdServices {
        if std::env::var_os("IOS_KEEP_ADS").is_some() {
            return AdServices(Vec::new());
        }
        let found = SERVICES.iter().filter(|(class, _)| has_class(class));
        AdServices(found.map(|&(_, beginnings)| beginnings).collect())
    }

    /// Whether a class of the game named `name` belongs to one of them.
    pub(crate) fn own(&self, name: &str) -> bool {
        let belongs = |beginning: &&str| {
            name.strip_prefix(*beginning)
                .is_some_and(|rest| rest.is_empty() || starts_word(rest, only_capitals(beginning)))
        };
        self.0.iter().any(|beginnings| beginnings.iter().any(belongs))
    }
}

/// Whether a beginning is only capitals, which other names can have by chance.
fn only_capitals(beginning: &str) -> bool {
    beginning.chars().all(|letter| letter.is_ascii_uppercase())
}

/// Whether `rest` of a class name starts with a new word.
///
/// After a beginning in capitals only it must be a `whole` word such as `Banner` or `SDK`: `ISN_Popup`,
/// `IAPStore` and `GAMEScene` are not of `IS`, `IA` and `GAM`.
fn starts_word(rest: &str, whole: bool) -> bool {
    let mut letters = rest.chars();
    letters.next().is_some_and(|first| first.is_ascii_uppercase())
        && (!whole || rest.starts_with("SDK") || letters.next().is_some_and(|second| second.is_ascii_lowercase()))
}

impl Runtime {
    /// Makes every ad service class among `classes` answer nothing, and gives those classes.
    ///
    /// Nobody can get an object of theirs, so the whole service stays asleep and the game sees no
    /// ad to show. A class built on one of the game's own classes is left working: some services
    /// replace the game's app controller that way.
    pub(super) fn skip_ad_services(&mut self, classes: &[Class]) -> HashSet<Class> {
        let services = AdServices::in_game(|name| {
            let class = self.by_name.get(name).and_then(|class| self.classes.get(class));
            class.is_some_and(|record| record.from_game)
        });
        let skipped: HashSet<Class> = classes
            .iter()
            .copied()
            .filter(|&class| self.only_ad_service(&services, class))
            .collect();
        let makes_objects: Vec<_> = MAKES_OBJECTS.iter().map(|name| self.sel(name)).collect();
        for class in &skipped {
            let meta = self.classes[class].partner;
            let mut selectors: Vec<_> = self.classes[&meta].methods.keys().copied().collect();
            selectors.extend(&makes_objects);
            for selector in selectors {
                self.add_method(meta, selector, ios_ad_service_answer as *const () as Imp);
            }
        }
        skipped
    }

    /// Whether `class` and every class of the game above it belong to ad services.
    fn only_ad_service(&self, services: &AdServices, class: Class) -> bool {
        let mut current = class;
        while let Some(record) = self.classes.get(&current).filter(|record| record.from_game) {
            if !services.own(&record.name) {
                return false;
            }
            current = record.superclass;
        }
        current != class
    }
}
