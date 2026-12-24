//! StoreKit product models, product/receipt requests, and store product view controller.
//!
//! Used by `super::register`. Answers `SKProductsRequest` with owned products from
//! `owned-purchases.txt` (or fails offline if nothing is owned) and dismisses store sheets.
//!
//! Uses `super::{post, storage, store_unavailable_error}`, `crate::apple::media::media`,
//! `crate::apple::shared::{object, properties, stubs}`, `crate::apple_objects::runtime`,
//! and `crate::fw::{collections, controls, runloop, string}`.
//!
//! Main parts, in order: `register`, `define_property!` delegate accessors, product
//! construction, request start/cancel handlers, and store product view controller methods.

use super::storage::{copied, field, field_set, object_with, owned, stored, string_list};
use super::{post, store_unavailable_error};
use crate::apple::core_data::collections;
use crate::apple::core_data::run_loop::Work;
use crate::apple::core_data::string;
use crate::apple::media::media;
use crate::apple::screens::controls;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_held};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Registers `SKProduct`, `SKProductsResponse`, `SKRequest`, `SKProductsRequest`,
/// `SKReceiptRefreshRequest`, and `SKStoreProductViewController`.
pub(super) fn register() {
    let product_screen = define_class("SKStoreProductViewController", "UIViewController", 8);
    methods(
        product_screen,
        &[
            ("delegate", request_delegate as usize),
            ("setDelegate:", request_set_delegate as usize),
            ("loadProductWithParameters:completionBlock:", product_load as usize),
            ("gamebridgeAnswerShown", product_answer_shown as usize),
        ],
    );

    let product_class = define_class("SKProduct", "NSObject", 8);
    let getters = [
        "productIdentifier",
        "localizedTitle",
        "localizedDescription",
        "price",
        "priceLocale",
        "downloadContentLengths",
        "downloadContentVersion",
        "contentVersion",
        "discounts",
        "subscriptionPeriod",
        "introductoryPrice",
        "subscriptionGroupIdentifier",
    ];
    methods(product_class, &getters.map(|name| (name, stored as usize)));
    methods(
        product_class,
        &[
            ("isDownloadable", stubs::return_false as usize),
            ("downloadable", stubs::return_false as usize),
            ("isFamilyShareable", stubs::return_false as usize),
        ],
    );

    let response = define_class("SKProductsResponse", "NSObject", 8);
    methods(
        response,
        &[
            ("products", stored as usize),
            ("invalidProductIdentifiers", stored as usize),
        ],
    );

    let request = define_class("SKRequest", "NSObject", 8);
    methods(
        request,
        &[
            ("delegate", request_delegate as usize),
            ("setDelegate:", request_set_delegate as usize),
            ("start", request_start as usize),
            ("cancel", request_cancel as usize),
        ],
    );

    let products = define_class("SKProductsRequest", "SKRequest", 8);
    methods(
        products,
        &[
            ("initWithProductIdentifiers:", request_init as usize),
            ("start", products_request_start as usize),
        ],
    );

    // A receipt refresh fails like a product request (start is SKRequest's).
    let receipt = define_class("SKReceiptRefreshRequest", "SKRequest", 8);
    methods(
        receipt,
        &[
            ("initWithReceiptProperties:", receipt_request_init as usize),
            ("receiptProperties", receipt_properties as usize),
        ],
    );
}

define_property!(request_delegate, request_set_delegate, "delegate", assign, 0);

fn product(identifier: &str) -> Id {
    let name = string::make(identifier);
    let locale = runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[]);
    object_with(
        "SKProduct",
        &[
            ("productIdentifier", name),
            ("localizedTitle", name),
            ("localizedDescription", name),
            ("price", collections::decimal_number(0)),
            ("priceLocale", locale),
            ("downloadContentLengths", collections::array_from(&[])),
            ("downloadContentVersion", string::make("")),
            ("contentVersion", string::make("")),
            ("discounts", collections::array_from(&[])),
        ],
    )
}

/// Stores a copy of the product identifiers passed to `-initWithProductIdentifiers:`.
extern "C" fn request_init(this: Id, _: Sel, identifiers: Id) -> Id {
    let asked = if identifiers == 0 {
        Vec::new()
    } else {
        collections::array_items(runtime::send(identifiers, "allObjects", &[]))
    };
    let asked: Vec<Id> = asked.into_iter().map(copied).collect();
    field_set(this, "productIdentifiers", collections::array_from(&asked));
    this
}

/// Delivers owned products and invalid identifiers to the delegate, or fails if nothing is owned.
extern "C" fn products_request_start(this: Id, selector: Sel) {
    let asked = string_list(field(this, "productIdentifiers"));
    crate::log!("store: game asked about products: {}", asked.join(", "));
    let owned = owned();
    if owned.is_empty() {
        return request_start(this, selector);
    }
    let request = this;
    post(Work::Native(Box::new(move || {
        if property_get(request, "cancelled").is_some() {
            return;
        }
        let (have, missing): (Vec<String>, Vec<String>) =
            asked.into_iter().partition(|identifier| owned.contains(identifier));
        let products: Vec<Id> = have.iter().map(|identifier| product(identifier)).collect();
        let invalid: Vec<Id> = missing.iter().map(|identifier| string::make(identifier)).collect();
        let response = object_with(
            "SKProductsResponse",
            &[
                ("products", collections::array_from(&products)),
                ("invalidProductIdentifiers", collections::array_from(&invalid)),
            ],
        );
        let delegate = property_get(request, "delegate").unwrap_or(0) as Id;
        if delegate != 0 && runtime::responds(delegate, "productsRequest:didReceiveResponse:") {
            runtime::send(delegate, "productsRequest:didReceiveResponse:", &[request, response]);
        }
        // Read again: the game may let go of (or replace) it while answering.
        let delegate = property_get(request, "delegate").unwrap_or(0) as Id;
        if delegate != 0 && runtime::responds(delegate, "requestDidFinish:") {
            runtime::send(delegate, "requestDidFinish:", &[request]);
        }
    })));
}

/// Posts `request:didFailWithError:` to the delegate on the run loop.
extern "C" fn request_start(this: Id, _: Sel) {
    crate::log!("store: product request answered 'not available'");
    let block = media::make_callback(this, |request| {
        if property_get(request, "cancelled").is_some() {
            return;
        }
        let delegate = property_get(request, "delegate").unwrap_or(0) as Id;
        if delegate != 0 && runtime::responds(delegate, "request:didFailWithError:") {
            let error = store_unavailable_error();
            runtime::send(delegate, "request:didFailWithError:", &[request, error]);
        }
    });
    post(Work::Block(block));
}

extern "C" fn request_cancel(this: Id, _: Sel) {
    property_set(this, "cancelled", 1);
}

extern "C" fn receipt_request_init(this: Id, _: Sel, properties: Id) -> Id {
    property_set_held(this, "receiptProperties", properties);
    this
}

extern "C" fn receipt_properties(this: Id, _: Sel) -> Id {
    property_get(this, "receiptProperties").unwrap_or(0) as Id
}

/// Fails `SKStoreProductViewController` loads offline and closes presented product sheets.
extern "C" fn product_load(_this: Id, _: Sel, _parameters: Id, completion: usize) {
    crate::log!("store: product page asked for; answering 'not available'");
    let error = store_unavailable_error();
    controls::call_block_later(completion, [0, error, 0]);
}

extern "C" fn product_answer_shown(this: Id, _: Sel) {
    crate::log!("store page shown: not available here, telling the game it was closed");
    let delegate = property_get(this, "delegate").unwrap_or(0) as Id;
    controls::tell(delegate, "productViewControllerDidFinish:", &[this]);
}
