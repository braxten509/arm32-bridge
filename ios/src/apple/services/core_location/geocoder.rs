//! `CLGeocoder` over Android's `Geocoder`, and the `CLPlacemark`s it finds.
//!
//! Used by `super::register` and the game. Uses `phone_services` ("geocode" and "reverse" of `IosLocation.kt`),
//! `super::places` and Contacts' postal address. Android's own geocoder service looks places up; without one,
//! or without a phone, the answer is Apple's "network" error.
//!
//! Main parts, in order: a placemark's parts, `register`, asking, answering, and placemarks.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use super::places::{self, Fix};
use super::{has_phone, Coordinate, FOUND_NO_RESULT, GEOCODE_CANCELED, NETWORK_ERROR, SERVICE};
use crate::apple::core_data::run_loop::later::later;
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::described::Kind::{Copied, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::done_blocks::DoneBlock;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_new, property_set_object};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Id, Sel};

/// What a place's words come in, from the phone; then latitude and longitude.
const PARTS: [&str; 10] = [
    "name",
    "thoroughfare",
    "subThoroughfare",
    "locality",
    "subLocality",
    "administrativeArea",
    "subAdministrativeArea",
    "postalCode",
    "ISOcountryCode",
    "country",
];
const FIELDS_OF_PLACE: usize = PARTS.len() + 2;
/// How near a looked-up place counts as exact, in metres.
const PLACE_METERS: f64 = 100.0;
/// The keys an address dictionary of old programs gives, in the order they are written.
const DICTIONARY_KEYS: [&str; 6] = ["Street", "SubLocality", "City", "State", "ZIP", "Country"];

const PLACEMARK: &[Described] = &[Described {
    name: "CLPlacemark",
    properties: &[
        ("name", Copied),
        ("thoroughfare", Copied),
        ("subThoroughfare", Copied),
        ("locality", Copied),
        ("subLocality", Copied),
        ("administrativeArea", Copied),
        ("subAdministrativeArea", Copied),
        ("postalCode", Copied),
        ("ISOcountryCode", Copied),
        ("country", Copied),
        ("inlandWater", Copied),
        ("ocean", Copied),
        ("areasOfInterest", Copied),
        ("location", Strong),
        ("region", Strong),
        ("timeZone", Copied),
        ("addressDictionary", Copied),
        ("postalAddress", Strong),
    ],
    ..BARE
}];

/// What each geocoder is looking for: the request's number and the game's block.
static LOOKING: Mutex<BTreeMap<Id, (u64, DoneBlock)>> = Mutex::new(BTreeMap::new());
static REQUESTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn looking() -> MutexGuard<'static, BTreeMap<Id, (u64, DoneBlock)>> {
    LOOKING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Makes the geocoder and placemark classes.
pub(super) fn register() {
    describe(PLACEMARK);
    let placemark = runtime::class_named("CLPlacemark");
    methods(placemark, &[("description", description as usize)]);
    sweeper::sweep_releasing_class(placemark, |_| {});

    let geocoder = crate::apple::shared::object::define_class("CLGeocoder", "NSObject", 8);
    methods(
        geocoder,
        &[
            ("isGeocoding", is_geocoding as usize),
            ("cancelGeocode", cancel as usize),
            ("reverseGeocodeLocation:completionHandler:", reverse as usize),
            (
                "reverseGeocodeLocation:preferredLocale:completionHandler:",
                reverse_in as usize,
            ),
            ("geocodeAddressString:completionHandler:", forward as usize),
            (
                "geocodeAddressString:inRegion:completionHandler:",
                forward_near as usize,
            ),
            (
                "geocodeAddressString:inRegion:preferredLocale:completionHandler:",
                forward_near_in as usize,
            ),
            ("geocodeAddressDictionary:completionHandler:", dictionary as usize),
            ("geocodePostalAddress:completionHandler:", postal as usize),
            (
                "geocodePostalAddress:preferredLocale:completionHandler:",
                postal_in as usize,
            ),
        ],
    );
}

fn locale_tag(locale: Id) -> String {
    if locale == 0 {
        return String::new();
    }
    let name = runtime::send(locale, "localeIdentifier", &[]);
    if name == 0 {
        String::new()
    } else {
        string::get(name).replace('_', "-")
    }
}

// ----- Asking -----

extern "C" fn is_geocoding(this: Id, _: Sel) -> bool {
    looking().contains_key(&this)
}

fn give(done: DoneBlock, places: Id, code: Option<isize>) {
    counted::keep(places);
    later(move || {
        let error = code.map_or(0, super::error);
        done.give(&[places, error]);
        counted::release(places);
    });
}

extern "C" fn cancel(this: Id, _: Sel) {
    let found = looking().remove(&this);
    if let Some((_, done)) = found {
        give(done, 0, Some(GEOCODE_CANCELED));
    }
}

fn look_up(geocoder: Id, command: &str, words: &[&str], completion: usize) {
    let Some(done) = DoneBlock::new(completion, &[]) else {
        return;
    };
    if !has_phone() || looking().contains_key(&geocoder) {
        return give(done, 0, Some(NETWORK_ERROR));
    }
    let number = REQUESTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    looking().insert(geocoder, (number, done));
    let sent = phone_services::ask_and_wait_for_news(SERVICE, command, words, None, move |news| {
        answered(geocoder, number, news.as_ref());
    });
    if !sent {
        answered(geocoder, number, None);
    }
}

fn answered(geocoder: Id, number: u64, news: Option<&News>) {
    let done = {
        let mut looking = looking();
        match looking.get(&geocoder) {
            Some(&(waited, _)) if waited == number => looking.remove(&geocoder),
            _ => None,
        }
    };
    let Some((_, done)) = done else {
        return;
    };
    match news {
        Some(news) if news.event == "places" => {
            let pool = counted::pool_mark();
            let found: Vec<Id> = news.words.chunks_exact(FIELDS_OF_PLACE).map(placemark).collect();
            if found.is_empty() {
                give(done, 0, Some(FOUND_NO_RESULT));
            } else {
                let list = collections::array_from(&found);
                found.iter().for_each(|&made| counted::release(made));
                give(done, list, None);
                counted::release(list);
            }
            counted::pool_drain(pool);
        }
        _ => give(done, 0, Some(NETWORK_ERROR)),
    }
}

fn reverse_of(this: Id, location: Id, locale: Id, completion: usize) {
    if location == 0 {
        if let Some(done) = DoneBlock::new(completion, &[]) {
            give(done, 0, Some(FOUND_NO_RESULT));
        }
        return;
    }
    let at = places::fix_of(location).at;
    let words = [&at.latitude.to_string(), &at.longitude.to_string(), &locale_tag(locale)];
    let words: Vec<&str> = words.iter().map(|word| word.as_str()).collect();
    look_up(this, "reverse", &words, completion);
}

extern "C" fn reverse(this: Id, _: Sel, location: Id, completion: usize) {
    reverse_of(this, location, 0, completion);
}

extern "C" fn reverse_in(this: Id, _: Sel, location: Id, locale: Id, completion: usize) {
    reverse_of(this, location, locale, completion);
}

fn forward_of(this: Id, address: &str, locale: Id, completion: usize) {
    if address.trim().is_empty() {
        if let Some(done) = DoneBlock::new(completion, &[]) {
            give(done, 0, Some(FOUND_NO_RESULT));
        }
        return;
    }
    look_up(this, "geocode", &[address, &locale_tag(locale)], completion);
}

fn text(object: Id) -> String {
    if object == 0 {
        String::new()
    } else {
        string::get(object)
    }
}

extern "C" fn forward(this: Id, _: Sel, address: Id, completion: usize) {
    forward_of(this, &text(address), 0, completion);
}

extern "C" fn forward_near(this: Id, _: Sel, address: Id, _region: Id, completion: usize) {
    forward_of(this, &text(address), 0, completion);
}

extern "C" fn forward_near_in(this: Id, _: Sel, address: Id, _region: Id, locale: Id, completion: usize) {
    forward_of(this, &text(address), locale, completion);
}

extern "C" fn dictionary(this: Id, _: Sel, address: Id, completion: usize) {
    let parts: Vec<String> = DICTIONARY_KEYS
        .iter()
        .map(|key| text(collections::dictionary_named(address, key)))
        .filter(|part| !part.is_empty())
        .collect();
    forward_of(this, &parts.join(", "), 0, completion);
}

fn postal_text(address: Id) -> String {
    if address == 0 {
        return String::new();
    }
    let parts: Vec<String> = ["street", "city", "state", "postalCode", "country"]
        .iter()
        .map(|key| text(runtime::send(address, key, &[])))
        .filter(|part| !part.is_empty())
        .collect();
    parts.join(", ")
}

extern "C" fn postal(this: Id, _: Sel, address: Id, completion: usize) {
    forward_of(this, &postal_text(address), 0, completion);
}

extern "C" fn postal_in(this: Id, _: Sel, address: Id, locale: Id, completion: usize) {
    forward_of(this, &postal_text(address), locale, completion);
}

// ----- Placemarks -----

/// A new `CLPlacemark` of one place's words; the caller owns it.
fn placemark(words: &[String]) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("CLPlacemark"));
    for (key, word) in PARTS.into_iter().zip(words) {
        if !word.is_empty() {
            property_set_new(made, key, string::make(word));
        }
    }
    let number = |place: usize| words[place].parse().unwrap_or(0.0);
    let at = Coordinate {
        latitude: number(PARTS.len()),
        longitude: number(PARTS.len() + 1),
    };
    let fix = Fix {
        at,
        horizontal: PLACE_METERS,
        time: extras::now_since_2001(),
        ..Fix::default()
    };
    property_set_new(made, "location", places::location(&fix));
    let region = runtime::send(runtime::class_named("CLCircularRegion"), "alloc", &[]);
    let region = super::regions::circle(region, at, PLACE_METERS, string::hand_out(&words[0]));
    property_set_new(made, "region", region);
    let street = [words[2].as_str(), words[1].as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    set_dictionary(made, words, &street);
    set_postal_address(made, words, &street);
    made
}

fn set_dictionary(placemark: Id, words: &[String], street: &str) {
    let entries: Vec<(Id, Id)> = [
        ("Name", words[0].as_str()),
        ("Street", street),
        ("Thoroughfare", &words[1]),
        ("SubThoroughfare", &words[2]),
        ("City", &words[3]),
        ("SubLocality", &words[4]),
        ("State", &words[5]),
        ("SubAdministrativeArea", &words[6]),
        ("ZIP", &words[7]),
        ("CountryCode", &words[8]),
        ("Country", &words[9]),
    ]
    .into_iter()
    .filter(|(_, value)| !value.is_empty())
    .map(|(key, value)| (string::hand_out(key), string::hand_out(value)))
    .collect();
    property_set_new(placemark, "addressDictionary", collections::dictionary_from(&entries));
}

fn set_postal_address(placemark: Id, words: &[String], street: &str) {
    let class = runtime::class_named("CNMutablePostalAddress");
    if class == 0 {
        return;
    }
    let address = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    for (setter, value) in [
        ("setStreet:", street),
        ("setSubLocality:", &words[4]),
        ("setCity:", &words[3]),
        ("setSubAdministrativeArea:", &words[6]),
        ("setState:", &words[5]),
        ("setPostalCode:", &words[7]),
        ("setCountry:", &words[9]),
        ("setISOCountryCode:", &words[8]),
    ] {
        runtime::send(address, setter, &[string::hand_out(value)]);
    }
    property_set_object(placemark, "postalAddress", address);
    counted::release(address);
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let held = |key: &'static str| property_get(this, key).unwrap_or(0) as Id;
    let parts: Vec<String> = ["name", "locality", "administrativeArea", "postalCode", "country"]
        .into_iter()
        .map(|key| text(held(key)))
        .filter(|part| !part.is_empty())
        .collect();
    let at = places::fix_of(held("location")).at;
    string::hand_out(&format!(
        "{} @ <{:+.8},{:+.8}> +/- {PLACE_METERS:.2}m",
        parts.join(", "),
        at.latitude,
        at.longitude
    ))
}
