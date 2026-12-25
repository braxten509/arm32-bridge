//! Cloud records, contacts, maps, and what games against others hand around, as tables of what they hold.
//!
//! Used by `super::register`. Uses `crate::apple::shared::{counted, described, object, properties}`,
//! `crate::apple::graphics::geometry` and `crate::apple_objects::runtime`.
//!
//! What only holds values works; whatever would need Apple's services answers "no" or "not available".
//!
//! Main parts, in order: `register`, the tables (cloud, people, maps, games and shop), and the
//! methods that need more than a table: the values of a cloud record and the pictures of a song.

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{
    Close, EmptyList, Fails, Fill, Itself, Make, Nothing, Same, Tell, Whole,
};
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Text, Weak, Whole as Number};
use crate::apple::shared::described::Told::{self, Failure};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach;

const NO: isize = 0;
const NIL: Told = Told::Whole(0);
const SHOWN: &str = "gamebridgeAnswerShown";
/// What `GKErrorCommunicationsFailure`, number 3, says.
const NO_MATCH: &str = "The requested operation could not be completed due to an error communicating with the server.";
const NO_MAP: Told = Failure("MKErrorDomain", 2, "The server failed to handle a request");

pub(super) fn register() {
    for table in [CLOUD, PEOPLE, MAPS, GAMES] {
        describe(table);
    }
    methods(
        runtime::class_named("CKRecord"),
        &[
            ("initWithRecordType:", new_record as usize),
            ("initWithRecordType:zoneID:", new_record_in as usize),
            ("objectForKey:", value_for as usize),
            ("objectForKeyedSubscript:", value_for as usize),
            ("valueForKey:", any_value_for as usize),
            ("setObject:forKey:", set_value as usize),
            ("setObject:forKeyedSubscript:", set_value as usize),
            ("setValue:forKey:", set_value as usize),
            ("allKeys", all_keys as usize),
            ("changedKeys", all_keys as usize),
        ],
    );
    class_methods(
        runtime::class_named("CKRecordZone"),
        &[("defaultRecordZone", usual_zone as usize)],
    );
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

/// The records of iCloud's databases. They can be filled in; the databases themselves aren't reached.
const CLOUD: &[Described] = &[
    Described {
        name: "CKRecordZoneID",
        properties: &[
            ("zoneName", Text("_defaultZone")),
            ("ownerName", Text("__defaultOwner__")),
        ],
        of_object: &[("initWithZoneName:ownerName:", Fill(&["zoneName", "ownerName"]))],
        ..BARE
    },
    Described {
        name: "CKRecordZone",
        properties: &[("zoneID", Copied)],
        of_object: &[("initWithZoneID:", Fill(&["zoneID"]))],
        ..BARE
    },
    Described {
        name: "CKRecord",
        properties: &[
            ("recordType", Copied),
            ("recordID", Copied),
            ("creationDate", Copied),
            ("modificationDate", Copied),
            ("recordChangeTag", Copied),
        ],
        of_object: &[("initWithRecordType:recordID:", Fill(&["recordType", "recordID"]))],
        ..BARE
    },
    Described {
        name: "CKReference",
        properties: &[("recordID", Copied), ("referenceAction", Number(0))],
        of_object: &[("initWithRecordID:action:", Fill(&["recordID", "referenceAction"]))],
        ..BARE
    },
    Described {
        name: "CKAsset",
        properties: &[("fileURL", Copied)],
        of_object: &[("initWithFileURL:", Fill(&["fileURL"]))],
        ..BARE
    },
    Described {
        name: "CKNotificationInfo",
        properties: &[
            ("alertBody", Copied),
            ("title", Copied),
            ("soundName", Copied),
            ("shouldBadge", Flag(false)),
            ("shouldSendContentAvailable", Flag(false)),
            ("desiredKeys", Copied),
        ],
        ..BARE
    },
    Described {
        name: "CKSubscription",
        properties: &[("subscriptionID", Copied), ("notificationInfo", Copied)],
        ..BARE
    },
    Described {
        name: "CKQuerySubscription",
        parent: "CKSubscription",
        properties: &[
            ("recordType", Copied),
            ("predicate", Copied),
            ("querySubscriptionOptions", Number(0)),
        ],
        of_object: &[
            (
                "initWithRecordType:predicate:options:",
                Fill(&["recordType", "predicate", "querySubscriptionOptions"]),
            ),
            (
                "initWithRecordType:predicate:subscriptionID:options:",
                Fill(&["recordType", "predicate", "subscriptionID", "querySubscriptionOptions"]),
            ),
        ],
        ..BARE
    },
];

const PEOPLE: &[Described] = &[
    Described {
        name: "CNLabeledValue",
        properties: &[("identifier", Copied), ("label", Copied), ("value", Copied)],
        of_class: &[
            ("labeledValueWithLabel:value:", Make(&["label", "value"])),
            ("localizedStringForLabel:", Nothing),
        ],
        of_object: &[("initWithLabel:value:", Fill(&["label", "value"]))],
        ..BARE
    },
    Described {
        name: "CNPhoneNumber",
        properties: &[("stringValue", Copied)],
        of_class: &[("phoneNumberWithStringValue:", Make(&["stringValue"]))],
        of_object: &[("initWithStringValue:", Fill(&["stringValue"]))],
        ..BARE
    },
    Described {
        name: "CNContact",
        properties: &[
            ("identifier", Copied),
            ("contactType", Number(0)),
            ("givenName", Text("")),
            ("middleName", Text("")),
            ("familyName", Text("")),
            ("nickname", Text("")),
            ("organizationName", Text("")),
            ("jobTitle", Text("")),
            ("note", Text("")),
            ("imageData", Copied),
            ("thumbnailImageData", Copied),
            ("phoneNumbers", Copied),
            ("emailAddresses", Copied),
            ("postalAddresses", Copied),
            ("urlAddresses", Copied),
            ("birthday", Copied),
        ],
        of_class: &[("descriptorForAllComparatorKeys", Nothing)],
        of_object: &[
            ("isKeyAvailable:", Whole(NO)),
            ("areKeysAvailable:", Whole(NO)),
            ("imageDataAvailable", Whole(NO)),
        ],
        ..BARE
    },
    Described {
        name: "CNContactFormatter",
        properties: &[("style", Number(0))],
        of_class: &[
            ("stringFromContact:style:", Nothing),
            ("descriptorForRequiredKeysForStyle:", Nothing),
        ],
        of_object: &[("stringFromContact:", Nothing)],
        ..BARE
    },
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
        name: "SKStorefront",
        properties: &[("countryCode", Text("USA")), ("identifier", Text("143441"))],
        ..BARE
    },
    Described {
        name: "SKPaymentDiscount",
        properties: &[
            ("identifier", Copied),
            ("keyIdentifier", Copied),
            ("nonce", Copied),
            ("signature", Copied),
            ("timestamp", Strong),
        ],
        of_object: &[(
            "initWithIdentifier:keyIdentifier:nonce:signature:timestamp:",
            Fill(&["identifier", "keyIdentifier", "nonce", "signature", "timestamp"]),
        )],
        ..BARE
    },
    Described {
        name: "SKDownload",
        properties: &[
            ("contentIdentifier", Copied),
            ("contentURL", Copied),
            ("contentVersion", Copied),
            ("transaction", Strong),
            ("error", Strong),
        ],
        of_class: &[
            ("contentURLForProductID:", Nothing),
            ("deleteContentForProductID:", Nothing),
        ],
        // Failed.
        of_object: &[("downloadState", Whole(4)), ("state", Whole(4))],
        ..BARE
    },
    Described {
        name: "MPMediaItemArtwork",
        properties: &[("image", Strong), ("asks", Copied)],
        ..BARE
    },
];

// ----- the values of a record -----

fn values_of(record: Id) -> Id {
    match property_get(record, "recordValues") {
        Some(values) => values as Id,
        None => {
            let made = runtime::send(runtime::class_named("NSMutableDictionary"), "new", &[]);
            property_set_object(record, "recordValues", made);
            counted::release(made);
            made
        }
    }
}

/// A new object of `class`, begun by `message`.
fn made(class: &str, message: &str, arguments: &[usize]) -> Id {
    let new = runtime::send(runtime::class_named(class), "alloc", &[]);
    counted::autorelease(runtime::send(new, message, arguments))
}

extern "C" fn usual_zone(_class: Class, _: Sel) -> Id {
    let name = made("CKRecordZoneID", "init", &[]);
    made("CKRecordZone", "initWithZoneID:", &[name])
}

extern "C" fn new_record(this: Id, selector: Sel, kind: Id) -> Id {
    new_record_in(this, selector, kind, 0)
}

/// A record without a name of its own gets one nobody else has.
extern "C" fn new_record_in(this: Id, _: Sel, kind: Id, zone: Id) -> Id {
    let number = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
    let text = runtime::send(number, "UUIDString", &[]);
    let zone = if zone == 0 {
        made("CKRecordZoneID", "init", &[])
    } else {
        zone
    };
    let name = made("CKRecordID", "initWithRecordName:zoneID:", &[text, zone]);
    runtime::send(this, "initWithRecordType:recordID:", &[kind, name])
}

/// The parts every record has go by their names here too.
extern "C" fn any_value_for(this: Id, selector: Sel, key: Id) -> Id {
    const PARTS: [&str; 5] = [
        "recordType",
        "recordID",
        "creationDate",
        "modificationDate",
        "recordChangeTag",
    ];
    if key == 0 {
        return 0;
    }
    let text = string::get(key);
    match PARTS.iter().find(|part| **part == text) {
        Some(part) => runtime::send(this, part, &[]),
        None => value_for(this, selector, key),
    }
}

extern "C" fn value_for(this: Id, _: Sel, key: Id) -> Id {
    if key == 0 {
        return 0;
    }
    runtime::send(values_of(this), "objectForKey:", &[key])
}

extern "C" fn set_value(this: Id, _: Sel, value: Id, key: Id) {
    match (value, key) {
        (_, 0) => {}
        (0, key) => {
            runtime::send(values_of(this), "removeObjectForKey:", &[key]);
        }
        (value, key) => {
            runtime::send(values_of(this), "setObject:forKey:", &[value, key]);
        }
    }
}

extern "C" fn all_keys(this: Id, _: Sel) -> Id {
    runtime::send(values_of(this), "allKeys", &[])
}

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
    // The game may let go of the picture from within the block.
    let asks = mach::block_copy(asks as *mut mach::BlockHeader) as usize;
    let block = asks as *const mach::BlockHeader;
    let ask: extern "C" fn(usize, Size) -> Id = unsafe { std::mem::transmute((*block).invoke) };
    let image = ask(asks, size);
    mach::block_release(asks as *mut mach::BlockHeader);
    image
}
