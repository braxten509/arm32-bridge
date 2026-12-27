//! StoreKit payment queue, payments, and payment transaction lifecycle.
//!
//! Used by `super::register` and `super::store_kit_tests`. Handles `SKPaymentQueue`,
//! `SKPayment`, `SKMutablePayment`, and `SKPaymentTransaction` state transitions and
//! observer notifications.
//!
//! Uses `super::{post, storage, store_unavailable_error}`, `super::super::extras`,
//! `crate::apple::shared::{object, properties, stubs}`, `crate::apple_objects::runtime`,
//! and `crate::apple::core_data::{collections, run_loop, string}`.
//!
//! Main parts, in order: the default quantity, `Queue` state and `QUEUES` map,
//! `register`, queue delivery helpers, payment helpers, and Objective-C methods.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::super::extras;
use super::storage::{copied, field, field_set, invalid_argument, object_with, store_value, stored};
use super::{post, store_unavailable_error, FAILED, PURCHASING};
use crate::apple::core_data::collections;
use crate::apple::core_data::run_loop::Work;
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::game_objects::note_named;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DEFAULT_PAYMENT_QUANTITY: isize = 1;

static QUEUES: Mutex<Option<HashMap<Id, Queue>>> = Mutex::new(None);

#[derive(Default)]
pub(super) struct Queue {
    observers: Vec<Id>,
    /// Transactions the game hasn't finished yet.
    unfinished: Vec<Id>,
    /// `(observer, transaction, state)` tuples already delivered.
    pub(super) told: Vec<(Id, Id, isize)>,
    /// Whether a restore finished with no observer notified yet.
    restore_pending: bool,
}

/// Registers `SKPaymentQueue`, `SKPayment`, `SKMutablePayment`, and `SKPaymentTransaction`.
pub(super) fn register() {
    let queue = define_class("SKPaymentQueue", "NSObject", 8);
    class_methods(
        queue,
        &[
            ("defaultQueue", default_queue as usize),
            ("canMakePayments", can_make_payments as usize),
        ],
    );
    methods(
        queue,
        &[
            ("addTransactionObserver:", add_observer as usize),
            ("removeTransactionObserver:", remove_observer as usize),
            ("addPayment:", add_payment as usize),
            ("finishTransaction:", finish_transaction as usize),
            ("restoreCompletedTransactions", restore as usize),
            (
                "restoreCompletedTransactionsWithApplicationUsername:",
                restore_for_user as usize,
            ),
            ("transactions", transactions as usize),
            ("transactionObservers", observers as usize),
            // Nothing is ever bought here, so there is nothing to download.
            ("startDownloads:", stubs::ignore_object as usize),
            ("pauseDownloads:", stubs::ignore_object as usize),
            ("resumeDownloads:", stubs::ignore_object as usize),
            ("cancelDownloads:", stubs::ignore_object as usize),
        ],
    );

    let payment = define_class("SKPayment", "NSObject", 8);
    class_methods(
        payment,
        &[
            ("paymentWithProduct:", class_payment_with_product as usize),
            ("paymentWithProductIdentifier:", class_payment_with_identifier as usize),
        ],
    );
    methods(
        payment,
        &[
            ("quantity", payment_quantity as usize),
            ("productIdentifier", stored as usize),
            ("applicationUsername", stored as usize),
            ("requestData", stored as usize),
            ("paymentDiscount", stored as usize),
            ("simulatesAskToBuyInSandbox", payment_simulates_ask as usize),
        ],
    );

    let mutable = define_class("SKMutablePayment", "SKPayment", 8);
    methods(
        mutable,
        &[
            ("setQuantity:", payment_set_quantity as usize),
            ("setProductIdentifier:", store_value as usize),
            ("setApplicationUsername:", store_value as usize),
            ("setRequestData:", store_value as usize),
            ("setPaymentDiscount:", store_value as usize),
            ("setSimulatesAskToBuyInSandbox:", payment_set_simulates_ask as usize),
        ],
    );

    let transaction_class = define_class("SKPaymentTransaction", "NSObject", 8);
    let getters = [
        "payment",
        "transactionState",
        "transactionIdentifier",
        "transactionDate",
        "transactionReceipt",
        "originalTransaction",
        "error",
        "downloads",
    ];
    methods(transaction_class, &getters.map(|name| (name, stored as usize)));
}

pub(super) fn with_queue<T>(queue: Id, action: impl FnOnce(&mut Queue) -> T) -> T {
    action(
        QUEUES
            .lock()
            .unwrap()
            .get_or_insert_with(HashMap::new)
            .entry(queue)
            .or_default(),
    )
}

define_property!(
    payment_quantity,
    payment_set_quantity,
    "quantity",
    isize,
    DEFAULT_PAYMENT_QUANTITY
);
define_property!(
    payment_simulates_ask,
    payment_set_simulates_ask,
    "simulatesAskToBuyInSandbox",
    bool,
    false
);

fn payment_for(identifier: &str) -> Id {
    object_with("SKPayment", &[("productIdentifier", string::make(identifier))])
}

/// Ends a transaction as Failed, with the error an unreachable store gives.
fn fail(made: Id) {
    for (name, value) in [
        ("transactionState", FAILED as Id),
        ("transactionDate", extras::date(extras::now_since_2001())),
        ("error", store_unavailable_error()),
    ] {
        field_set(made, name, value);
    }
}

fn state_of(transaction: Id) -> isize {
    field(transaction, "transactionState") as isize
}

fn listening(queue: Id, observer: Id) -> bool {
    with_queue(queue, |queue_state| queue_state.observers.contains(&observer))
}

/// Schedules observer updates and pending restore completions on the run loop.
///
/// Each active observer receives unfinished transactions it has not yet heard
/// in their current state, followed by a pending restore completion. Observers
/// removed mid-delivery stop receiving further callbacks.
fn tell_later(queue: Id) {
    post(Work::Native(Box::new(move || {
        let observers = with_queue(queue, |queue_state| queue_state.observers.clone());
        let mut restore_heard = false;
        for observer in observers {
            let (news, restore_pending) = with_queue(queue, |queue_state| {
                if !queue_state.observers.contains(&observer) {
                    return (Vec::new(), false);
                }
                let news: Vec<Id> = queue_state
                    .unfinished
                    .iter()
                    .copied()
                    .filter(|&item| !queue_state.told.contains(&(observer, item, state_of(item))))
                    .collect();
                queue_state
                    .told
                    .retain(|&(seen_observer, item, _)| seen_observer != observer || !news.contains(&item));
                queue_state
                    .told
                    .extend(news.iter().map(|&item| (observer, item, state_of(item))));
                (news, queue_state.restore_pending)
            });
            let updated = "paymentQueue:updatedTransactions:";
            if !news.is_empty() && runtime::responds(observer, updated) {
                runtime::send(observer, updated, &[queue, collections::array_from(&news)]);
            }
            let finished = "paymentQueueRestoreCompletedTransactionsFinished:";
            if (restore_pending || restore_heard) && listening(queue, observer) && runtime::responds(observer, finished)
            {
                with_queue(queue, |queue_state| queue_state.restore_pending = false);
                restore_heard = true;
                runtime::send(observer, finished, &[queue]);
            }
        }
    })));
}

/// Posts `paymentQueue:removedTransactions:` for observers still listening.
fn tell_removed_later(queue: Id, transaction: Id) {
    post(Work::Native(Box::new(move || {
        let removed = "paymentQueue:removedTransactions:";
        for observer in with_queue(queue, |queue_state| queue_state.observers.clone()) {
            if listening(queue, observer) && runtime::responds(observer, removed) {
                runtime::send(observer, removed, &[queue, collections::array_from(&[transaction])]);
            }
        }
    })));
}

extern "C" fn default_queue(_: Class, _: Sel) -> Id {
    static QUEUE: OnceLock<Id> = OnceLock::new();
    *QUEUE.get_or_init(|| runtime::alloc_instance(runtime::class_named("SKPaymentQueue")))
}

/// Reports payments unrestricted (`YES`), matching a device without parental blocks.
extern "C" fn can_make_payments(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn observers(this: Id, _: Sel) -> Id {
    let list = with_queue(this, |queue_state| queue_state.observers.clone());
    counted::autorelease(collections::array_from(&list))
}

/// Adds an observer once and schedules delivery of waiting transactions and restores.
extern "C" fn add_observer(this: Id, _: Sel, observer: Id) {
    if observer == 0 {
        return invalid_argument("Cannot add nil observer");
    }
    note_named(observer);
    let added = with_queue(this, |queue_state| {
        let fresh = !queue_state.observers.contains(&observer);
        if fresh {
            queue_state.observers.push(observer);
        }
        fresh
    });
    if added {
        tell_later(this);
    }
}

/// Removes an observer and clears its delivered-history tracking so re-adding notifies again.
extern "C" fn remove_observer(this: Id, _: Sel, observer: Id) {
    if observer == 0 {
        return invalid_argument("Cannot remove nil observer");
    }
    with_queue(this, |queue_state| {
        queue_state.observers.retain(|&known| known != observer);
        queue_state.told.retain(|&(known, _, _)| known != observer);
    });
}

/// Queues a payment, which then fails because the store can't be reached.
///
/// Copies the payment up front so later mutations on `SKMutablePayment` have no
/// effect. Notifies observers synchronously with `Purchasing`, then settles the
/// same transaction on a later run-loop turn.
extern "C" fn add_payment(this: Id, _: Sel, payment: Id) {
    if payment == 0 {
        return invalid_argument("Cannot add nil payment to SKPaymentQueue");
    }
    let name = runtime::send(payment, "productIdentifier", &[]);
    let identifier = if name == 0 { String::new() } else { string::get(name) };
    if identifier.is_empty() {
        return invalid_argument(&format!(
            "Invalid product identifier: {}",
            if name == 0 { "(null)" } else { "" }
        ));
    }
    let quantity = runtime::send(payment, "quantity", &[]) as isize;
    if quantity < 1 {
        return invalid_argument(&format!("Invalid quantity: {quantity}"));
    }
    let copy = payment_for(&identifier);
    property_set(copy, "quantity", quantity as u64);
    field_set(
        copy,
        "applicationUsername",
        copied(runtime::send(payment, "applicationUsername", &[])),
    );
    field_set(copy, "requestData", runtime::send(payment, "requestData", &[]));
    crate::log!("store: game buys {identifier}: answered 'cannot connect'");
    let made = object_with(
        "SKPaymentTransaction",
        &[("payment", copy), ("transactionState", PURCHASING as Id)],
    );
    let observers = with_queue(this, |queue_state| {
        queue_state.unfinished.push(made);
        queue_state.told.extend(
            queue_state
                .observers
                .iter()
                .map(|&observer| (observer, made, PURCHASING)),
        );
        queue_state.observers.clone()
    });
    let updated = "paymentQueue:updatedTransactions:";
    for observer in observers {
        if listening(this, observer) && runtime::responds(observer, updated) {
            runtime::send(observer, updated, &[this, collections::array_from(&[made])]);
        }
    }
    post(Work::Native(Box::new(move || fail(made))));
    tell_later(this);
}

/// Has nothing to restore, and queues the restore-completed notification.
extern "C" fn restore(this: Id, _: Sel) {
    crate::log!("store: game restores purchases: there are none here");
    with_queue(this, |queue_state| queue_state.restore_pending = true);
    tell_later(this);
}

extern "C" fn restore_for_user(this: Id, selector: Sel, _user: Id) {
    restore(this, selector)
}

extern "C" fn finish_transaction(this: Id, _: Sel, transaction: Id) {
    if with_queue(this, |queue_state| queue_state.unfinished.contains(&transaction))
        && state_of(transaction) == PURCHASING
    {
        return invalid_argument("Cannot finish a purchasing transaction");
    }
    let was_there = with_queue(this, |queue_state| {
        let before = queue_state.unfinished.len();
        queue_state.unfinished.retain(|&item| item != transaction);
        queue_state.told.retain(|&(_, item, _)| item != transaction);
        queue_state.unfinished.len() != before
    });
    if was_there {
        tell_removed_later(this, transaction);
    }
}

extern "C" fn transactions(this: Id, _: Sel) -> Id {
    collections::array_from(&with_queue(this, |queue_state| queue_state.unfinished.clone()))
}

/// Creates an `SKPayment` or `SKMutablePayment` from an `SKProduct`.
extern "C" fn class_payment_with_product(class: Class, _: Sel, product: Id) -> Id {
    let identifier = if product == 0 {
        0
    } else {
        runtime::send(product, "productIdentifier", &[])
    };
    class_payment_with_identifier(class, runtime::sel("paymentWithProductIdentifier:"), identifier)
}

extern "C" fn class_payment_with_identifier(class: Class, _: Sel, identifier: Id) -> Id {
    let payment = runtime::alloc_instance(class);
    field_set(payment, "productIdentifier", copied(identifier));
    payment
}
