//! Which protocols Apple's built-in classes follow, as their public headers say.
//!
//! Used by `loading::conforms`, for `conformsToProtocol:` and for Swift, whose generic types ask
//! whether a built-in class can be copied or saved. Uses the table `class_protocols.tsv`, which
//! `tools/generate_ios_class_protocols.py` makes, and `handed_out_protocols.tsv` for the classes behind objects
//! that the headers only name by protocol.
//!
//! Main parts, in order: the table, `built_in_follows` and `is_apple_protocol`.

use std::sync::OnceLock;

use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

const TABLES: [&str; 2] = [
    include_str!("class_protocols.tsv"),
    include_str!("handed_out_protocols.tsv"),
];

/// The protocols of each class; a class may stand in both tables.
fn rows() -> &'static HashMap<&'static str, Vec<&'static str>> {
    static ROWS: OnceLock<HashMap<&str, Vec<&str>>> = OnceLock::new();
    ROWS.get_or_init(|| {
        let mut rows: HashMap<&str, Vec<&str>> = HashMap::default();
        for line in TABLES.iter().flat_map(|table| table.lines()) {
            if let Some((class, protocols)) = line.split_once('\t').filter(|_| !line.starts_with('#')) {
                rows.entry(class).or_default().extend(protocols.split(' '));
            }
        }
        rows
    })
}

/// Whether this is a protocol of Apple's: `objc_getProtocol` finds it also if the game never names it.
pub(super) fn is_apple_protocol(protocol: &str) -> bool {
    static NAMES: OnceLock<HashSet<&str>> = OnceLock::new();
    let names = NAMES.get_or_init(|| rows().values().flatten().copied().collect());
    names.contains(protocol)
}

/// Whether the built-in class of this name says itself that it follows `protocol`.
pub(super) fn built_in_follows(class_name: &str, protocol: &str) -> bool {
    rows().get(class_name).is_some_and(|names| names.contains(&protocol))
}
