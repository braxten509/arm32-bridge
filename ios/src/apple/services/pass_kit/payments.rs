//! Apple Pay: what a payment request holds, its updates, and the screens that would take payment.
//!
//! Used by `super::register`. Uses `crate::apple::shared`, `screens::controls` and `services::extras`.
//! Nothing can be paid: no card is set up, so no screen opens and no payment is ever made.
//!
//! Main parts, in order: the values' tables, the screens, `register`, and the request's errors.

use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::call_block_later;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::{add_coding, describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const NO: isize = 0;
const ITEM: &[&str] = &["label", "amount"];
const TYPED_ITEM: &[&str] = &["label", "amount", "type"];
const RANGE: &[&str] = &["startDateComponents", "endDateComponents"];
const RECURRING: &[&str] = &["paymentDescription", "regularBilling", "managementURL"];
const RELOAD: &[&str] = &["paymentDescription", "automaticReloadBilling", "managementURL"];
const DEFERRED: &[&str] = &["paymentDescription", "deferredBilling", "managementURL"];
const TOKEN_CONTEXT: &[&str] = &[
    "merchantIdentifier",
    "externalIdentifier",
    "merchantName",
    "merchantDomain",
    "amount",
];
const ORDER: &[&str] = &[
    "orderTypeIdentifier",
    "orderIdentifier",
    "webServiceURL",
    "authenticationToken",
];

const VALUES: &[Described] = &[
    Described {
        name: "PKPaymentSummaryItem",
        properties: &[
            ("label", Kind::Copied),
            ("amount", Kind::Copied),
            ("type", Kind::Whole(0)),
        ],
        of_class: &[
            ("summaryItemWithLabel:amount:", Answer::Make(ITEM)),
            ("summaryItemWithLabel:amount:type:", Answer::Make(TYPED_ITEM)),
        ],
        ..BARE
    },
    Described {
        name: "PKRecurringPaymentSummaryItem",
        parent: "PKPaymentSummaryItem",
        properties: &[
            ("startDate", Kind::Copied),
            // `NSCalendarUnitMonth`.
            ("intervalUnit", Kind::Whole(8)),
            ("intervalCount", Kind::Whole(1)),
            ("endDate", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "PKDeferredPaymentSummaryItem",
        parent: "PKPaymentSummaryItem",
        properties: &[("deferredDate", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "PKAutomaticReloadPaymentSummaryItem",
        parent: "PKPaymentSummaryItem",
        properties: &[("thresholdAmount", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "PKShippingMethod",
        parent: "PKPaymentSummaryItem",
        properties: &[
            ("identifier", Kind::Copied),
            ("detail", Kind::Copied),
            ("dateComponentsRange", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "PKDateComponentsRange",
        properties: &[
            ("startDateComponents", Kind::Copied),
            ("endDateComponents", Kind::Copied),
        ],
        of_object: &[("initWithStartDateComponents:endDateComponents:", Answer::Fill(RANGE))],
        ..BARE
    },
    Described {
        name: "PKContact",
        properties: &[
            ("name", Kind::Strong),
            ("postalAddress", Kind::Strong),
            ("phoneNumber", Kind::Strong),
            ("emailAddress", Kind::Strong),
            ("supplementarySubLocality", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "PKPaymentRequest",
        properties: &[
            ("merchantIdentifier", Kind::Copied),
            ("countryCode", Kind::Copied),
            ("currencyCode", Kind::Copied),
            ("supportedNetworks", Kind::Copied),
            ("supportedCountries", Kind::Copied),
            ("merchantCapabilities", Kind::Whole(0)),
            ("merchantCategoryCode", Kind::Whole(0)),
            ("paymentSummaryItems", Kind::Copied),
            ("shippingMethods", Kind::Copied),
            ("shippingType", Kind::Whole(0)),
            ("shippingContactEditingMode", Kind::Whole(1)),
            ("requiredBillingContactFields", Kind::Strong),
            ("requiredShippingContactFields", Kind::Strong),
            ("billingContact", Kind::Strong),
            ("shippingContact", Kind::Strong),
            ("applicationData", Kind::Copied),
            ("supportsCouponCode", Kind::Flag(false)),
            ("couponCode", Kind::Copied),
            ("multiTokenContexts", Kind::Copied),
            ("recurringPaymentRequest", Kind::Strong),
            ("automaticReloadPaymentRequest", Kind::Strong),
            ("deferredPaymentRequest", Kind::Strong),
            ("applePayLaterAvailability", Kind::Whole(0)),
        ],
        of_class: &[("availableNetworks", Answer::EmptyList)],
        ..BARE
    },
    Described {
        name: "PKRecurringPaymentRequest",
        properties: &[
            ("paymentDescription", Kind::Copied),
            ("regularBilling", Kind::Strong),
            ("trialBilling", Kind::Strong),
            ("billingAgreement", Kind::Copied),
            ("managementURL", Kind::Strong),
            ("tokenNotificationURL", Kind::Strong),
        ],
        of_object: &[(
            "initWithPaymentDescription:regularBilling:managementURL:",
            Answer::Fill(RECURRING),
        )],
        ..BARE
    },
    Described {
        name: "PKAutomaticReloadPaymentRequest",
        properties: &[
            ("paymentDescription", Kind::Copied),
            ("automaticReloadBilling", Kind::Strong),
            ("billingAgreement", Kind::Copied),
            ("managementURL", Kind::Strong),
            ("tokenNotificationURL", Kind::Strong),
        ],
        of_object: &[(
            "initWithPaymentDescription:automaticReloadBilling:managementURL:",
            Answer::Fill(RELOAD),
        )],
        ..BARE
    },
    Described {
        name: "PKDeferredPaymentRequest",
        properties: &[
            ("paymentDescription", Kind::Copied),
            ("deferredBilling", Kind::Strong),
            ("billingAgreement", Kind::Copied),
            ("managementURL", Kind::Strong),
            ("tokenNotificationURL", Kind::Strong),
            ("freeCancellationDate", Kind::Strong),
            ("freeCancellationDateTimeZone", Kind::Strong),
        ],
        of_object: &[(
            "initWithPaymentDescription:deferredBilling:managementURL:",
            Answer::Fill(DEFERRED),
        )],
        ..BARE
    },
    Described {
        name: "PKPaymentTokenContext",
        properties: &[
            ("merchantIdentifier", Kind::Copied),
            ("externalIdentifier", Kind::Copied),
            ("merchantName", Kind::Copied),
            ("merchantDomain", Kind::Copied),
            ("amount", Kind::Copied),
        ],
        of_object: &[(
            "initWithMerchantIdentifier:externalIdentifier:merchantName:merchantDomain:amount:",
            Answer::Fill(TOKEN_CONTEXT),
        )],
        ..BARE
    },
    Described {
        name: "PKPaymentOrderDetails",
        properties: &[
            ("orderTypeIdentifier", Kind::Copied),
            ("orderIdentifier", Kind::Copied),
            ("webServiceURL", Kind::Strong),
            ("authenticationToken", Kind::Copied),
        ],
        of_object: &[(
            "initWithOrderTypeIdentifier:orderIdentifier:webServiceURL:authenticationToken:",
            Answer::Fill(ORDER),
        )],
        ..BARE
    },
    Described {
        name: "PKPayment",
        properties: &[
            ("token", Kind::Strong),
            ("billingContact", Kind::Strong),
            ("shippingContact", Kind::Strong),
            ("shippingMethod", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "PKPaymentToken",
        properties: &[
            ("paymentMethod", Kind::Strong),
            ("transactionIdentifier", Kind::Copied),
            ("paymentData", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "PKPaymentMethod",
        properties: &[
            ("displayName", Kind::Copied),
            ("network", Kind::Copied),
            ("type", Kind::Whole(0)),
            ("paymentPass", Kind::Strong),
            ("secureElementPass", Kind::Strong),
            ("billingAddress", Kind::Strong),
        ],
        ..BARE
    },
];

const UPDATE: Described = Described {
    parent: "PKPaymentRequestUpdate",
    ..BARE
};
const ERRORS_AND_ITEMS: &[&str] = &["errors", "paymentSummaryItems"];
const ERRORS_ITEMS_METHODS: &[&str] = &["errors", "paymentSummaryItems", "shippingMethods"];

const UPDATES: &[Described] = &[
    Described {
        name: "PKPaymentAuthorizationResult",
        properties: &[
            ("status", Kind::Whole(0)),
            ("errors", Kind::Copied),
            ("orderDetails", Kind::Strong),
        ],
        of_object: &[("initWithStatus:errors:", Answer::Fill(&["status", "errors"]))],
        ..BARE
    },
    Described {
        name: "PKPaymentRequestUpdate",
        properties: &[
            ("status", Kind::Whole(0)),
            ("paymentSummaryItems", Kind::Copied),
            ("errors", Kind::Copied),
            ("shippingMethods", Kind::Copied),
            ("multiTokenContexts", Kind::Copied),
            ("recurringPaymentRequest", Kind::Strong),
            ("automaticReloadPaymentRequest", Kind::Strong),
            ("deferredPaymentRequest", Kind::Strong),
        ],
        of_object: &[("initWithPaymentSummaryItems:", Answer::Fill(&["paymentSummaryItems"]))],
        ..BARE
    },
    Described {
        name: "PKPaymentRequestShippingContactUpdate",
        of_object: &[(
            "initWithErrors:paymentSummaryItems:shippingMethods:",
            Answer::Fill(ERRORS_ITEMS_METHODS),
        )],
        ..UPDATE
    },
    Described {
        name: "PKPaymentRequestShippingMethodUpdate",
        ..UPDATE
    },
    Described {
        name: "PKPaymentRequestPaymentMethodUpdate",
        of_object: &[("initWithErrors:paymentSummaryItems:", Answer::Fill(ERRORS_AND_ITEMS))],
        ..UPDATE
    },
    Described {
        name: "PKPaymentRequestCouponCodeUpdate",
        of_object: &[(
            "initWithErrors:paymentSummaryItems:shippingMethods:",
            Answer::Fill(ERRORS_ITEMS_METHODS),
        )],
        ..UPDATE
    },
    Described {
        name: "PKPaymentRequestMerchantSessionUpdate",
        properties: &[("status", Kind::Whole(0)), ("session", Kind::Strong)],
        of_object: &[("initWithStatus:merchantSession:", Answer::Fill(&["status", "session"]))],
        ..BARE
    },
    Described {
        name: "PKPaymentMerchantSession",
        of_object: &[("initWithDictionary:", Answer::Fill(&["dictionary"]))],
        properties: &[("dictionary", Kind::Copied)],
        ..BARE
    },
];

const SCREENS: &[Described] = &[
    Described {
        name: "PKPaymentAuthorizationViewController",
        parent: "UIViewController",
        properties: &[("delegate", Kind::Weak)],
        of_class: &[
            ("canMakePayments", Answer::Whole(NO)),
            ("canMakePaymentsUsingNetworks:", Answer::Whole(NO)),
            ("canMakePaymentsUsingNetworks:capabilities:", Answer::Whole(NO)),
        ],
        // Apple gives nothing where paying is not possible.
        of_object: &[("initWithPaymentRequest:", Answer::Nothing)],
    },
    Described {
        name: "PKPaymentAuthorizationController",
        properties: &[("delegate", Kind::Weak)],
        of_class: &[
            ("canMakePayments", Answer::Whole(NO)),
            ("canMakePaymentsUsingNetworks:", Answer::Whole(NO)),
            ("canMakePaymentsUsingNetworks:capabilities:", Answer::Whole(NO)),
            ("supportsDisbursements", Answer::Whole(NO)),
        ],
        of_object: &[("initWithPaymentRequest:", Answer::Itself)],
        ..BARE
    },
];

pub(super) fn register() {
    describe(VALUES);
    describe(UPDATES);
    describe(SCREENS);
    for value in VALUES {
        add_coding(value.name);
    }
    methods(
        runtime::class_named("PKPaymentAuthorizationController"),
        &[
            ("presentWithCompletion:", present as usize),
            ("dismissWithCompletion:", dismiss as usize),
        ],
    );
    class_methods(
        runtime::class_named("PKPaymentRequest"),
        &[
            (
                "paymentContactInvalidErrorWithContactField:localizedDescription:",
                contact_error as usize,
            ),
            (
                "paymentShippingAddressInvalidErrorWithKey:localizedDescription:",
                shipping_error as usize,
            ),
            (
                "paymentBillingAddressInvalidErrorWithKey:localizedDescription:",
                billing_error as usize,
            ),
            (
                "paymentShippingAddressUnserviceableErrorWithLocalizedDescription:",
                unserviceable_error as usize,
            ),
            (
                "paymentCouponCodeInvalidErrorWithLocalizedDescription:",
                coupon_error as usize,
            ),
            (
                "paymentCouponCodeExpiredErrorWithLocalizedDescription:",
                expired_error as usize,
            ),
        ],
    );
}

/// The sheet cannot be shown, so presenting reports failure.
extern "C" fn present(_this: Id, _: Sel, completion: usize) {
    call_block_later(completion, [0, 0, 0]);
}

extern "C" fn dismiss(_this: Id, _: Sel, completion: usize) {
    call_block_later(completion, [0, 0, 0]);
}

/// An error of `PKPaymentErrorDomain`, with the field it is about when there is one.
fn payment_error(code: isize, key: &str, field: Id, description: Id) -> Id {
    let text = match description {
        0 => String::new(),
        description => string::get(description),
    };
    let error = extras::error("PKPaymentErrorDomain", code, &text);
    if field != 0 {
        let name = string::make(key);
        let info = collections::dictionary_from(&[(name, field)]);
        property_set_object(error, "userInfo", info);
        counted::release(info);
        counted::release(name);
    }
    counted::autorelease(error)
}

extern "C" fn contact_error(_this: Class, _: Sel, field: Id, description: Id) -> Id {
    payment_error(1, "PKPaymentErrorContactField", field, description)
}

extern "C" fn shipping_error(_this: Class, _: Sel, key: Id, description: Id) -> Id {
    payment_error(1, "PKPaymentErrorPostalAddressKey", key, description)
}

extern "C" fn billing_error(_this: Class, _: Sel, key: Id, description: Id) -> Id {
    payment_error(2, "PKPaymentErrorPostalAddressKey", key, description)
}

extern "C" fn unserviceable_error(_this: Class, _: Sel, description: Id) -> Id {
    payment_error(3, "", 0, description)
}

extern "C" fn coupon_error(_this: Class, _: Sel, description: Id) -> Id {
    payment_error(4, "", 0, description)
}

extern "C" fn expired_error(_this: Class, _: Sel, description: Id) -> Id {
    payment_error(5, "", 0, description)
}
