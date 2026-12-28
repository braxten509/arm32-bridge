//! The short calls of `CKDatabase`: one thing asked, one block told.
//!
//! The database is changed during the call, so calls made one after another see each other; the block
//! runs on another thread, as Apple's does.
//!
//! Used by games. Uses `requests`, `query`, `record` and `account`.
//!
//! Main parts, in order: `register`, answering, records and queries, zones and subscriptions.

use super::errors::{self, CloudError};
use super::requests::{self, Item};
use super::store::Place;
use super::{account, later, list, query, record};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) fn register() {
    methods(
        runtime::class_named("CKDatabase"),
        &[
            ("fetchRecordWithID:completionHandler:", fetch_record as usize),
            ("saveRecord:completionHandler:", save_record as usize),
            ("deleteRecordWithID:completionHandler:", delete_record as usize),
            ("performQuery:inZoneWithID:completionHandler:", perform_query as usize),
            ("fetchAllRecordZonesWithCompletionHandler:", fetch_all_zones as usize),
            ("fetchRecordZoneWithID:completionHandler:", fetch_zone as usize),
            ("saveRecordZone:completionHandler:", save_zone as usize),
            ("deleteRecordZoneWithID:completionHandler:", delete_zone as usize),
            (
                "fetchAllSubscriptionsWithCompletionHandler:",
                fetch_all_subscriptions as usize,
            ),
            (
                "fetchSubscriptionWithID:completionHandler:",
                fetch_subscription as usize,
            ),
            ("saveSubscription:completionHandler:", save_subscription as usize),
            (
                "deleteSubscriptionWithID:completionHandler:",
                delete_subscription as usize,
            ),
        ],
    );
}

fn tell(done: usize, value: Id, error: Id) {
    later(done, [value, error, 0], &[value, error]);
}

fn fail(done: usize, problem: &CloudError) {
    tell(done, 0, errors::object(Some(problem)));
}

/// Tells the block of the one item asked about.
fn one(done: usize, answers: Result<Vec<Item>, CloudError>) {
    match answers {
        Ok(answers) => match answers.first() {
            Some(item) => tell(done, item.value, item.error),
            None => fail(done, &errors::unknown_item()),
        },
        Err(problem) => fail(done, &problem),
    }
}

/// Tells the block of everything there is.
fn all(done: usize, answers: Result<Vec<Item>, CloudError>) {
    match answers {
        Ok(answers) => {
            let values: Vec<Id> = answers.iter().map(|item| item.value).collect();
            tell(done, list(&values), 0);
        }
        Err(problem) => fail(done, &problem),
    }
}

fn place(database: Id) -> Place {
    account::place_of(database)
}

extern "C" fn fetch_record(this: Id, _: Sel, id: Id, done: usize) {
    one(done, requests::fetch(&place(this), &[id], None));
}

extern "C" fn save_record(this: Id, _: Sel, saved: Id, done: usize) {
    let answers = requests::change(&place(this), &[saved], &[], super::database::IF_UNCHANGED, false);
    one(done, answers.map(|answers| answers.saved));
}

extern "C" fn delete_record(this: Id, _: Sel, id: Id, done: usize) {
    let answers = requests::change(&place(this), &[], &[id], super::database::IF_UNCHANGED, false);
    one(done, answers.map(|answers| answers.deleted));
}

extern "C" fn perform_query(this: Id, _: Sel, asked: Id, zone: Id, done: usize) {
    if let Some(problem) = errors::unusable() {
        return fail(done, &problem);
    }
    let place = place(this);
    // A short call has no cursor: it gives what one request can.
    match query::search(&place, asked, zone, 0, 0) {
        Ok(page) => {
            let records: Vec<Id> = page
                .records
                .iter()
                .map(|stored| record::from_stored(stored, Some(&place), None))
                .collect();
            tell(done, list(&records), 0);
        }
        Err(problem) => fail(done, &problem),
    }
}

extern "C" fn fetch_all_zones(this: Id, _: Sel, done: usize) {
    all(done, requests::fetch_zones(&place(this), None));
}

extern "C" fn fetch_zone(this: Id, _: Sel, id: Id, done: usize) {
    one(done, requests::fetch_zones(&place(this), Some(&[id])));
}

extern "C" fn save_zone(this: Id, _: Sel, zone: Id, done: usize) {
    one(done, requests::save_zones(&place(this), &[zone]));
}

extern "C" fn delete_zone(this: Id, _: Sel, id: Id, done: usize) {
    one(done, requests::delete_zones(&place(this), &[id]));
}

extern "C" fn fetch_all_subscriptions(this: Id, _: Sel, done: usize) {
    all(done, requests::fetch_subscriptions(&place(this), None));
}

extern "C" fn fetch_subscription(this: Id, _: Sel, id: Id, done: usize) {
    one(done, requests::fetch_subscriptions(&place(this), Some(&[id])));
}

extern "C" fn save_subscription(this: Id, _: Sel, subscription: Id, done: usize) {
    one(done, requests::save_subscriptions(&place(this), &[subscription]));
}

extern "C" fn delete_subscription(this: Id, _: Sel, id: Id, done: usize) {
    one(done, requests::delete_subscriptions(&place(this), &[id]));
}
