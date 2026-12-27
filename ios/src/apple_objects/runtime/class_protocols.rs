//! Which protocols Apple's built-in classes follow, as their public headers say.
//!
//! Used by `loading::conforms`, for `conformsToProtocol:` and for Swift, whose generic types ask
//! whether a built-in class can be copied or saved. Uses the table `class_protocols.tsv`, which
//! `tools/generate_ios_class_protocols.py` makes.
//!
//! Main parts, in order: the table, `built_in_follows` and `is_apple_protocol`.

use std::sync::OnceLock;

use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

const TABLE: &str = include_str!("class_protocols.tsv");

fn rows() -> &'static HashMap<&'static str, &'static str> {
    static ROWS: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    ROWS.get_or_init(|| {
        let rows = TABLE.lines().filter(|line| !line.starts_with('#'));
        rows.filter_map(|line| line.split_once('\t')).collect()
    })
}

/// Whether this is a protocol of Apple's: `objc_getProtocol` finds it also if the game never names it.
pub(super) fn is_apple_protocol(protocol: &str) -> bool {
    static NAMES: OnceLock<HashSet<&str>> = OnceLock::new();
    let names = NAMES.get_or_init(|| rows().values().flat_map(|names| names.split(' ')).collect());
    names.contains(protocol)
}

/// Whether the built-in class of this name says itself that it follows `protocol`.
pub(super) fn built_in_follows(class_name: &str, protocol: &str) -> bool {
    rows()
        .get(class_name)
        .is_some_and(|names| names.split(' ').any(|name| name == protocol))
}
