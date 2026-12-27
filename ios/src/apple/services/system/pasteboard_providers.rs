//! `UIPasteboard`'s item providers, item sets, options and expiry.
//!
//! Used by `super::register` and `services::newer::clipboard`. Uses `core_data::{collections, data, string}`,
//! `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, expiry and options, offering items as providers, taking providers, and the
//! item sets.

use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::answer_blocks::{answer_block, converting_block};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

const TEXT_KINDS: [&str; 3] = ["public.utf8-plain-text", "public.text", "public.plain-text"];
const URL_KIND: &str = "public.url";
/// `UIPasteboardAccessBehaviorAlwaysAllow`: the clipboard is the program's own, so nothing is asked.
const ALWAYS_ALLOW: isize = 2;

pub(super) fn register() {
    methods(
        runtime::class_named("UIPasteboard"),
        &[
            ("itemProviders", item_providers as usize),
            ("setItemProviders:", set_item_providers as usize),
            (
                "setItemProviders:localOnly:expirationDate:",
                set_providers_until as usize,
            ),
            ("setObjects:", set_item_providers as usize),
            ("setObjects:localOnly:expirationDate:", set_providers_until as usize),
            ("accessBehavior", access_behavior as usize),
            ("numberOfItemSets", number_of_items as usize),
            ("pasteboardTypesForItemSet:", types_for_set as usize),
            ("containsPasteboardTypes:inItemSet:", contains_in_set as usize),
            ("itemSetWithPasteboardTypes:", set_with_types as usize),
            ("valuesForPasteboardType:inItemSet:", values_in_set as usize),
            ("dataForPasteboardType:inItemSet:", data_in_set as usize),
        ],
    );
}

// ----- Expiry and options -----

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64())
}

/// Whether what a board holds has passed its expiry date.
pub(super) fn expired(board: Id) -> bool {
    property_get(board, "expiry")
        .map(f64::from_bits)
        .is_some_and(|until| until > 0.0 && now() >= until)
}

/// Notes what `setItems:options:` asks: that the items stay on this device, and until when.
pub(crate) fn apply_options(board: Id, local_only: bool, until: Id) {
    property_set(board, "localOnly", u64::from(local_only));
    let until: f64 = match until {
        0 => 0.0,
        date => ask(date, "timeIntervalSince1970"),
    };
    property_set(board, "expiry", until.to_bits());
}

extern "C" fn access_behavior(_: Id, _: Sel) -> isize {
    ALWAYS_ALLOW
}

// ----- Offering items as providers -----

/// The bytes a value goes to another program as.
pub(super) fn data_of(value: Id) -> Id {
    if value == 0 || data::is_data(value) {
        return value;
    }
    if string::is_string(value) {
        return counted::autorelease(data::make(string::get(value).as_bytes()));
    }
    if runtime::responds(value, "absoluteString") {
        let address = runtime::send(value, "absoluteString", &[]);
        return counted::autorelease(data::make(string::get(address).as_bytes()));
    }
    if runtime::is_kind_of(value, runtime::class_named("UIImage")) {
        if let Some((found, _)) = crate::loader::symbols::lookup("_UIImagePNGRepresentation") {
            // `UIImagePNGRepresentation` takes a picture and answers its data.
            let packed: extern "C" fn(Id) -> Id = unsafe { std::mem::transmute(found) };
            return packed(value);
        }
    }
    let archiver = runtime::class_named("NSKeyedArchiver");
    runtime::send(archiver, "archivedDataWithRootObject:", &[value])
}

/// What the bytes of a kind are to a program that reads the board.
fn value_of(kind: &str, bytes: Id) -> Id {
    let text = || String::from_utf8_lossy(&data::bytes(bytes)).into_owned();
    if TEXT_KINDS.contains(&kind) {
        return string::hand_out(&text());
    }
    if kind == URL_KIND {
        let class = runtime::class_named("NSURL");
        let url = runtime::send(class, "URLWithString:", &[string::hand_out(&text())]);
        if url != 0 {
            return url;
        }
    }
    bytes
}

/// Offers `bytes` of a kind through a provider, each time they are asked for.
fn offer(provider: Id, kind: Id, bytes: Id) {
    counted::retain(bytes);
    let kept = Kept(bytes);
    let load = converting_block(Box::new(move |completion| {
        let kept = &kept;
        if completion != 0 {
            let header = completion as *const crate::apple_system::mach::BlockHeader;
            // SAFETY: the completion of a data representation is a block taking the data and an error.
            let call: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
            call(completion, kept.0, 0);
        }
        0
    }));
    let parts = [kind, 0, load];
    let name = "registerDataRepresentationForTypeIdentifier:visibility:loadHandler:";
    runtime::send(provider, name, &parts);
    crate::apple_system::mach::block_release(load as *mut _);
}

/// An object let go of with the block that holds it.
struct Kept(Id);

impl Drop for Kept {
    fn drop(&mut self) {
        counted::release(self.0);
    }
}

/// A provider of one item's values, owned.
fn provider_of(item: Id) -> Id {
    let pairs = collections::dictionary_pairs(item);
    let class = runtime::class_named("NSItemProvider");
    let made = runtime::send(class, "alloc", &[]);
    let writes = |value: Id| runtime::responds(value, "writableTypeIdentifiersForItemProvider");
    let own = pairs.iter().map(|&(_, value)| value).find(|&value| writes(value));
    let made = match own {
        Some(value) => runtime::send(made, "initWithObject:", &[value]),
        None => runtime::send(made, "init", &[]),
    };
    for (kind, value) in pairs {
        if runtime::send(made, "hasItemConformingToTypeIdentifier:", &[kind]) & 0xFF == 0 {
            offer(made, kind, data_of(value));
        }
    }
    made
}

extern "C" fn item_providers(this: Id, _: Sel) -> Id {
    let providers: Vec<Id> = collections::array_items(runtime::send(this, "items", &[]))
        .into_iter()
        .map(|item| counted::autorelease(provider_of(item)))
        .collect();
    collections::array_autoreleased(&providers)
}

// ----- Taking providers -----

/// Loads each kind a provider offers into the item's dictionary, when it comes.
fn take(provider: Id, item: Id) {
    let kinds = runtime::send(provider, "registeredTypeIdentifiers", &[]);
    for kind in collections::array_items(kinds) {
        let name = string::get(kind);
        counted::retain(item);
        counted::retain(kind);
        let held = [Kept(item), Kept(kind)];
        let answer = answer_block(Box::new(move |[bytes, _, _]| {
            let [item, kind] = &held;
            if bytes != 0 {
                let value = value_of(&name, bytes);
                runtime::send(item.0, "setObject:forKey:", &[value, kind.0]);
            }
        }));
        let parts = [kind, answer];
        runtime::send(
            provider,
            "loadDataRepresentationForTypeIdentifier:completionHandler:",
            &parts,
        );
        crate::apple_system::mach::block_release(answer as *mut _);
    }
}

/// Puts providers, or objects that can be provided, on a board.
extern "C" fn set_item_providers(this: Id, _: Sel, providers: Id) {
    let items: Vec<Id> = collections::array_items(providers)
        .into_iter()
        .map(|provider| {
            let provider = match runtime::is_kind_of(provider, runtime::class_named("NSItemProvider")) {
                true => counted::retain(provider),
                false => {
                    let class = runtime::class_named("NSItemProvider");
                    let made = runtime::send(class, "alloc", &[]);
                    runtime::send(made, "initWithObject:", &[provider])
                }
            };
            let class = runtime::class_named("NSMutableDictionary");
            let item = runtime::send(class, "dictionary", &[]);
            take(provider, item);
            counted::release(provider);
            item
        })
        .collect();
    let list = collections::array_autoreleased(&items);
    runtime::send(this, "setItems:", &[list]);
}

extern "C" fn set_providers_until(this: Id, selector: Sel, providers: Id, local_only: u8, until: Id) {
    set_item_providers(this, selector, providers);
    apply_options(this, local_only != 0, until);
}

// ----- Item sets -----

fn all_items(board: Id) -> Vec<Id> {
    collections::array_items(runtime::send(board, "items", &[]))
}

/// The items an index set names, or every item for none.
fn chosen(board: Id, set: Id) -> Vec<Id> {
    let items = all_items(board);
    match set {
        0 => items,
        set => collections::index_set(set)
            .iter()
            .map_while(|index| items.get(index).copied())
            .collect(),
    }
}

fn kinds_of(item: Id) -> Vec<Id> {
    collections::dictionary_pairs(item)
        .into_iter()
        .map(|(kind, _)| kind)
        .collect()
}

fn names(list: Id) -> Vec<String> {
    collections::array_items(list).into_iter().map(string::get).collect()
}

fn has_any(item: Id, wanted: &[String]) -> bool {
    kinds_of(item)
        .into_iter()
        .any(|kind| wanted.contains(&string::get(kind)))
}

extern "C" fn number_of_items(this: Id, _: Sel) -> isize {
    all_items(this).len() as isize
}

extern "C" fn types_for_set(this: Id, _: Sel, set: Id) -> Id {
    let lists: Vec<Id> = chosen(this, set)
        .into_iter()
        .map(|item| collections::array_autoreleased(&kinds_of(item)))
        .collect();
    collections::array_autoreleased(&lists)
}

extern "C" fn contains_in_set(this: Id, _: Sel, kinds: Id, set: Id) -> bool {
    let wanted = names(kinds);
    chosen(this, set).into_iter().any(|item| has_any(item, &wanted))
}

extern "C" fn set_with_types(this: Id, _: Sel, kinds: Id) -> Id {
    let wanted = names(kinds);
    let class = runtime::class_named("NSMutableIndexSet");
    let set = runtime::send(class, "indexSet", &[]);
    for (index, item) in all_items(this).into_iter().enumerate() {
        if has_any(item, &wanted) {
            runtime::send(set, "addIndex:", &[index]);
        }
    }
    set
}

fn found(board: Id, kind: Id, set: Id, change: impl Fn(Id) -> Id) -> Id {
    let name = string::get(kind);
    let values: Vec<Id> = chosen(board, set)
        .into_iter()
        .map(|item| collections::dictionary_named(item, &name))
        .filter(|&value| value != 0)
        .map(change)
        .filter(|&value| value != 0)
        .collect();
    match values.is_empty() {
        true => 0,
        false => collections::array_autoreleased(&values),
    }
}

extern "C" fn values_in_set(this: Id, _: Sel, kind: Id, set: Id) -> Id {
    found(this, kind, set, |value| value)
}

extern "C" fn data_in_set(this: Id, _: Sel, kind: Id, set: Id) -> Id {
    found(this, kind, set, data_of)
}
