//! Accounts framework (`ACAccountStore`, `ACAccountType`, `ACAccount`) stand-ins.
//!
//! Used by `super::register`. Reports no configured accounts and answers access requests
//! asynchronously with `(NO, ACErrorAccountNotFound)` on a background dispatch queue.
//!
//! Uses `super::get_id`, `super::super::extras`, `crate::apple::media::media`,
//! `crate::apple::shared::{object, properties, stubs}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, and `crate::fw::{collections, string}`.
//!
//! Main parts, in order: error constants, `register`, `define_property!` account accessors,
//! and `ACAccountStore` / `ACAccountType` / `ACAccount` Objective-C methods.

use super::super::extras;
use super::get_id;
use crate::apple::core_data::collections;
use crate::apple::core_data::string;
use crate::apple::media::media;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_set, property_set_held};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;
use crate::loader::symbols::{leak, Registry};

/// `ACErrorAccountNotFound`: reported when no account of the requested type exists.
const ACCOUNT_NOT_FOUND: isize = 6;
const ACCOUNTS_ERROR_DOMAIN: &str = "com.apple.accounts";
const ACCOUNT_CONSTANTS: &[(&str, &str)] = &[
    (
        "ACAccountStoreDidChangeNotification",
        "ACAccountStoreDidChangeNotification",
    ),
    ("ACAccountTypeIdentifierSinaWeibo", "com.apple.sinaweibo"),
    ("ACErrorDomain", ACCOUNTS_ERROR_DOMAIN),
];

/// Registers Accounts string constants and `ACAccountStore`, `ACAccountType`, and `ACAccount`.
pub(super) fn register(registry: &mut Registry) {
    for (name, value) in ACCOUNT_CONSTANTS {
        registry.data(name, leak(string::make(value)));
    }
    let store = define_class("ACAccountStore", "NSObject", 8);
    methods(
        store,
        &[
            (
                "accountTypeWithAccountTypeIdentifier:",
                account_type_for_identifier as usize,
            ),
            ("accountsWithAccountType:", no_accounts as usize),
            ("accounts", all_accounts as usize),
            ("accountWithIdentifier:", nil_with_id as usize),
            (
                "requestAccessToAccountsWithType:options:completion:",
                request_access_with_options as usize,
            ),
            (
                "requestAccessToAccountsWithType:withCompletionHandler:",
                request_access as usize,
            ),
        ],
    );

    let account_kind = define_class("ACAccountType", "NSObject", 8);
    methods(
        account_kind,
        &[
            ("identifier", get_identifier as usize),
            ("accessGranted", stubs::return_false as usize),
            ("accountTypeDescription", get_identifier as usize),
        ],
    );

    let account = define_class("ACAccount", "NSObject", 8);
    methods(
        account,
        &[
            ("initWithAccountType:", account_init_with_type as usize),
            ("accountType", account_type as usize),
            ("setAccountType:", stubs::ignore_object as usize),
            ("credential", account_credential as usize),
            ("setCredential:", account_set_credential as usize),
            ("username", account_username as usize),
            ("setUsername:", account_set_username as usize),
            ("identifier", get_identifier as usize),
        ],
    );
}

define_property!(account_credential, account_set_credential, "credential", assign, 0);
define_property!(account_username, account_set_username, "username", assign, 0);

extern "C" fn account_type_for_identifier(_this: Id, _: Sel, identifier: Id) -> Id {
    let kind = runtime::alloc_instance(runtime::class_named("ACAccountType"));
    property_set(kind, "identifier", string::make(&string::get(identifier)) as u64);
    kind
}

extern "C" fn no_accounts(_this: Id, _: Sel, _kind: Id) -> Id {
    collections::array_from(&[])
}

extern "C" fn all_accounts(_this: Id, _: Sel) -> Id {
    collections::array_from(&[])
}

extern "C" fn nil_with_id(_this: Id, _: Sel, _value: Id) -> Id {
    0
}

/// Dispatches `(NO, ACErrorAccountNotFound)` to the completion block on a global queue.
fn answer_no_access(handler: usize) {
    if handler == 0 {
        return;
    }
    crate::log!("accounts: access asked for; no accounts here, answering 'not found'");
    let handler = mach::block_copy(handler as *mut _) as usize;
    let call = media::make_callback(handler, |handler| {
        let error = extras::error_autoreleased(
            ACCOUNTS_ERROR_DOMAIN,
            ACCOUNT_NOT_FOUND,
            "The operation couldn’t be completed. (com.apple.accounts error 6.)",
        );
        let header = handler as *const mach::BlockHeader;
        let invoke: extern "C" fn(usize, bool, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(handler, false, error);
        mach::block_release(handler as *mut _);
    });
    mach::dispatch_async(mach::dispatch_get_global_queue(0, 0), call);
}

extern "C" fn request_access_with_options(_this: Id, _: Sel, _kind: Id, _options: Id, handler: usize) {
    answer_no_access(handler);
}

extern "C" fn request_access(_this: Id, _: Sel, _kind: Id, handler: usize) {
    answer_no_access(handler);
}

extern "C" fn get_identifier(this: Id, _: Sel) -> Id {
    get_id(this, "identifier")
}

extern "C" fn account_init_with_type(this: Id, _: Sel, kind: Id) -> Id {
    property_set_held(this, "accountType", kind);
    this
}

extern "C" fn account_type(this: Id, _: Sel) -> Id {
    get_id(this, "accountType")
}
