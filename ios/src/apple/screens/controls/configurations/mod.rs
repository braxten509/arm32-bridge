//! What cells, headings and other views show said all at once: a content, a background and the state they are in.
//!
//! Used by `super::register`, `super::collections`, `super::modern` and `screens::tables`. Uses `super::helpers`,
//! `shared` and `apple_objects::runtime`.
//!
//! `states` are the states a cell can be in, `content` and `background` the values, `content_view` and
//! `background_view` the views made from them, and `hosting` what a cell does with them. `unavailable`, its view
//! and `unavailable_places` are for whole screens without anything to show.
//!
//! Main parts, in order: `register`, colors by name, fonts by text style, and comparing by properties.

mod background;
pub(super) mod background_view;
pub(super) mod color_changes;
mod content;
mod content_view;
mod hosting;
mod states;
mod unavailable;
mod unavailable_places;
mod unavailable_view;

pub(super) use hosting::{is_in_sidebar, stands_in_list};
pub(in crate::apple::screens) use hosting::{need_update, settle, update_if_needed};

use crate::apple::core_data::string;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::Registry;

pub(super) fn register(registry: &mut Registry) {
    states::register();
    color_changes::register(registry);
    content::register(registry);
    content_view::register();
    background::register();
    background_view::register();
    hosting::register();
    unavailable::register();
    unavailable_view::register();
}

/// Registers configuration hosting on classes created later (such as `UITableViewHeaderFooterView`).
pub(super) fn register_late() {
    hosting::register_late();
}

/// A color of the system by its message, or nothing for an empty name.
fn system_color(name: &str) -> Id {
    match name {
        "" => 0,
        name => runtime::send(runtime::class_named("UIColor"), name, &[]),
    }
}

/// The system's font for a text style with an explicit `UIFontWeight`.
fn text_style_font_weighted(style: &str, weight: f64) -> Id {
    crate::apple::screens::controls::dynamic_type::styled_font_with_weight(style, weight)
}

/// The system's font for a text style, maybe bold.
fn text_style_font(style: &str, is_bold: bool) -> Id {
    let class = runtime::class_named("UIFont");
    let font = runtime::send(class, "preferredFontForTextStyle:", &[string::hand_out(style)]);
    let selector = runtime::sel("fontWithDescriptor:size:");
    let Some(function) = runtime::imp_for(class, selector).filter(|_| is_bold) else {
        return font;
    };
    /// `UIFontDescriptorTraitBold`
    const BOLD: usize = 1 << 1;
    let descriptor = runtime::send(font, "fontDescriptor", &[]);
    let descriptor = runtime::send(descriptor, "fontDescriptorWithSymbolicTraits:", &[BOLD]);
    let make: extern "C" fn(Id, Sel, Id, f64) -> Id = unsafe { std::mem::transmute(function) };
    // Size 0 keeps the descriptor's own size.
    match make(class, selector, descriptor, 0.0) {
        0 => font,
        bold => bold,
    }
}

/// Whether two objects answer the same for each of these properties.
fn same_values(one: Id, other: Id, names: &[&str]) -> bool {
    names.iter().all(|name| {
        let key = string::hand_out(name);
        let [one, other] = [one, other].map(|object| runtime::send(object, "valueForKey:", &[key]));
        one == other || one != 0 && other != 0 && runtime::send(one, "isEqual:", &[other]) as u8 != 0
    })
}
