//! Unit tests for `extras`: immutable `NSSet` copying and RFC 3986 relative `NSURL` resolution.
//!
//! Used by `cargo test` via `super::extras_tests`. Uses `super::sets`,
//! `crate::apple_objects::runtime`, `crate::fw::{collections, string}`, and `crate::loader::run`.
//!
//! Main parts, in order: `adding_to_set_leaves_original_alone` and
//! `relative_links_resolve_against_their_base`.

use super::sets::{items, set_from};
use crate::apple::core_data::collections;
use crate::apple::core_data::string;
use crate::apple_objects::runtime;
use crate::loader::run;

/// Verifies `setByAdding...` returns a new set without altering the original.
#[own_test]
fn adding_to_set_leaves_original_alone() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(run::setup);
    let [first, second, third, fourth] = ["a", "b", "c", "d"].map(string::make);
    let original = set_from(&[first]);
    let more = [
        runtime::send(original, "setByAddingObject:", &[second]),
        runtime::send(original, "setByAddingObjectsFromSet:", &[set_from(&[third])]),
        runtime::send(
            original,
            "setByAddingObjectsFromArray:",
            &[collections::array_from(&[fourth])],
        ),
    ];
    assert_eq!(**items(original), [first], "the original changed");
    assert_eq!(more.map(|set| items(set).len()), [2, 2, 2]);
}

/// Verifies relative `NSURL` resolution against RFC 3986 reference examples.
#[own_test]
fn relative_links_resolve_against_their_base() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(run::setup);
    let class = runtime::class_named("NSURL");
    assert!(
        runtime::responds(class, "URLWithString:relativeToURL:"),
        "+[NSURL URLWithString:relativeToURL:] is missing"
    );
    let base = runtime::send(class, "URLWithString:", &[string::make("http://a/b/c/d;p?q")]);
    for (reference, expected) in [
        ("g", "http://a/b/c/g"),
        ("./g", "http://a/b/c/g"),
        ("g/", "http://a/b/c/g/"),
        ("/g", "http://a/g"),
        ("//g", "http://g"),
        ("?y", "http://a/b/c/d;p?y"),
        ("g?y", "http://a/b/c/g?y"),
        ("#s", "http://a/b/c/d;p?q#s"),
        ("g;x?y#s", "http://a/b/c/g;x?y#s"),
        ("", "http://a/b/c/d;p?q"),
        (".", "http://a/b/c/"),
        ("..", "http://a/b/"),
        ("../g", "http://a/b/g"),
        ("../../../g", "http://a/g"),
        ("https://other/x", "https://other/x"),
    ] {
        let link = runtime::send(class, "URLWithString:relativeToURL:", &[string::make(reference), base]);
        assert_eq!(
            string::get(runtime::send(link, "absoluteString", &[])),
            expected,
            "{reference:?}"
        );
    }
    // A server name with foreign letters travels in its ASCII form (RFC 3492).
    let foreign = runtime::send(class, "URLWithString:", &[string::make("https://m\u{fc}nchen.de/")]);
    let host = string::get(runtime::send(foreign, "host", &[]));
    assert_eq!(host, "xn--mnchen-3ya.de");
    let host_only = runtime::send(class, "URLWithString:", &[string::make("https://app.example.com")]);
    let link = runtime::send(
        runtime::alloc_instance(class),
        "initWithString:relativeToURL:",
        &[string::make("/session"), host_only],
    );
    assert_eq!(
        string::get(runtime::send(link, "absoluteString", &[])),
        "https://app.example.com/session"
    );
    let alone = runtime::send(class, "URLWithString:relativeToURL:", &[string::make("http://x/y"), 0]);
    assert_eq!(string::get(runtime::send(alone, "absoluteString", &[])), "http://x/y");
}
