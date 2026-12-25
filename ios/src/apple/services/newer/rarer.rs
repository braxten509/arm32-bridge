//! Whole classes few games use.
//!
//! Search over a table, pickers of songs and videos, saved passwords, and layers and screens that only keep their
//! settings here.
//!
//! Used by `super::register`. Uses `shared::{described, object}` and `apple_objects::runtime`.
//!
//! Main parts, in order: the table, `register`, searching, and scrolling layers.

use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Close, EmptyList, Fill, Itself, Make, Nothing, Real as Number, Shared};
use crate::apple::shared::described::Answer::{Sent, Tell, Whole as Says};
use crate::apple::shared::described::Kind::{Copied, Flag, Pair, Real, Strong, Weak, Whole};
use crate::apple::shared::described::Told::{Failure, Whole as Hears};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `NSItemProviderItemUnavailableError`.
const NOT_THERE: isize = -1000;

const CLASSES: &[Described] = &[
    // Passwords for web sites are never kept, so there are none to hand out.
    Described {
        name: "NSURLCredentialStorage",
        of_class: &[("sharedCredentialStorage", Shared)],
        of_object: &[
            ("allCredentials", Sent("NSDictionary", "dictionary")),
            ("credentialsForProtectionSpace:", Says(0)),
            ("defaultCredentialForProtectionSpace:", Says(0)),
            ("setCredential:forProtectionSpace:", Nothing),
            ("setDefaultCredential:forProtectionSpace:", Nothing),
            ("removeCredential:forProtectionSpace:", Nothing),
            ("removeCredential:forProtectionSpace:options:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "NSNetServiceBrowser",
        properties: &[("delegate", Weak), ("includesPeerToPeer", Flag(false))],
        of_object: &[
            ("searchForServicesOfType:inDomain:", Nothing),
            ("searchForBrowsableDomains", Nothing),
            ("searchForRegistrationDomains", Nothing),
            ("scheduleInRunLoop:forMode:", Nothing),
            ("removeFromRunLoop:forMode:", Nothing),
            ("stop", Close("delegate", "netServiceBrowserDidStopSearch:", Hears(0))),
        ],
        ..BARE
    },
    Described {
        name: "MPMediaPickerController",
        parent: "UIViewController",
        properties: &[
            ("delegate", Weak),
            ("mediaTypes", Whole(-1)),
            ("allowsPickingMultipleItems", Flag(false)),
            ("showsCloudItems", Flag(true)),
            ("showsItemsWithProtectedAssets", Flag(true)),
            ("prompt", Copied),
        ],
        of_object: &[
            ("initWithMediaTypes:", Fill(&["mediaTypes"])),
            (
                "gamebridgeAnswerShown",
                Close("delegate", "mediaPickerDidCancel:", Hears(0)),
            ),
        ],
        ..BARE
    },
    Described {
        name: "UIVideoEditorController",
        parent: "UINavigationController",
        properties: &[
            ("videoPath", Copied),
            ("videoMaximumDuration", Real(600.0)),
            ("videoQuality", Whole(2)),
        ],
        of_class: &[("canEditVideoAtPath:", Says(0))],
        of_object: &[(
            "gamebridgeAnswerShown",
            Close("delegate", "videoEditorControllerDidCancel:", Hears(0)),
        )],
    },
    Described {
        name: "UISearchDisplayController",
        properties: &[
            ("searchBar", Strong),
            ("searchContentsController", Weak),
            ("searchResultsDataSource", Weak),
            ("searchResultsDelegate", Weak),
            ("searchResultsTitle", Copied),
            ("delegate", Weak),
            ("displaysSearchBarInNavigationBar", Flag(false)),
            ("active", Flag(false)),
        ],
        of_object: &[
            (
                "initWithSearchBar:contentsController:",
                Fill(&["searchBar", "searchContentsController"]),
            ),
            ("navigationItem", Says(0)),
        ],
        ..BARE
    },
    Described {
        name: "UISearchController",
        parent: "UIViewController",
        properties: &[
            ("searchResultsController", Strong),
            ("searchResultsUpdater", Weak),
            ("delegate", Weak),
            ("active", Flag(false)),
            ("obscuresBackgroundDuringPresentation", Flag(true)),
            ("dimsBackgroundDuringPresentation", Flag(true)),
            ("hidesNavigationBarDuringPresentation", Flag(true)),
            ("automaticallyShowsCancelButton", Flag(true)),
            ("automaticallyShowsScopeBar", Flag(true)),
            ("showsSearchResultsController", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "NSItemProvider",
        properties: &[("suggestedName", Copied), ("item", Strong), ("fileURL", Strong)],
        of_object: &[
            ("initWithObject:", Fill(&["item"])),
            ("initWithContentsOfURL:", Fill(&["fileURL"])),
            ("initWithItem:typeIdentifier:", Fill(&["item"])),
            ("registeredTypeIdentifiers", EmptyList),
            ("canLoadObjectOfClass:", Says(0)),
            ("hasItemConformingToTypeIdentifier:", Says(0)),
            ("loadObjectOfClass:completionHandler:", Tell(1, &[Hears(0), NO_ITEM])),
            (
                "loadDataRepresentationForTypeIdentifier:completionHandler:",
                Tell(1, &[Hears(0), NO_ITEM]),
            ),
            (
                "loadFileRepresentationForTypeIdentifier:completionHandler:",
                Tell(1, &[Hears(0), NO_ITEM]),
            ),
            (
                "loadItemForTypeIdentifier:options:completionHandler:",
                Tell(2, &[Hears(0), NO_ITEM]),
            ),
        ],
        ..BARE
    },
    // Layers that would keep their depth or draw in tiles: they are drawn as plain layers.
    Described {
        name: "CATransformLayer",
        parent: "CALayer",
        ..BARE
    },
    Described {
        name: "CATiledLayer",
        parent: "CALayer",
        properties: &[
            ("levelsOfDetail", Whole(1)),
            ("levelsOfDetailBias", Whole(0)),
            ("tileSize", Pair("tileSizeHeight")),
        ],
        of_class: &[("fadeDuration", Number(0.25))],
        ..BARE
    },
    Described {
        name: "CAScrollLayer",
        parent: "CALayer",
        properties: &[("scrollMode", Copied)],
        ..BARE
    },
    // A map has no pictures here: it is an empty view that remembers what was put on it.
    Described {
        name: "MKMapView",
        parent: "UIView",
        properties: &[
            ("delegate", Weak),
            ("mapType", Whole(0)),
            ("zoomEnabled", Flag(true)),
            ("scrollEnabled", Flag(true)),
            ("rotateEnabled", Flag(true)),
            ("pitchEnabled", Flag(true)),
            ("showsUserLocation", Flag(false)),
            ("showsCompass", Flag(true)),
            ("showsScale", Flag(false)),
            ("showsBuildings", Flag(true)),
            ("showsTraffic", Flag(false)),
            ("showsPointsOfInterest", Flag(true)),
            ("userTrackingMode", Whole(0)),
            ("camera", Copied),
        ],
        of_object: &[
            ("annotations", EmptyList),
            ("overlays", EmptyList),
            ("selectedAnnotations", EmptyList),
            ("addAnnotation:", Nothing),
            ("addAnnotations:", Nothing),
            ("removeAnnotation:", Nothing),
            ("removeAnnotations:", Nothing),
            ("addOverlay:", Nothing),
            ("addOverlays:", Nothing),
            ("removeOverlay:", Nothing),
            ("removeOverlays:", Nothing),
            ("selectAnnotation:animated:", Nothing),
            ("deselectAnnotation:animated:", Nothing),
            ("viewForAnnotation:", Says(0)),
            ("dequeueReusableAnnotationViewWithIdentifier:", Says(0)),
            ("userLocation", Says(0)),
            ("isUserLocationVisible", Says(0)),
        ],
        ..BARE
    },
    Described {
        name: "MKPointAnnotation",
        properties: &[
            ("title", Copied),
            ("subtitle", Copied),
            ("coordinate", Pair("longitude")),
        ],
        ..BARE
    },
    Described {
        name: "UTType",
        properties: &[
            ("identifier", Copied),
            ("preferredFilenameExtension", Copied),
            ("localizedDescription", Copied),
        ],
        of_class: &[
            ("typeWithIdentifier:", Make(&["identifier"])),
            ("exportedTypeWithIdentifier:", Make(&["identifier"])),
            ("importedTypeWithIdentifier:", Make(&["identifier"])),
            ("typeWithFilenameExtension:", Make(&["preferredFilenameExtension"])),
        ],
        of_object: &[("copyWithZone:", Itself), ("isDynamic", Says(0))],
        ..BARE
    },
];

const NO_ITEM: crate::apple::shared::described::Told =
    Failure("NSItemProviderErrorDomain", NOT_THERE, "The item isn't available.");

pub(super) fn register() {
    describe(CLASSES);
    methods(
        runtime::class_named("UISearchDisplayController"),
        &[
            ("setActive:animated:", set_active as usize),
            ("searchResultsTableView", results_table as usize),
        ],
    );
    methods(
        runtime::class_named("UISearchController"),
        &[
            ("initWithSearchResultsController:", search_init as usize),
            ("searchBar", search_bar as usize),
        ],
    );
    methods(
        runtime::class_named("CAScrollLayer"),
        &[
            ("scrollToPoint:", scroll_to_point as usize),
            ("scrollToRect:", scroll_to_rect as usize),
        ],
    );
}

// ----- Searching -----

/// The object an object keeps under this name, of this class, made when first asked for.
fn part(this: Id, key: &'static str, class: &str) -> Id {
    if let Some(kept) = property_get(this, key).filter(|kept| *kept != 0) {
        return kept as Id;
    }
    let made = runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[]);
    property_set_object(this, key, made);
    counted::release(made);
    made
}

extern "C" fn set_active(this: Id, _: Sel, active: u8, _animated: u8) {
    runtime::send(this, "setActive:", &[usize::from(active != 0)]);
    if active == 0 {
        let bar = property_get(this, "searchBar").unwrap_or(0) as Id;
        runtime::send(bar, "resignFirstResponder", &[]);
    }
}

/// The table the results go into; it asks the game's own objects for its rows.
extern "C" fn results_table(this: Id, _: Sel) -> Id {
    let table = part(this, "searchResultsTableView", "UITableView");
    for (key, setter) in [
        ("searchResultsDataSource", "setDataSource:"),
        ("searchResultsDelegate", "setDelegate:"),
    ] {
        runtime::send(table, setter, &[property_get(this, key).unwrap_or(0) as Id]);
    }
    table
}

extern "C" fn search_init(this: Id, _: Sel, results: Id) -> Id {
    let made = runtime::send(this, "init", &[]);
    runtime::send(made, "setSearchResultsController:", &[results]);
    made
}

extern "C" fn search_bar(this: Id, _: Sel) -> Id {
    part(this, "ownSearchBar", "UISearchBar")
}

// ----- Scrolling layers -----

/// Shows the part of the layer that begins at this point.
extern "C" fn scroll_to_point(this: Id, _: Sel, place: Point) {
    let (Some(get), Some(set)) = (
        runtime::imp_for(this, runtime::sel("bounds")),
        runtime::imp_for(this, runtime::sel("setBounds:")),
    ) else {
        return;
    };
    let get: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(get) };
    let set: extern "C" fn(Id, Sel, Rect) = unsafe { std::mem::transmute(set) };
    let mut bounds = get(this, runtime::sel("bounds"));
    bounds.origin = place;
    set(this, runtime::sel("setBounds:"), bounds);
}

extern "C" fn scroll_to_rect(this: Id, selector: Sel, place: Rect) {
    scroll_to_point(this, selector, place.origin);
}
