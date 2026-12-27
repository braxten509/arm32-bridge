//! Identity cards in Wallet, and money paid out to a card (disbursements).
//!
//! Used by `super::register`. Uses `crate::apple::shared`, `screens::controls` and `services::extras`. No card or identity document is here, so a document request says so.
//!
//! Main parts, in order: the classes' tables, `register`, the elements, and the controller's answers.

use std::sync::OnceLock;

use crate::apple::core_data::string;
use crate::apple::screens::controls::{call_block_later, call_block_later_releasing};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::{add_coding, describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const ERROR_DOMAIN: &str = "PKIdentityErrorDomain";
/// `PKIdentityErrorNotSupported`.
const NOT_SUPPORTED: isize = 1;

const DESCRIPTOR: Described = Described {
    of_object: &[
        ("addElements:withIntentToStore:", Answer::Nothing),
        ("intentToStoreForElement:", Answer::Nothing),
    ],
    ..BARE
};

const CLASSES: &[Described] = &[
    Described {
        name: "PKDisbursementRequest",
        properties: &[
            ("merchantIdentifier", Kind::Copied),
            ("currencyCode", Kind::Copied),
            ("regionCode", Kind::Copied),
            ("supportedNetworks", Kind::Copied),
            ("merchantCapabilities", Kind::Whole(0)),
            ("merchantCategoryCode", Kind::Whole(0)),
            ("summaryItems", Kind::Copied),
            ("supportedRegions", Kind::Copied),
            ("requiredRecipientContactFields", Kind::Copied),
            ("recipientContact", Kind::Strong),
            ("applicationData", Kind::Copied),
        ],
        of_object: &[(
            "initWithMerchantIdentifier:currencyCode:regionCode:supportedNetworks:merchantCapabilities:summaryItems:",
            Answer::Fill(&[
                "merchantIdentifier",
                "currencyCode",
                "regionCode",
                "supportedNetworks",
                "merchantCapabilities",
                "summaryItems",
            ]),
        )],
        ..BARE
    },
    Described {
        name: "PKDisbursementSummaryItem",
        parent: "PKPaymentSummaryItem",
        ..BARE
    },
    Described {
        name: "PKInstantFundsOutFeeSummaryItem",
        parent: "PKPaymentSummaryItem",
        ..BARE
    },
    Described {
        name: "PKIdentityElement",
        properties: &[("name", Kind::Copied), ("age", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "PKIdentityIntentToStore",
        properties: &[("kind", Kind::Whole(0)), ("days", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "PKIdentityDriversLicenseDescriptor",
        ..DESCRIPTOR
    },
    Described {
        name: "PKIdentityNationalIDCardDescriptor",
        properties: &[("regionCode", Kind::Copied)],
        ..DESCRIPTOR
    },
    Described {
        name: "PKIdentityPhotoIDDescriptor",
        ..DESCRIPTOR
    },
    Described {
        name: "PKIdentityRequest",
        properties: &[
            ("descriptor", Kind::Strong),
            ("nonce", Kind::Copied),
            ("merchantIdentifier", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "PKIdentityDocument",
        properties: &[("encryptedData", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "PKIdentityAuthorizationController",
        of_object: &[("cancelRequest", Answer::Nothing)],
        ..BARE
    },
];

/// The class methods of `PKIdentityElement`, each naming one thing a document can show.
const ELEMENTS: [&str; 14] = [
    "givenNameElement",
    "familyNameElement",
    "portraitElement",
    "addressElement",
    "issuingAuthorityElement",
    "documentIssueDateElement",
    "documentExpirationDateElement",
    "documentNumberElement",
    "drivingPrivilegesElement",
    "ageElement",
    "dateOfBirthElement",
    "sexElement",
    "heightElement",
    "documentDHSComplianceStatusElement",
];

pub(super) fn register() {
    describe(CLASSES);
    for name in ["PKDisbursementRequest", "PKIdentityElement", "PKIdentityIntentToStore"] {
        add_coding(name);
    }
    let element = runtime::class_named("PKIdentityElement");
    let named: Vec<(&str, usize)> = ELEMENTS.iter().map(|name| (*name, named_element as usize)).collect();
    class_methods(element, &named);
    class_methods(element, &[("ageThresholdElementWithAge:", age_element as usize)]);
    let intent = runtime::class_named("PKIdentityIntentToStore");
    class_methods(
        intent,
        &[
            ("willNotStoreIntent", will_not_store as usize),
            ("mayStoreIntent", may_store as usize),
            ("mayStoreIntentForDays:", may_store_days as usize),
        ],
    );
    for class in [
        "PKIdentityDriversLicenseDescriptor",
        "PKIdentityNationalIDCardDescriptor",
        "PKIdentityPhotoIDDescriptor",
    ] {
        methods(runtime::class_named(class), &[("elements", elements as usize)]);
        methods(
            runtime::class_named(class),
            &[
                ("addElements:withIntentToStore:", add_elements as usize),
                ("intentToStoreForElement:", intent_for as usize),
            ],
        );
    }
    methods(
        runtime::class_named("PKIdentityAuthorizationController"),
        &[
            ("checkCanRequestDocument:completion:", can_request as usize),
            ("requestDocument:completion:", request_document as usize),
        ],
    );
}

/// The one element of each name, made when first asked for and kept for the program's life.
extern "C" fn named_element(this: Class, selector: Sel) -> Id {
    static MADE: OnceLock<Vec<Id>> = OnceLock::new();
    let made = MADE.get_or_init(|| {
        ELEMENTS
            .iter()
            .map(|name| {
                let element = runtime::alloc_instance(this);
                let name = string::make(name);
                property_set_object(element, "name", name);
                counted::release(name);
                element
            })
            .collect()
    });
    let asked = runtime::lock().sel_name(selector).to_string();
    ELEMENTS
        .iter()
        .position(|name| *name == asked)
        .map_or(0, |place| made[place])
}

extern "C" fn age_element(this: Class, _: Sel, age: isize) -> Id {
    let element = runtime::alloc_instance(this);
    property_set(element, "age", age as u64);
    counted::autorelease(element)
}

/// `PKIdentityIntentToStore`: will not store (0), may store (1), may store for some days (2).
fn intent(class: Class, kind: u64, days: isize) -> Id {
    let intent = runtime::alloc_instance(class);
    property_set(intent, "kind", kind);
    property_set(intent, "days", days as u64);
    counted::autorelease(intent)
}

extern "C" fn will_not_store(this: Class, _: Sel) -> Id {
    intent(this, 0, 0)
}

extern "C" fn may_store(this: Class, _: Sel) -> Id {
    intent(this, 1, 0)
}

extern "C" fn may_store_days(this: Class, _: Sel, days: isize) -> Id {
    intent(this, 2, days)
}

/// What a descriptor asks for: element and intent, one after the other.
fn asked(descriptor: Id) -> Vec<Id> {
    match property_get(descriptor, "asked").unwrap_or(0) as Id {
        0 => Vec::new(),
        list => crate::apple::core_data::collections::array_items(list),
    }
}

extern "C" fn add_elements(this: Id, _: Sel, list: Id, intent: Id) {
    let mut kept = asked(this);
    if list != 0 {
        for element in crate::apple::core_data::collections::array_items(list) {
            kept.push(element);
            kept.push(intent);
        }
    }
    let kept = crate::apple::core_data::collections::array_from(&kept);
    property_set_object(this, "asked", kept);
    counted::release(kept);
}

extern "C" fn elements(this: Id, _: Sel) -> Id {
    let list: Vec<Id> = asked(this).iter().copied().step_by(2).collect();
    crate::apple::core_data::collections::array_autoreleased(&list)
}

extern "C" fn intent_for(this: Id, _: Sel, element: Id) -> Id {
    asked(this)
        .chunks_exact(2)
        .find(|pair| pair[0] == element)
        .map_or(0, |pair| pair[1])
}

extern "C" fn can_request(_this: Id, _: Sel, _descriptor: Id, completion: usize) {
    call_block_later(completion, [0, 0, 0]);
}

extern "C" fn request_document(_this: Id, _: Sel, _request: Id, completion: usize) {
    let error = extras::error(
        ERROR_DOMAIN,
        NOT_SUPPORTED,
        "No identity document can be requested here.",
    );
    call_block_later_releasing(completion, [0, error, 0], vec![error]);
}
