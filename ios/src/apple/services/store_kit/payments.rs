//! StoreKit payment queue, payments, and payment transaction lifecycle.
//!
//! Used by `super::register` and `super::store_kit_tests`. Handles `SKPaymentQueue`,
//! `SKPayment`, `SKMutablePayment`, and `SKPaymentTransaction` state transitions and
//! observer notifications.
//!
//! Uses `super::{post, storage, store_unavailable_error}`, `super::super::extras`,
//! `crate::apple::shared::{object, properties, stubs}`, `crate::apple_objects::runtime`,
//! and `crate::fw::{collections, data, runloop, string}`.
//!
//! Main parts, in order: transaction-ID constants, `Queue` state and `QUEUES` map,
//! `register`, queue delivery helpers, transaction builders, and Objective-C methods.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use super::super::extras;
use super::storage::{copied, field, field_set, invalid_argument, object_with, owned, store_value, stored};
use super::{post, store_unavailable_error, FAILED, PURCHASED, PURCHASING, RESTORED};
use crate::apple::core_data::collections;
use crate::apple::core_data::data;
use crate::apple::core_data::run_loop::Work;
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x100_0000_01b3;
const ORIGINAL_NUMBER_MODULUS: u64 = 100_000_000_000_000;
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
            // Owned products have nothing to download.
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
            ("simulatesAskToBuyInSandbox", stubs::return_false as usize),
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
            ("setSimulatesAskToBuyInSandbox:", stubs::ignore_object as usize),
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

fn transaction_number() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    format!("{seconds}{:05}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Returns a stable deterministic identifier for a product's original purchase.
fn original_number(identifier: &str) -> String {
    let hash = identifier.bytes().fold(FNV_OFFSET_BASIS, |hash, byte| {
        (hash ^ byte as u64).wrapping_mul(FNV_PRIME)
    });
    format!("1{:014}", hash % ORIGINAL_NUMBER_MODULUS)
}

fn payment_for(identifier: &str) -> Id {
    object_with("SKPayment", &[("productIdentifier", string::make(identifier))])
}

/// Creates a settled `SKPaymentTransaction` for `payment`'s product.
///
/// Purchased or restored transactions carry an original transaction and empty
/// receipt; failed ones carry the offline error, and `downloads` stays nil.
fn transaction(identifier: &str, state: isize, payment: Id) -> Id {
    let made = object_with("SKPaymentTransaction", &[("payment", payment)]);
    settle(made, identifier, state);
    made
}

/// Transitions a transaction to Purchased, Failed, or Restored.
fn settle(made: Id, identifier: &str, state: isize) {
    let now = extras::now_since_2001();
    let mut values = vec![
        ("transactionState", state as Id),
        ("transactionDate", extras::date(now)),
    ];
    if state == FAILED {
        values.push(("error", store_unavailable_error()));
    } else {
        let original = object_with(
            "SKPaymentTransaction",
            &[
                ("payment", payment_for(identifier)),
                ("transactionState", PURCHASED as Id),
                ("transactionIdentifier", string::make(&original_number(identifier))),
                ("transactionDate", extras::date(now)),
                ("transactionReceipt", data::make(&[])),
            ],
        );
        values.extend([
            ("transactionIdentifier", string::make(&transaction_number())),
            ("transactionReceipt", data::make(&[])),
            ("originalTransaction", original),
        ]);
    }
    for (name, value) in values {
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

/// Adds an observer once and schedules delivery of waiting transactions and restores.
extern "C" fn add_observer(this: Id, _: Sel, observer: Id) {
    if observer == 0 {
        return invalid_argument("Cannot add nil observer");
    }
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

/// Queues a payment, succeeding for owned products and failing offline for unowned ones.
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
    let state = if owned().contains(&identifier) {
        crate::log!("store: game buys {identifier}: owned, so it is handed over again");
        PURCHASED
    } else {
        crate::log!("store: game buys {identifier}: not owned, answered 'cannot connect'");
        FAILED
    };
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
    post(Work::Native(Box::new(move || settle(made, &identifier, state))));
    tell_later(this);
}

/// Restores every owned product and queues the restore-completed notification.
extern "C" fn restore(this: Id, _: Sel) {
    let owned = owned();
    crate::log!(
        "store: game restores purchases: {} owned ({})",
        owned.len(),
        owned.join(", ")
    );
    let made: Vec<Id> = owned
        .iter()
        .map(|identifier| transaction(identifier, RESTORED, payment_for(identifier)))
        .collect();
    with_queue(this, |queue_state| {
        queue_state.unfinished.extend(&made);
        queue_state.restore_pending = true;
    });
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
