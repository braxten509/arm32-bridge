//! `UIPasteboard`'s methods for several texts, pictures and colors at once.
//!
//! Used by `super::register`. Uses `core_data::{collections, string}`, `shared::{object, counted}`,
//! `loader::symbols` for the PNG function, and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, reading the items by kind, texts, addresses, pictures, colors, and items.

use crate::apple::core_data::{collections, string};
use crate::apple::services::system;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols;

const TEXT: &str = "public.utf8-plain-text";
const ADDRESS: &str = "public.url";
const COLOR: &str = "com.apple.uikit.color";
const PNG: &str = "public.png";
const PICTURES: [&str; 4] = [PNG, "public.jpeg", "public.tiff", "com.compuserve.gif"];

pub(super) fn register() {
    methods(
        runtime::class_named("UIPasteboard"),
        &[
            ("strings", strings as usize),
            ("setStrings:", set_strings as usize),
            ("URLs", addresses as usize),
            ("setURLs:", set_addresses as usize),
            ("image", image as usize),
            ("setImage:", set_image as usize),
            ("images", images as usize),
            ("setImages:", set_images as usize),
            ("color", color as usize),
            ("setColor:", set_color as usize),
            ("colors", colors as usize),
            ("setColors:", set_colors as usize),
            ("setItems:options:", set_items as usize),
            ("addItems:", add_items as usize),
            ("pasteboardTypes", types as usize),
            ("containsPasteboardTypes:", contains_types as usize),
        ],
    );
}

fn items(board: Id) -> Vec<Id> {
    collections::array_items(runtime::send(board, "items", &[]))
}

/// The first value of these kinds in each item that has one.
fn values(board: Id, kinds: &[&str]) -> Vec<Id> {
    let value = |item: Id| {
        kinds
            .iter()
            .map(|kind| collections::dictionary_named(item, kind))
            .find(|value| *value != 0)
    };
    items(board).into_iter().filter_map(value).collect()
}

fn list_of(values: &[Id]) -> Id {
    counted::autorelease(collections::array_from(values))
}

/// Sets one item for each value; no value at all empties the clipboard.
fn set_values(board: Id, kind: &str, values: &[Id]) {
    let items: Vec<Id> = values
        .iter()
        .map(|value| counted::autorelease(collections::dictionary_from(&[(string::hand_out(kind), *value)])))
        .collect();
    runtime::send(board, "setItems:", &[list_of(&items)]);
}

fn some(value: Id) -> Vec<Id> {
    Vec::from_iter((value != 0).then_some(value))
}

extern "C" fn strings(this: Id, _: Sel) -> Id {
    let mut found = values(this, &[TEXT]);
    found.retain(|value| string::is_string(*value));
    match found.is_empty() {
        true => 0,
        false => list_of(&found),
    }
}

extern "C" fn set_strings(this: Id, _: Sel, list: Id) {
    set_values(this, TEXT, &collections::array_items(list));
}

extern "C" fn addresses(this: Id, _: Sel) -> Id {
    match values(this, &[ADDRESS]) {
        found if found.is_empty() => 0,
        found => list_of(&found),
    }
}

extern "C" fn set_addresses(this: Id, _: Sel, list: Id) {
    set_values(this, ADDRESS, &collections::array_items(list));
}

/// Pictures are kept as PNG data, which is also what `dataForPasteboardType:` gives.
fn pictures(board: Id) -> Vec<Id> {
    let class = runtime::class_named("UIImage");
    values(board, &PICTURES)
        .into_iter()
        .map(|data| runtime::send(class, "imageWithData:", &[data]))
        .filter(|image| *image != 0)
        .collect()
}

fn set_pictures(board: Id, images: &[Id]) {
    let Some((address, _)) = symbols::lookup("_UIImagePNGRepresentation") else {
        return;
    };
    let packed: extern "C" fn(Id) -> Id = unsafe { std::mem::transmute(address) };
    let data: Vec<Id> = images
        .iter()
        .map(|image| packed(*image))
        .filter(|data| *data != 0)
        .collect();
    set_values(board, PNG, &data);
}

extern "C" fn image(this: Id, _: Sel) -> Id {
    pictures(this).first().copied().unwrap_or(0)
}

extern "C" fn set_image(this: Id, _: Sel, image: Id) {
    set_pictures(this, &some(image));
}

extern "C" fn images(this: Id, _: Sel) -> Id {
    match pictures(this) {
        found if found.is_empty() => 0,
        found => list_of(&found),
    }
}

extern "C" fn set_images(this: Id, _: Sel, list: Id) {
    set_pictures(this, &collections::array_items(list));
}

extern "C" fn color(this: Id, _: Sel) -> Id {
    values(this, &[COLOR]).first().copied().unwrap_or(0)
}

extern "C" fn set_color(this: Id, _: Sel, color: Id) {
    set_values(this, COLOR, &some(color));
}

extern "C" fn colors(this: Id, _: Sel) -> Id {
    match values(this, &[COLOR]) {
        found if found.is_empty() => 0,
        found => list_of(&found),
    }
}

extern "C" fn set_colors(this: Id, _: Sel, list: Id) {
    set_values(this, COLOR, &collections::array_items(list));
}

/// The options say whether the items stay on this device and until when they last.
extern "C" fn set_items(this: Id, _: Sel, list: Id, options: Id) {
    runtime::send(this, "setItems:", &[list]);
    let option = |name: &str| collections::dictionary_named(options, name);
    let local = option("localOnly");
    let local_only = local != 0 && runtime::send(local, "boolValue", &[]) & 0xFF != 0;
    system::apply_options(this, local_only, option("expirationDate"));
}

extern "C" fn add_items(this: Id, _: Sel, list: Id) {
    let mut all = items(this);
    all.extend(collections::array_items(list));
    runtime::send(this, "setItems:", &[list_of(&all)]);
}

/// The kinds of the first item.
extern "C" fn types(this: Id, _: Sel) -> Id {
    let kinds: Vec<Id> = items(this).first().map_or_else(Vec::new, |item| {
        collections::dictionary_pairs(*item)
            .iter()
            .map(|(kind, _)| *kind)
            .collect()
    });
    list_of(&kinds)
}

extern "C" fn contains_types(this: Id, _: Sel, kinds: Id) -> bool {
    let wanted: Vec<String> = collections::array_items(kinds)
        .iter()
        .map(|kind| string::get(*kind))
        .collect();
    let first = items(this).first().copied().unwrap_or(0);
    collections::dictionary_pairs(first)
        .iter()
        .any(|(kind, _)| wanted.contains(&string::get(*kind)))
}
