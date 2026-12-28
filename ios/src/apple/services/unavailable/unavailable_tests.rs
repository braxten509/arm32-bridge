//! Unit tests for unavailable services: Accounts access denial, AdSupport UUID, and Twitter.
//!
//! Used by `cargo test` via `super::unavailable_tests`. Uses `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, `crate::fw::{collections, string}`, and `crate::loader::run`.
//!
//! Main parts, in order: test completion-block wrapper and `services_give_apples_answers_for_none`.

use std::sync::{Mutex, Once};

use crate::apple::core_data::collections;
use crate::apple::core_data::string;
use crate::apple::shared::test_gate::Gate;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::run;

#[repr(C)]
struct Block {
    header: BlockHeader,
    heard: Mutex<Option<(bool, Id)>>,
    called: Gate,
}

extern "C" fn heard(block: usize, granted: bool, error: Id) {
    let block = unsafe { &*(block as *const Block) };
    *block.heard.lock().unwrap() = Some((granted, error));
    block.called.open();
}

/// Verifies unavailable Accounts, AdSupport, and Twitter APIs return Apple's standard answers.
#[own_test]
fn services_give_apples_answers_for_none() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let store = runtime::send(
        runtime::send(runtime::class_named("ACAccountStore"), "alloc", &[]),
        "init",
        &[],
    );
    let twitter = runtime::send(
        store,
        "accountTypeWithAccountTypeIdentifier:",
        &[string::make("com.apple.twitter")],
    );
    assert_ne!(twitter, 0);
    assert_eq!(
        string::get(runtime::send(twitter, "identifier", &[])),
        "com.apple.twitter"
    );
    assert_eq!(runtime::send(twitter, "accessGranted", &[]) & 0xFF, 0);
    let accounts = runtime::send(store, "accountsWithAccountType:", &[twitter]);
    assert!(collections::is_array(accounts) && collections::array_items(accounts).is_empty());
    let descriptor: [usize; 4] = [0, std::mem::size_of::<Block>(), 0, 0];
    let block = Block {
        header: BlockHeader {
            isa: 0,
            flags: 1 << 28,
            reserved: 0,
            invoke: heard as usize,
            descriptor: &descriptor,
        },
        heard: Mutex::new(None),
        called: Gate::new(),
    };
    runtime::send(
        store,
        "requestAccessToAccountsWithType:options:completion:",
        &[twitter, 0, &block as *const Block as usize],
    );
    // Hangs here if the completion handler is never called.
    block.called.wait();
    let (granted, error) = block.heard.lock().unwrap().expect("what the handler was told");
    assert!(!granted);
    assert_eq!(string::get(runtime::send(error, "domain", &[])), "com.apple.accounts");
    assert_eq!(runtime::send(error, "code", &[]), 6, "ACErrorAccountNotFound");

    let ads = runtime::send(runtime::class_named("ASIdentifierManager"), "sharedManager", &[]);
    assert_eq!(runtime::send(ads, "isAdvertisingTrackingEnabled", &[]) & 0xFF, 0);
    let identifier = runtime::send(runtime::send(ads, "advertisingIdentifier", &[]), "UUIDString", &[]);
    assert_eq!(string::get(identifier), "00000000-0000-0000-0000-000000000000");
    assert_eq!(
        runtime::send(
            runtime::class_named("TWTweetComposeViewController"),
            "canSendTweet",
            &[]
        ) & 0xFF,
        0
    );
}
