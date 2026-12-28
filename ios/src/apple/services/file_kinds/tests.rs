//! Checks for the list of kinds of file.
//!
//! Used by `cargo test`.
//! Uses the parent module.
//! Main parts, in order: `every_parent_in_the_list_is_there`, `made_up_names_hold_their_tag_and_parent`.

use super::*;

#[own_test]
fn every_parent_in_the_list_is_there() {
    for kind in kinds_of_phone() {
        for parent in &kind.parents {
            let is_there = kinds_of_phone().any(|other| other.identifier == *parent);
            assert!(is_there, "{} is under the unknown {parent}", kind.identifier);
        }
    }
}

#[own_test]
fn made_up_names_hold_their_tag_and_parent() {
    let name = made_up::identifier(ENDING_CLASS, "a:b=c,d\\é", Some("my.own.kind"));
    assert_eq!(
        made_up::tag_of(&name),
        Some((ENDING_CLASS.to_string(), "a:b=c,d\\é".to_string()))
    );
    assert_eq!(made_up::parent_of(&name).as_deref(), Some("my.own.kind"));
    // The names a phone gives for these.
    assert_eq!(made_up::identifier(ENDING_CLASS, "zzz", None), "dyn.age81y8x4");
    let under_data = made_up::identifier(ENDING_CLASS, "zzz", Some("public.data"));
    assert_eq!(under_data, "dyn.ah62d4rv4ge81y8x4");
}
