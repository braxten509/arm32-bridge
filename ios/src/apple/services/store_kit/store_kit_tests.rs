//! Unit tests for StoreKit product requests, payment queue observers, restores, and purchases.
//!
//! Used by `cargo test` via `super::store_kit_tests`. Uses `super::{payments, storage}`,
//! `super::super::extras`, `crate::apple::shared::object`, `crate::apple_objects::runtime`,
//! `crate::fw::{collections, exception, runloop, string}`, and `crate::loader::run`.
//!
//! Main parts, in order: shared test observer state and `OWN_LOOP`, delegate callbacks and
//! fixture helpers, and five StoreKit behavior tests.

use std::cell::Cell;
use std::sync::{Mutex, MutexGuard, Once};

use super::super::extras;
use super::payments::with_queue;
use super::storage::{parse_owned, set_owned};
use crate::apple::core_data::collections;
use crate::apple::core_data::exception;
use crate::apple::core_data::run_loop;
use crate::apple::core_data::string;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::run;

/// What the test observer and delegate heard: `(listener, message, argument)`.
static HEARD: Mutex<Vec<(Id, &'static str, Id)>> = Mutex::new(Vec::new());
/// Serializes tests because they share the global owned-purchase list.
static OWNED_LIST_LOCK: Mutex<()> = Mutex::new(());
/// The states of the transactions each update brought, when it came.
static STATES: Mutex<Vec<(Id, Vec<usize>)>> = Mutex::new(Vec::new());

thread_local! {
    /// The run loop this test thread takes StoreKit's answers on (see `post`).
    pub(super) static OWN_LOOP: Cell<Option<&'static run_loop::Loop>> = const { Cell::new(None) };
}

extern "C" fn heard_updated(this: Id, _: Sel, _queue: Id, transactions: Id) {
    HEARD.lock().unwrap().push((this, "updated", transactions));
    let states = collections::array_items(transactions)
        .into_iter()
        .map(|transaction| runtime::send(transaction, "transactionState", &[]))
        .collect();
    STATES.lock().unwrap().push((this, states));
}

extern "C" fn heard_restore_finished(this: Id, _: Sel, _queue: Id) {
    HEARD.lock().unwrap().push((this, "restore finished", 0));
}

extern "C" fn heard_response(this: Id, _: Sel, _request: Id, response: Id) {
    HEARD.lock().unwrap().push((this, "response", response));
}

extern "C" fn heard_finish(this: Id, _: Sel, _request: Id) {
    HEARD.lock().unwrap().push((this, "finished", 0));
}

extern "C" fn heard_failure(this: Id, _: Sel, _request: Id, error: Id) {
    HEARD.lock().unwrap().push((this, "failed", error));
}

/// Finishes settled transactions immediately and unregisters itself as observer.
extern "C" fn rude_updated(this: Id, _: Sel, queue: Id, transactions: Id) {
    let done: Vec<Id> = collections::array_items(transactions)
        .into_iter()
        .filter(|&transaction| runtime::send(transaction, "transactionState", &[]) != 0)
        .collect();
    if done.is_empty() {
        return;
    }
    HEARD.lock().unwrap().push((this, "updated", transactions));
    for transaction in done {
        runtime::send(queue, "finishTransaction:", &[transaction]);
    }
    runtime::send(queue, "removeTransactionObserver:", &[this]);
}

/// Detaches itself as request delegate immediately upon receiving a response.
extern "C" fn rude_response(this: Id, _: Sel, request: Id, response: Id) {
    HEARD.lock().unwrap().push((this, "response", response));
    runtime::send(request, "setDelegate:", &[0]);
}

/// Sets up the layer, owns two products, and returns a fresh test listener.
fn start() -> (MutexGuard<'static, ()>, Id) {
    let guard = OWNED_LIST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        run::setup();
        let listener = define_class("StoreTestListener", "NSObject", 8);
        methods(
            listener,
            &[
                ("paymentQueue:updatedTransactions:", heard_updated as usize),
                (
                    "paymentQueueRestoreCompletedTransactionsFinished:",
                    heard_restore_finished as usize,
                ),
                ("productsRequest:didReceiveResponse:", heard_response as usize),
                ("requestDidFinish:", heard_finish as usize),
                ("request:didFailWithError:", heard_failure as usize),
            ],
        );
        let rude = define_class("StoreTestRude", "NSObject", 8);
        methods(
            rude,
            &[
                ("paymentQueue:updatedTransactions:", rude_updated as usize),
                (
                    "paymentQueueRestoreCompletedTransactionsFinished:",
                    heard_restore_finished as usize,
                ),
                ("productsRequest:didReceiveResponse:", rude_response as usize),
                ("requestDidFinish:", heard_finish as usize),
            ],
        );
    });
    OWN_LOOP.with(|loop_cell| loop_cell.set(Some(run_loop::this_threads_loop())));
    set_owned(parse_owned(
        "# bought on the old iPad\ncom.game.dlc1\n\n  com.game.dlc2  # map pack\n",
    ));
    (
        guard,
        runtime::alloc_instance(runtime::class_named("StoreTestListener")),
    )
}

/// Drains this thread's run loop and returns every event recorded for `who`.
fn heard_by(who: Id) -> Vec<(&'static str, Id)> {
    run_loop::run_this_threads_loop_briefly();
    HEARD
        .lock()
        .unwrap()
        .iter()
        .filter(|record| record.0 == who)
        .map(|record| (record.1, record.2))
        .collect()
}

fn strings(array: Id) -> Vec<String> {
    collections::array_items(array).into_iter().map(string::get).collect()
}

fn product_of(transaction: Id) -> String {
    string::get(runtime::send(
        runtime::send(transaction, "payment", &[]),
        "productIdentifier",
        &[],
    ))
}

#[test]
fn products_request_answers_owned_products_and_lists_the_rest() {
    let (_guard, delegate) = start();
    // As main-loop work: the queue's answers wait on the main loop in tests,
    // and other tests' runs of that loop must not deliver them between the steps.
    run_loop::as_main(|| {
        let asked = extras::set_from(&[string::make("com.game.dlc1"), string::make("com.game.coins")]);
        let request = runtime::send(
            runtime::alloc_instance(runtime::class_named("SKProductsRequest")),
            "initWithProductIdentifiers:",
            &[asked],
        );
        runtime::send(request, "setDelegate:", &[delegate]);
        runtime::send(request, "start", &[]);
        let heard = heard_by(delegate);
        assert_eq!(
            heard.iter().map(|record| record.0).collect::<Vec<_>>(),
            ["response", "finished"]
        );
        let response = heard[0].1;
        assert_eq!(
            strings(runtime::send(response, "invalidProductIdentifiers", &[])),
            ["com.game.coins"]
        );
        let products = collections::array_items(runtime::send(response, "products", &[]));
        assert_eq!(products.len(), 1);
        let product = products[0];
        assert_eq!(
            string::get(runtime::send(product, "productIdentifier", &[])),
            "com.game.dlc1"
        );
        assert_eq!(
            string::get(runtime::send(product, "localizedTitle", &[])),
            "com.game.dlc1"
        );
        let price = runtime::send(product, "price", &[]);
        assert!(collections::is_number(price) && collections::number_as_f64(price) == 0.0);
        assert_ne!(runtime::send(product, "priceLocale", &[]), 0);
        assert_eq!(runtime::send(product, "isDownloadable", &[]) & 0xFF, 0);

        // A delegate that lets go of the request while hearing the answer
        // isn't told it finished.
        let rude = runtime::alloc_instance(runtime::class_named("StoreTestRude"));
        let request = runtime::send(
            runtime::alloc_instance(runtime::class_named("SKProductsRequest")),
            "initWithProductIdentifiers:",
            &[asked],
        );
        runtime::send(request, "setDelegate:", &[rude]);
        runtime::send(request, "start", &[]);
        assert_eq!(
            heard_by(rude).iter().map(|record| record.0).collect::<Vec<_>>(),
            ["response"]
        );
    });
}

#[test]
fn observers_hear_each_transaction_once_while_they_listen() {
    let (_guard, listener) = start();
    run_loop::as_main(|| {
        let rude_class = runtime::class_named("StoreTestRude");
        let queue = runtime::alloc_instance(runtime::class_named("SKPaymentQueue"));
        let rude = runtime::alloc_instance(rude_class);
        runtime::send(queue, "addTransactionObserver:", &[listener]);
        runtime::send(queue, "addTransactionObserver:", &[rude]);
        let payment = runtime::send(
            runtime::class_named("SKPayment"),
            "paymentWithProductIdentifier:",
            &[string::make("com.game.dlc1")],
        );
        runtime::send(queue, "addPayment:", &[payment]);
        runtime::send(queue, "addTransactionObserver:", &[listener]);
        assert_eq!(
            heard_by(listener).iter().map(|record| record.0).collect::<Vec<_>>(),
            ["updated", "updated"]
        );
        assert_eq!(
            heard_by(rude).iter().map(|record| record.0).collect::<Vec<_>>(),
            ["updated"]
        );
        let late = runtime::alloc_instance(runtime::class_named("StoreTestListener"));
        runtime::send(queue, "addTransactionObserver:", &[late]);
        let payment = runtime::send(
            runtime::class_named("SKPayment"),
            "paymentWithProductIdentifier:",
            &[string::make("com.game.dlc2")],
        );
        runtime::send(queue, "addPayment:", &[payment]);
        let rude = runtime::alloc_instance(rude_class);
        runtime::send(queue, "addTransactionObserver:", &[rude]);
        // Order now: listener, late, rude, after. Rude finishes it once the
        // two before it heard it; the one after it is too late for the end
        // (it heard it still being bought when it joined).
        let after = runtime::alloc_instance(runtime::class_named("StoreTestListener"));
        runtime::send(queue, "addTransactionObserver:", &[after]);
        assert_eq!(heard_by(late).len(), 2, "Purchasing, then Purchased");
        heard_by(after);
        let after_states: Vec<Vec<usize>> = STATES
            .lock()
            .unwrap()
            .iter()
            .filter(|entry| entry.0 == after)
            .map(|entry| entry.1.clone())
            .collect();
        assert_eq!(after_states, [vec![0]], "finished before its turn");
        assert!(collections::array_items(runtime::send(queue, "transactions", &[])).is_empty());
        assert!(
            with_queue(queue, |queue_state| queue_state.told.is_empty()),
            "nothing told is kept once finished"
        );

        // One that leaves while hearing a restore doesn't hear it finish;
        // the observer that comes next does.
        let queue = runtime::alloc_instance(runtime::class_named("SKPaymentQueue"));
        let rude = runtime::alloc_instance(rude_class);
        runtime::send(queue, "addTransactionObserver:", &[rude]);
        runtime::send(queue, "restoreCompletedTransactions", &[]);
        assert_eq!(
            heard_by(rude).iter().map(|record| record.0).collect::<Vec<_>>(),
            ["updated"]
        );
        let next = runtime::alloc_instance(runtime::class_named("StoreTestListener"));
        runtime::send(queue, "addTransactionObserver:", &[next]);
        assert_eq!(
            heard_by(next).iter().map(|record| record.0).collect::<Vec<_>>(),
            ["restore finished"]
        );

        // A restore nobody heard goes to the first observer that comes.
        let queue = runtime::alloc_instance(runtime::class_named("SKPaymentQueue"));
        runtime::send(queue, "restoreCompletedTransactions", &[]);
        run_loop::run_this_threads_loop_briefly();
        let late = runtime::alloc_instance(runtime::class_named("StoreTestListener"));
        runtime::send(queue, "addTransactionObserver:", &[late]);
        let heard = heard_by(late);
        assert_eq!(
            heard.iter().map(|record| record.0).collect::<Vec<_>>(),
            ["updated", "restore finished"]
        );
        assert_eq!(collections::array_items(heard[0].1).len(), 2);
    });
}

/// Verifies observers hear `Purchasing` inside `addPayment:`, then final state later.
#[test]
fn observers_hear_purchasing_inside_add_payment_then_the_end() {
    let (_guard, observer) = start();
    run_loop::as_main(|| {
        let queue = runtime::alloc_instance(runtime::class_named("SKPaymentQueue"));
        runtime::send(queue, "addTransactionObserver:", &[observer]);
        run_loop::run_this_threads_loop_briefly();
        let payment = runtime::send(
            runtime::class_named("SKPayment"),
            "paymentWithProductIdentifier:",
            &[string::make("com.game.dlc1")],
        );
        runtime::send(queue, "addPayment:", &[payment]);
        let states = || {
            STATES
                .lock()
                .unwrap()
                .iter()
                .filter(|entry| entry.0 == observer)
                .map(|entry| entry.1.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(states(), [vec![0]], "Purchasing, before addPayment: returned");
        let heard = heard_by(observer);
        assert_eq!(states(), [vec![0], vec![1]]);
        assert_eq!(
            collections::array_items(heard[0].1),
            collections::array_items(heard[1].1),
            "the same transaction"
        );
        // Finishing a transaction still being bought raises, as on iOS.
        let payment = runtime::send(
            runtime::class_named("SKPayment"),
            "paymentWithProductIdentifier:",
            &[string::make("com.game.dlc2")],
        );
        runtime::send(queue, "addPayment:", &[payment]);
        let buying = *collections::array_items(runtime::send(queue, "transactions", &[]))
            .last()
            .unwrap();
        assert_eq!(runtime::send(buying, "transactionState", &[]), 0);
        let raised = |work: &dyn Fn()| {
            exception::catching(work)
                .1
                .map(|caught| string::get(runtime::send(caught, "name", &[])))
        };
        assert_eq!(
            raised(&|| {
                runtime::send(queue, "finishTransaction:", &[buying]);
            })
            .as_deref(),
            Some("NSInvalidArgumentException")
        );
        // Nil payments and observers, no product, no quantity: raised too.
        assert_eq!(
            raised(&|| {
                runtime::send(queue, "addPayment:", &[0]);
            })
            .as_deref(),
            Some("NSInvalidArgumentException")
        );
        assert_eq!(
            raised(&|| {
                runtime::send(queue, "addTransactionObserver:", &[0]);
            })
            .as_deref(),
            Some("NSInvalidArgumentException")
        );
        assert_eq!(
            raised(&|| {
                runtime::send(queue, "removeTransactionObserver:", &[0]);
            })
            .as_deref(),
            Some("NSInvalidArgumentException")
        );
        let nameless = runtime::send(
            runtime::alloc_instance(runtime::class_named("SKMutablePayment")),
            "init",
            &[],
        );
        assert_eq!(
            raised(&|| {
                runtime::send(queue, "addPayment:", &[nameless]);
            })
            .as_deref(),
            Some("NSInvalidArgumentException")
        );
        let none = runtime::send(
            runtime::alloc_instance(runtime::class_named("SKMutablePayment")),
            "init",
            &[],
        );
        runtime::send(none, "setProductIdentifier:", &[string::make("com.game.dlc1")]);
        runtime::send(none, "setQuantity:", &[0]);
        assert_eq!(
            raised(&|| {
                runtime::send(queue, "addPayment:", &[none]);
            })
            .as_deref(),
            Some("NSInvalidArgumentException")
        );
        run_loop::run_this_threads_loop_briefly();
    });
}

#[test]
fn restore_brings_back_every_owned_product() {
    let (_guard, observer) = start();
    run_loop::as_main(|| {
        let queue = runtime::alloc_instance(runtime::class_named("SKPaymentQueue"));
        runtime::send(queue, "addTransactionObserver:", &[observer]);
        assert_ne!(
            runtime::send(runtime::class_named("SKPaymentQueue"), "canMakePayments", &[]) & 0xFF,
            0
        );
        runtime::send(queue, "restoreCompletedTransactions", &[]);
        let heard = heard_by(observer);
        assert_eq!(
            heard.iter().map(|record| record.0).collect::<Vec<_>>(),
            ["updated", "restore finished"]
        );
        let transactions = collections::array_items(heard[0].1);
        assert_eq!(
            transactions
                .iter()
                .map(|&transaction| product_of(transaction))
                .collect::<Vec<_>>(),
            ["com.game.dlc1", "com.game.dlc2"]
        );
        for &transaction in &transactions {
            assert_eq!(runtime::send(transaction, "transactionState", &[]), 3, "restored");
            assert!(!string::get(runtime::send(transaction, "transactionIdentifier", &[])).is_empty());
            assert_ne!(runtime::send(transaction, "transactionDate", &[]), 0);
            let original = runtime::send(transaction, "originalTransaction", &[]);
            assert_eq!(product_of(original), product_of(transaction));
            let receipt = runtime::send(transaction, "transactionReceipt", &[]);
            assert_eq!(
                string::get(runtime::send(receipt, "base64EncodedStringWithOptions:", &[0])),
                ""
            );
        }
        // Unfinished until the game finishes them.
        assert_eq!(
            collections::array_items(runtime::send(queue, "transactions", &[])).len(),
            2
        );
        runtime::send(queue, "finishTransaction:", &[transactions[0]]);
        assert_eq!(
            collections::array_items(runtime::send(queue, "transactions", &[])),
            [transactions[1]]
        );
    });
}

#[test]
fn only_owned_products_can_be_bought_again() {
    let (_guard, observer) = start();
    run_loop::as_main(|| {
        let gone = runtime::alloc_instance(runtime::class_named("StoreTestListener"));
        let queue = runtime::alloc_instance(runtime::class_named("SKPaymentQueue"));
        runtime::send(queue, "addTransactionObserver:", &[observer]);
        runtime::send(queue, "addTransactionObserver:", &[gone]);
        runtime::send(queue, "removeTransactionObserver:", &[gone]);
        let coins = runtime::send(
            runtime::class_named("SKPayment"),
            "paymentWithProductIdentifier:",
            &[string::make("com.game.coins")],
        );
        runtime::send(queue, "addPayment:", &[coins]);
        // A mutable payment changed after it was added still buys what it named then.
        let changed = runtime::send(
            runtime::alloc_instance(runtime::class_named("SKMutablePayment")),
            "init",
            &[],
        );
        runtime::send(changed, "setProductIdentifier:", &[string::make("com.game.dlc2")]);
        runtime::send(queue, "addPayment:", &[changed]);
        runtime::send(changed, "setProductIdentifier:", &[string::make("com.game.coins")]);
        let heard = heard_by(observer);
        assert!(heard.iter().all(|record| record.0 == "updated"));
        // Each as Purchasing first, then how it ended (the same transaction).
        let mut told: Vec<Id> = heard
            .iter()
            .flat_map(|record| collections::array_items(record.1))
            .collect();
        assert_eq!(told.len(), 4);
        told.truncate(2);
        let coins = told[0];
        assert_eq!(
            (
                product_of(coins).as_str(),
                runtime::send(coins, "transactionState", &[])
            ),
            ("com.game.coins", 2),
            "failed"
        );
        let error = runtime::send(coins, "error", &[]);
        assert_eq!(string::get(runtime::send(error, "domain", &[])), "SKErrorDomain");
        let map = told[1];
        assert_eq!(
            (product_of(map).as_str(), runtime::send(map, "transactionState", &[])),
            ("com.game.dlc2", 1),
            "purchased"
        );
        // No hosted content: nil, as Apple answers.
        assert_eq!(runtime::send(map, "downloads", &[]), 0);
        assert!(heard_by(gone).is_empty(), "a removed observer hears nothing");
        assert_eq!(runtime::send(error, "code", &[]), 0, "SKErrorUnknown");
        // Owning nothing: payments are still allowed, as on a phone without
        // restrictions; a buy then fails as when the store can't be reached.
        set_owned(parse_owned("# nothing yet\n"));
        assert_ne!(
            runtime::send(runtime::class_named("SKPaymentQueue"), "canMakePayments", &[]) & 0xFF,
            0
        );
        runtime::send(
            queue,
            "addPayment:",
            &[runtime::send(
                runtime::class_named("SKPayment"),
                "paymentWithProductIdentifier:",
                &[string::make("com.game.dlc1")],
            )],
        );
        let last = heard_by(observer)
            .iter()
            .flat_map(|record| collections::array_items(record.1))
            .last()
            .unwrap();
        assert_eq!(runtime::send(last, "transactionState", &[]), 2, "failed");
        assert_eq!(
            string::get(runtime::send(runtime::send(last, "error", &[]), "domain", &[])),
            "SKErrorDomain"
        );
    });
}
