//! Unit tests for the wordings of `.stringsdict` entries.
//!
//! Used by `cargo test`. Uses `super::plurals` with hand-made entries.
//!
//! Main parts, in order: the entry, the wording for each number, and the values a format takes.

use super::plurals::{argument_codes, choose, make_localized, Numbers};
use super::{get, make};
use crate::apple::core_data::collections;
use crate::apple_objects::runtime::Id;
use crate::loader::run;
use std::sync::Once;

fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
}

fn table(entries: &[(&str, Id)]) -> Id {
    let entries: Vec<(Id, Id)> = entries.iter().map(|&(key, value)| (make(key), value)).collect();
    collections::dictionary_from(&entries)
}

/// "%2$@ has %1$#@coins@", where a coin's wording names the player's bags as well.
fn coins() -> Id {
    let bags = table(&[
        ("NSStringFormatValueTypeKey", make("lu")),
        ("one", make("one bag")),
        ("other", make("%lu bags")),
    ]);
    let coins = table(&[
        ("NSStringFormatValueTypeKey", make("d")),
        ("zero", make("nothing")),
        ("one", make("%d coin")),
        ("few", make("%d monety")),
        ("other", make("%d coins in %3$#@bags@")),
    ]);
    table(&[
        ("NSStringLocalizedFormatKey", make("%2$@ has %1$#@coins@, 100%%")),
        ("coins", coins),
        ("bags", bags),
    ])
}

fn chosen(language: &str, coins_held: i32, bags: u64) -> String {
    let format = make_localized(coins(), language).expect("an entry with a text");
    let slots = [coins_held as u32 as u64, 0, bags];
    choose(format, &get(format), &Numbers::Slots(slots.as_ptr())).expect("an entry with wordings")
}

#[own_test]
fn wording_follows_each_number_and_language() {
    setup();
    assert_eq!(chosen("en", 0, 1), "%2$@ has nothing, 100%%");
    assert_eq!(chosen("en", 1, 1), "%2$@ has %1$d coin, 100%%");
    assert_eq!(chosen("en-GB", 3, 1), "%2$@ has %1$d coins in one bag, 100%%");
    assert_eq!(chosen("en", 7, 2), "%2$@ has %1$d coins in %3$lu bags, 100%%");
    assert_eq!(chosen("pl", 3, 1), "%2$@ has %1$d monety, 100%%");
}

#[own_test]
fn values_are_counted_through_every_wording() {
    setup();
    let format = make_localized(coins(), "en").expect("an entry with a text");
    assert_eq!(argument_codes(format), "%d%@%lu");
    assert_eq!(argument_codes(make("%s %d")), "%s %d");
}
