//! Detection in what was copied: the pasteboard's patterns, their values, and the `DDMatch` classes.
//!
//! Used by `super::register`. Uses `core_data::{collections, regex, string}`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, what one item holds, the matches, and the pasteboard's methods.

pub use crate::apple::core_data::regex::detector::{find_in, Item, ADDRESS, DATE, LINK, PHONE, TRANSIT};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const PREFIX: &str = "com.apple.uikit.pasteboard-detection-pattern.";

const CLASSES: &[Described] = &[
    Described {
        name: "DDMatch",
        properties: &[("matchedString", Copied)],
        ..BARE
    },
    Described {
        name: "DDMatchLink",
        parent: "DDMatch",
        properties: &[("URL", Strong)],
        ..BARE
    },
    Described {
        name: "DDMatchPhoneNumber",
        parent: "DDMatch",
        properties: &[("phoneNumber", Copied), ("phoneNumberLabel", Copied)],
        ..BARE
    },
    Described {
        name: "DDMatchEmailAddress",
        parent: "DDMatch",
        properties: &[("emailAddress", Copied), ("label", Copied)],
        ..BARE
    },
    Described {
        name: "DDMatchPostalAddress",
        parent: "DDMatch",
        properties: &[
            ("street", Copied),
            ("city", Copied),
            ("state", Copied),
            ("postalCode", Copied),
            ("country", Copied),
        ],
        ..BARE
    },
    Described {
        name: "DDMatchCalendarEvent",
        parent: "DDMatch",
        properties: &[
            ("allDay", Flag(false)),
            ("startDate", Strong),
            ("startTimeZone", Strong),
            ("endDate", Strong),
            ("endTimeZone", Strong),
        ],
        ..BARE
    },
    Described {
        name: "DDMatchShipmentTrackingNumber",
        parent: "DDMatch",
        properties: &[("carrier", Copied), ("trackingNumber", Copied)],
        ..BARE
    },
    Described {
        name: "DDMatchFlightNumber",
        parent: "DDMatch",
        properties: &[("airline", Copied), ("flightNumber", Copied)],
        ..BARE
    },
    Described {
        name: "DDMatchMoneyAmount",
        parent: "DDMatch",
        properties: &[("currency", Copied), ("amount", Real(0.0))],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    methods(
        runtime::class_named("UIPasteboard"),
        &[
            ("detectPatternsForPatterns:completionHandler:", patterns as usize),
            (
                "detectPatternsForPatterns:inItemSet:completionHandler:",
                patterns_in_set as usize,
            ),
            ("detectValuesForPatterns:completionHandler:", values as usize),
            (
                "detectValuesForPatterns:inItemSet:completionHandler:",
                values_in_set as usize,
            ),
            ("_detectedMatchesForPattern:itemIndex:", matches_of_item as usize),
        ],
    );
}

// ----- What one item holds -----

/// The text of an item: its string, or the address of its link.
fn text_of(item: Id) -> String {
    let value = |kind: &str| collections::dictionary_named(item, kind);
    let found = [
        value("public.utf8-plain-text"),
        value("public.text"),
        value("public.url"),
    ]
    .into_iter()
    .find(|&found| found != 0);
    match found {
        Some(text) if string::is_string(text) => string::get(text),
        Some(url) if runtime::responds(url, "absoluteString") => string::get(runtime::send(url, "absoluteString", &[])),
        _ => String::new(),
    }
}

/// An owned match object of a class, with its texts.
fn made(class: &str, matched: &str, parts: &[(&'static str, &str)]) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(class));
    for &(name, text) in [("matchedString", matched)].iter().chain(parts) {
        let text = string::make(text);
        property_set_object(object, name, text);
        counted::release(text);
    }
    object
}

fn date_at(seconds: f64) -> Id {
    let class = runtime::class_named("NSDate");
    let selector = runtime::sel("dateWithTimeIntervalSince1970:");
    runtime::imp_for(class, selector).map_or(0, |found| {
        // `+dateWithTimeIntervalSince1970:` takes a number and answers a date.
        let make: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(found) };
        make(class, selector, seconds)
    })
}

/// The detector's matches of one kind in a text, each with its words.
fn detected(text: &str, kinds: u64) -> Vec<(String, Item)> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let whole = string::Range {
        location: 0,
        length: units.len(),
    };
    find_in(&units, kinds, whole)
        .into_iter()
        .map(|(place, item)| {
            let words = &units[place.location..place.location + place.length];
            (String::from_utf16_lossy(words), item)
        })
        .collect()
}

/// The matches of a `dd.` pattern, owned.
fn matches_in(text: &str, pattern: &str) -> Vec<Id> {
    match pattern {
        "dd.link" | "dd.email" => detected(text, LINK)
            .into_iter()
            .filter_map(|(words, item)| {
                let Item::Link(address) = item else {
                    return None;
                };
                let mail = address.strip_prefix("mailto:");
                match (pattern, mail) {
                    ("dd.email", Some(mail)) => Some(made("DDMatchEmailAddress", &words, &[("emailAddress", mail)])),
                    ("dd.link", None) => {
                        let object = made("DDMatchLink", &words, &[]);
                        let class = runtime::class_named("NSURL");
                        let url = runtime::send(class, "URLWithString:", &[string::hand_out(&address)]);
                        property_set_object(object, "URL", url);
                        Some(object)
                    }
                    _ => None,
                }
            })
            .collect(),
        "dd.phone" => detected(text, PHONE)
            .into_iter()
            .map(|(words, _)| made("DDMatchPhoneNumber", &words, &[("phoneNumber", &words)]))
            .collect(),
        "dd.address" => detected(text, ADDRESS)
            .into_iter()
            .filter_map(|(words, item)| {
                let Item::Address(found) = item else {
                    return None;
                };
                let part = |key: &str| {
                    let found = found.iter().find(|(name, _)| name.eq_ignore_ascii_case(key));
                    found.map_or("", |(_, text)| text.as_str())
                };
                let parts = [
                    ("street", part("Street")),
                    ("city", part("City")),
                    ("state", part("State")),
                    ("postalCode", part("ZIP")),
                    ("country", part("Country")),
                ];
                Some(made("DDMatchPostalAddress", &words, &parts))
            })
            .collect(),
        "dd.event" => detected(text, DATE)
            .into_iter()
            .filter_map(|(words, item)| {
                let Item::Date(start, lasting) = item else {
                    return None;
                };
                let object = made("DDMatchCalendarEvent", &words, &[]);
                property_set_object(object, "startDate", date_at(start));
                property_set_object(object, "endDate", date_at(start + lasting));
                property_set(object, "allDay", u64::from(lasting >= 86_400.0));
                Some(object)
            })
            .collect(),
        "dd.flight" => detected(text, TRANSIT)
            .into_iter()
            .filter_map(|(words, item)| {
                let Item::Transit(found) = item else {
                    return None;
                };
                let number = found.iter().find(|(name, _)| *name == "Flight");
                let number = number.map_or("", |(_, text)| text.as_str());
                // The airline's code is the two characters the flight starts with.
                let airline: String = words.chars().take(2).collect();
                let parts = [("airline", airline.as_str()), ("flightNumber", number)];
                Some(made("DDMatchFlightNumber", &words, &parts))
            })
            .collect(),
        "dd.shipment" => shipments(text),
        "dd.money" => amounts(text),
        _ => Vec::new(),
    }
}

/// Tracking numbers of the shapes carriers print: UPS's "1Z" codes and the postal service's long ones.
fn shipments(text: &str) -> Vec<Id> {
    text.split(|letter: char| !letter.is_ascii_alphanumeric())
        .filter_map(|word| {
            let digits = |from: usize| word[from..].chars().all(|letter| letter.is_ascii_digit());
            let carrier = if word.len() == 18 && word.starts_with("1Z") {
                "UPS"
            } else if (20..=22).contains(&word.len()) && word.starts_with('9') && digits(0) {
                "USPS"
            } else {
                return None;
            };
            let parts = [("carrier", carrier), ("trackingNumber", word)];
            Some(made("DDMatchShipmentTrackingNumber", word, &parts))
        })
        .collect()
}

const CURRENCIES: [(&str, &str); 12] = [
    ("$", "USD"),
    ("\u{20AC}", "EUR"),
    ("\u{A3}", "GBP"),
    ("\u{A5}", "JPY"),
    ("USD", "USD"),
    ("EUR", "EUR"),
    ("GBP", "GBP"),
    ("JPY", "JPY"),
    ("CHF", "CHF"),
    ("CAD", "CAD"),
    ("AUD", "AUD"),
    ("CNY", "CNY"),
];

/// A number right after or before a currency's sign or code.
fn amounts(text: &str) -> Vec<Id> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let number = |word: &str| {
        let word = word.trim_end_matches(['.', ',', ';', ':', '!', '?', ')']);
        let starts = word.chars().next().is_some_and(|letter| letter.is_ascii_digit());
        starts.then(|| word.replace(',', "").parse::<f64>().ok()).flatten()
    };
    let mut found = Vec::new();
    for (place, &word) in words.iter().enumerate() {
        let next = words.get(place + 1).copied().unwrap_or("");
        for (sign, code) in CURRENCIES {
            let (amount, matched) = if let Some(rest) = word.strip_prefix(sign) {
                match number(rest) {
                    Some(amount) => (amount, word.to_string()),
                    None => match number(next).filter(|_| rest.is_empty()) {
                        Some(amount) => (amount, format!("{word} {next}")),
                        None => continue,
                    },
                }
            } else if let Some(amount) = word.strip_suffix(sign).and_then(number) {
                (amount, word.to_string())
            } else {
                match number(word).filter(|_| next.trim_end_matches(['.', ',']) == sign) {
                    Some(amount) => (amount, format!("{word} {next}")),
                    None => continue,
                }
            };
            let object = made("DDMatchMoneyAmount", &matched, &[("currency", code)]);
            property_set(object, "amount", amount.to_bits());
            found.push(object);
            break;
        }
    }
    found
}

/// What a pattern's value is in an item's text: a string, a number, or a list of matches; 0 if it is not there.
fn value_of(text: &str, pattern: &str) -> Id {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return 0;
    }
    let link = detected(trimmed, LINK).into_iter().find(|(words, item)| {
        matches!(item, Item::Link(address) if !address.starts_with("mailto:")) && words == trimmed
    });
    let number = trimmed.replace(',', "").parse::<f64>().ok();
    match pattern.strip_prefix(PREFIX).unwrap_or("") {
        "probable-web-url" => link.map_or(0, |_| string::hand_out(trimmed)),
        "probable-web-search" => match link.is_none() && number.is_none() {
            true => string::hand_out(trimmed),
            false => 0,
        },
        "number" => number.map_or(0, |number| {
            let class = runtime::class_named("NSNumber");
            let selector = runtime::sel("numberWithDouble:");
            runtime::imp_for(class, selector).map_or(0, |found| {
                // `+numberWithDouble:` takes a number and answers an object.
                let make: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(found) };
                make(class, selector, number)
            })
        }),
        kind => {
            let found: Vec<Id> = matches_in(trimmed, kind)
                .into_iter()
                .map(counted::autorelease)
                .collect();
            match found.is_empty() {
                true => 0,
                false => collections::array_autoreleased(&found),
            }
        }
    }
}

// ----- The pasteboard's methods -----

fn items(board: Id) -> Vec<Id> {
    collections::array_items(runtime::send(board, "items", &[]))
}

/// The names of a set of patterns.
fn wanted(patterns: Id) -> Vec<Id> {
    match patterns {
        0 => Vec::new(),
        set => collections::array_items(runtime::send(set, "allObjects", &[])),
    }
}

/// An `NSSet` of the patterns that an item's text has.
fn found_patterns(text: &str, patterns: Id) -> Id {
    let class = runtime::class_named("NSMutableSet");
    let set = runtime::send(class, "set", &[]);
    for pattern in wanted(patterns) {
        if value_of(text, &string::get(pattern)) != 0 {
            runtime::send(set, "addObject:", &[pattern]);
        }
    }
    set
}

/// An `NSDictionary` of each pattern that an item's text has to its value.
fn found_values(text: &str, patterns: Id) -> Id {
    let pairs: Vec<(Id, Id)> = wanted(patterns)
        .into_iter()
        .map(|pattern| (pattern, value_of(text, &string::get(pattern))))
        .filter(|&(_, value)| value != 0)
        .collect();
    counted::autorelease(collections::dictionary_from(&pairs))
}

/// Gives a completion handler its answer and no error, soon and on another thread.
fn answer(completion: usize, result: Id) {
    if let Some(done) = DoneBlock::new(completion, &[result, 0]) {
        done_blocks::run(0, move || done.call());
    }
}

fn first_text(board: Id) -> String {
    items(board).first().map_or_else(String::new, |&item| text_of(item))
}

extern "C" fn patterns(this: Id, _: Sel, patterns: Id, completion: usize) {
    answer(completion, found_patterns(&first_text(this), patterns));
}

extern "C" fn values(this: Id, _: Sel, patterns: Id, completion: usize) {
    answer(completion, found_values(&first_text(this), patterns));
}

/// One answer for each item of an index set, or of the whole board.
fn each(board: Id, set: Id, look: impl Fn(&str) -> Id) -> Id {
    let items = items(board);
    let indexes: Vec<usize> = match set {
        0 => (0..items.len()).collect(),
        set => collections::index_set(set)
            .iter()
            .take_while(|&index| index < items.len())
            .collect(),
    };
    let found: Vec<Id> = indexes.into_iter().map(|index| look(&text_of(items[index]))).collect();
    collections::array_autoreleased(&found)
}

extern "C" fn patterns_in_set(this: Id, _: Sel, patterns: Id, set: Id, completion: usize) {
    answer(completion, each(this, set, |text| found_patterns(text, patterns)));
}

extern "C" fn values_in_set(this: Id, _: Sel, patterns: Id, set: Id, completion: usize) {
    answer(completion, each(this, set, |text| found_values(text, patterns)));
}

extern "C" fn matches_of_item(this: Id, _: Sel, pattern: Id, index: isize) -> Id {
    let text = usize::try_from(index)
        .ok()
        .and_then(|index| items(this).get(index).copied())
        .map_or_else(String::new, text_of);
    let pattern = string::get(pattern);
    let found: Vec<Id> = matches_in(text.trim(), pattern.strip_prefix(PREFIX).unwrap_or(&pattern))
        .into_iter()
        .map(counted::autorelease)
        .collect();
    collections::array_autoreleased(&found)
}
