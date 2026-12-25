//! Which protocols Apple's built-in classes follow, as their public headers say.
//!
//! Used by `loading::conforms`, for `conformsToProtocol:` and for Swift, whose generic types ask
//! whether a built-in class can be copied or saved. Uses the table `class_protocols.tsv`, which
//! `tools/generate_ios_class_protocols.py` makes.
//!
//! Main parts, in order: the table and `built_in_follows`.

use std::sync::OnceLock;

use rustc_hash::FxHashMap as HashMap;

const TABLE: &str = include_str!("class_protocols.tsv");

/// Whether the built-in class of this name says itself that it follows `protocol`.
pub(super) fn built_in_follows(class_name: &str, protocol: &str) -> bool {
    static ROWS: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    let rows = ROWS.get_or_init(|| {
        let rows = TABLE.lines().filter(|line| !line.starts_with('#'));
        rows.filter_map(|line| line.split_once('\t')).collect()
    });
    rows.get(class_name)
        .is_some_and(|names| names.split(' ').any(|name| name == protocol))
}
