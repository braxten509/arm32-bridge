//! Contacts, maps, and what games against others hand around, as tables of what they hold.
//!
//! Used by `super::register`. Uses `crate::apple::shared::{described, object, properties}`,
//! `crate::apple::graphics::geometry` and `crate::apple_objects::runtime`.
//!
//! What only holds values works; whatever would need Apple's services answers "no" or "not available".
//!
//! Main parts, in order: `register`, the tables (people, maps, games and shop), and the
//! methods that need more than a table: the pictures of a song.

use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::shared::described::Answer::{
    Close, EmptyList, Fails, Fill, Itself, Make, Nothing, Same, Tell, Whole,
};
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Weak, Whole as Number};
use crate::apple::shared::described::Told::{self, Failure};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;

const NO: isize = 0;
const NIL: Told = Told::Whole(0);
const SHOWN: &str = "gamebridgeAnswerShown";
/// What `GKErrorCommunicationsFailure`, number 3, says.
const NO_MATCH: &str = "The requested operation could not be completed due to an error communicating with the server.";
const NO_MAP: Told = Failure("MKErrorDomain", 2, "The server failed to handle a request");

pub(super) fn register() {
    for table in [PEOPLE, MAPS, GAMES] {
        describe(table);
    }
    methods(
        runtime::class_named("MPMediaItemArtwork"),
        &[
            ("initWithImage:", artwork_of as usize),
            ("initWithBoundsSize:requestHandler:", artwork_asking as usize),
            ("bounds", artwork_bounds as usize),
            ("imageCropRect", artwork_bounds as usize),
            ("imageWithSize:", artwork_image as usize),
        ],
    );
}

const PEOPLE: &[Described] = &[
    Described {
        name: "ABPeoplePickerNavigationController",
        parent: "UINavigationController",
        properties: &[
            ("peoplePickerDelegate", Weak),
            ("displayedProperties", Copied),
            ("addressBook", Number(0)),
        ],
        of_object: &[(
            SHOWN,
            Close(
                "peoplePickerDelegate",
                "peoplePickerNavigationControllerDidCancel:",
                NIL,
            ),
        )],
        ..BARE
    },
    Described {
        name: "ABNewPersonViewController",
        parent: "UIViewController",
        properties: &[("newPersonViewDelegate", Weak), ("displayedPerson", Number(0))],
        of_object: &[(
            SHOWN,
            Close(
                "newPersonViewDelegate",
                "newPersonViewController:didCompleteWithNewPerson:",
                NIL,
            ),
        )],
        ..BARE
    },
    Described {
        name: "EKEventEditViewController",
        parent: "UINavigationController",
        properties: &[("editViewDelegate", Weak), ("eventStore", Strong), ("event", Strong)],
        of_object: &[(
            SHOWN,
            Close(
                "editViewDelegate",
                "eventEditViewController:didCompleteWithAction:",
                NIL,
            ),
        )],
        ..BARE
    },
    Described {
        name: "EKReminder",
        properties: &[
            ("title", Copied),
            ("notes", Copied),
            ("calendar", Strong),
            ("completed", Flag(false)),
            ("completionDate", Copied),
            ("dueDateComponents", Copied),
            ("priority", Number(0)),
        ],
        of_class: &[("reminderWithEventStore:", Make(&[]))],
        of_object: &[("addAlarm:", Nothing)],
        ..BARE
    },
    Described {
        name: "EKAlarm",
        properties: &[("relativeOffset", Real(0.0)), ("absoluteDate", Copied)],
        of_class: &[("alarmWithAbsoluteDate:", Make(&["absoluteDate"]))],
        ..BARE
    },
];

const MAPS: &[Described] = &[
    Described {
        name: "CLBeaconRegion",
        parent: "CLRegion",
        properties: &[
            ("identifier", Copied),
            ("proximityUUID", Copied),
            ("major", Copied),
            ("minor", Copied),
            ("notifyEntryStateOnDisplay", Flag(false)),
        ],
        of_object: &[
            (
                "initWithProximityUUID:identifier:",
                Fill(&["proximityUUID", "identifier"]),
            ),
            ("initWithUUID:identifier:", Fill(&["proximityUUID", "identifier"])),
            // Two names for the same thing.
            ("UUID", Same("proximityUUID")),
        ],
        ..BARE
    },
    Described {
        name: "CLPlacemark",
        properties: &[
            ("name", Copied),
            ("country", Copied),
            ("ISOcountryCode", Copied),
            ("locality", Copied),
            ("administrativeArea", Copied),
            ("postalCode", Copied),
            ("thoroughfare", Copied),
            ("location", Copied),
            ("timeZone", Copied),
        ],
        ..BARE
    },
    Described {
        name: "MKPlacemark",
        parent: "CLPlacemark",
        ..BARE
    },
    Described {
        name: "MKMapItem",
        properties: &[
            ("placemark", Strong),
            ("name", Copied),
            ("phoneNumber", Copied),
            ("url", Copied),
        ],
        of_class: &[
            ("mapItemForCurrentLocation", Make(&[])),
            ("openMapsWithItems:launchOptions:", Whole(NO)),
        ],
        of_object: &[
            ("initWithPlacemark:", Fill(&["placemark"])),
            ("openInMapsWithLaunchOptions:", Whole(NO)),
        ],
        ..BARE
    },
    Described {
        name: "MKAnnotationView",
        parent: "UIView",
        properties: &[
            ("reuseIdentifier", Copied),
            ("annotation", Strong),
            ("image", Strong),
            ("enabled", Flag(true)),
            ("highlighted", Flag(false)),
            ("selected", Flag(false)),
            ("canShowCallout", Flag(false)),
            ("leftCalloutAccessoryView", Strong),
            ("rightCalloutAccessoryView", Strong),
            ("draggable", Flag(false)),
        ],
        of_object: &[
            (
                "initWithAnnotation:reuseIdentifier:",
                Fill(&["annotation", "reuseIdentifier"]),
            ),
            ("prepareForReuse", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "MKPinAnnotationView",
        parent: "MKAnnotationView",
        properties: &[
            ("animatesDrop", Flag(false)),
            ("pinColor", Number(0)),
            ("pinTintColor", Strong),
        ],
        ..BARE
    },
    Described {
        name: "MKLocalSearchRequest",
        properties: &[("naturalLanguageQuery", Copied), ("resultTypes", Number(0))],
        of_object: &[("initWithNaturalLanguageQuery:", Fill(&["naturalLanguageQuery"]))],
        ..BARE
    },
    Described {
        name: "MKLocalSearch",
        of_object: &[
            ("initWithRequest:", Itself),
            ("startWithCompletionHandler:", Tell(0, &[NIL, NO_MAP])),
            ("cancel", Nothing),
            ("isSearching", Whole(NO)),
        ],
        ..BARE
    },
    Described {
        name: "MKDirections",
        of_object: &[
            ("initWithRequest:", Itself),
            ("calculateDirectionsWithCompletionHandler:", Tell(0, &[NIL, NO_MAP])),
            ("calculateETAWithCompletionHandler:", Tell(0, &[NIL, NO_MAP])),
            ("cancel", Nothing),
            ("isCalculating", Whole(NO)),
        ],
        ..BARE
    },
    Described {
        name: "MKMapSnapshotter",
        of_object: &[
            ("initWithOptions:", Itself),
            ("startWithCompletionHandler:", Tell(0, &[NIL, NO_MAP])),
            ("startWithQueue:completionHandler:", Tell(1, &[NIL, NO_MAP])),
            ("cancel", Nothing),
            ("isLoading", Whole(NO)),
        ],
        ..BARE
    },
];

/// What games against others, and the shop, hand around; none comes from here.
const GAMES: &[Described] = &[
    Described {
        name: "GKInvite",
        properties: &[
            ("sender", Strong),
            ("hosted", Flag(false)),
            ("playerGroup", Number(0)),
            ("playerAttributes", Number(0)),
        ],
        ..BARE
    },
    Described {
        name: "GKMatch",
        properties: &[("delegate", Weak)],
        of_object: &[
            ("players", EmptyList),
            ("playerIDs", EmptyList),
            ("expectedPlayerCount", Whole(NO)),
            (
                "sendData:toPlayers:dataMode:error:",
                Fails(3, "GKErrorDomain", 3, NO_MATCH),
            ),
            (
                "sendDataToAllPlayers:withDataMode:error:",
                Fails(2, "GKErrorDomain", 3, NO_MATCH),
            ),
            ("voiceChatWithName:", Nothing),
            ("disconnect", Nothing),
            ("chooseBestHostingPlayerWithCompletionHandler:", Tell(0, &[NIL])),
        ],
        ..BARE
    },
    Described {
        name: "MPMediaItemArtwork",
        properties: &[("image", Strong), ("asks", Copied)],
        ..BARE
    },
];

// ----- the picture of a song -----

extern "C" fn artwork_of(this: Id, _: Sel, image: Id) -> Id {
    runtime::send(this, "setImage:", &[image]);
    this
}

/// `asks` is called with a size whenever the picture is wanted.
extern "C" fn artwork_asking(this: Id, _: Sel, size: Size, asks: usize) -> Id {
    property_set(this, "artwork.width", size.width.to_bits());
    property_set(this, "artwork.height", size.height.to_bits());
    runtime::send(this, "setAsks:", &[asks]);
    this
}

extern "C" fn artwork_bounds(this: Id, _: Sel) -> Rect {
    let side = |key| property_get(this, key).map(f64::from_bits);
    let size = match (side("artwork.width"), side("artwork.height")) {
        (Some(width), Some(height)) => Size { width, height },
        _ => image_size(property_get(this, "image").unwrap_or(0) as Id),
    };
    Rect::new(0.0, 0.0, size.width, size.height)
}

fn image_size(image: Id) -> Size {
    let selector = runtime::sel("size");
    match runtime::imp_for(image, selector).filter(|_| image != 0) {
        Some(found) => {
            let ask: extern "C" fn(Id, Sel) -> Size = unsafe { std::mem::transmute(found) };
            ask(image, selector)
        }
        None => Size::default(),
    }
}

extern "C" fn artwork_image(this: Id, _: Sel, size: Size) -> Id {
    let asks = property_get(this, "asks").unwrap_or(0) as usize;
    if asks == 0 {
        return property_get(this, "image").unwrap_or(0) as Id;
    }
    let bounds = artwork_bounds(this, 0).size;
    let requested =
        if bounds.width > 0.0 && bounds.height > 0.0 && (size.width > bounds.width || size.height > bounds.height) {
            bounds
        } else {
            size
        };
    // The game may let go of the picture from within the block.
    let asks = mach::block_copy(asks as *mut mach::BlockHeader) as usize;
    let block = asks as *const mach::BlockHeader;
    let ask: extern "C" fn(usize, Size) -> Id = unsafe { std::mem::transmute((*block).invoke) };
    let image = ask(asks, requested);
    mach::block_release(asks as *mut mach::BlockHeader);
    image
}
