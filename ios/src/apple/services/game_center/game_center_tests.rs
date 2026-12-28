//! Unit tests for `game_center`: authenticateHandler retention and exported symbol constants.
//!
//! Used by `cargo test` via `super::game_center_tests`. Uses `super`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, `crate::apple::core_data::string`,
//! and `crate::loader::{run, symbols}`.
//!
//! Main parts, in order: symbol lookup helper, `the_authenticate_handler_is_kept_and_asked_again_on_return`,
//! and `error_domain_and_account_keys_are_exported_strings`.

use super::{ask_authenticate_handler_again, offline_error, COMMUNICATIONS_FAILURE};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::{run, symbols};

/// Reads an exported data symbol's object pointer.
fn constant(name: &str) -> Id {
    let (address, kind) = symbols::lookup(&format!("_{name}")).unwrap_or_else(|| panic!("{name} is not exported"));
    assert_eq!(kind, symbols::Kind::Data, "{name}");
    unsafe { *(address as *const Id) }
}

/// Verifies `authenticateHandler` is stored and re-invoked on foreground return.
#[own_test]
fn the_authenticate_handler_is_kept_and_asked_again_on_return() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(run::setup);
    extern "C" fn invoke(_block: usize, _view_controller: Id, _error: Id) {}
    let block: &'static BlockHeader = Box::leak(Box::new(BlockHeader {
        isa: 0,
        flags: 1 << 28,
        reserved: 0,
        invoke: invoke as usize,
        descriptor: std::ptr::null(),
    }));
    let handler = block as *const _ as usize;
    let player = runtime::send(runtime::class_named("GKLocalPlayer"), "localPlayer", &[]);
    runtime::send(player, "setAuthenticateHandler:", &[handler]);
    assert_eq!(runtime::send(player, "authenticateHandler", &[]), handler);
    assert!(ask_authenticate_handler_again(), "asked again on return");
}

/// Verifies `GKErrorDomain` and Accounts string constants are exported as expected.
#[own_test]
fn error_domain_and_account_keys_are_exported_strings() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(run::setup);
    let domain = constant("GKErrorDomain");
    assert_eq!(string::get(domain), "GKErrorDomain");
    assert_eq!(
        runtime::send(offline_error(), "domain", &[]),
        domain,
        "the error's domain is the constant itself"
    );
    assert_eq!(
        runtime::send(offline_error(), "code", &[]),
        COMMUNICATIONS_FAILURE as usize
    );
    for (name, value) in [
        ("ACFacebookAppIdKey", "ACFacebookAppIdKey"),
        ("ACFacebookPermissionsKey", "ACFacebookPermissionsKey"),
        ("ACFacebookAudienceKey", "ACFacebookAudienceKey"),
        ("ACFacebookAudienceEveryone", "everyone"),
        ("ACFacebookAudienceFriends", "friends"),
        ("ACFacebookAudienceOnlyMe", "me"),
    ] {
        assert_eq!(string::get(constant(name)), value, "{name}");
    }
}
