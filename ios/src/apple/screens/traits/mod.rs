//! What a view needs to know about where it is shown: size classes, light or dark, letters' size, and more.
//!
//! Used by `screens::{views, controls}` and `graphics`. Uses `core_data`, `graphics::asset_packs`, `shared` and
//! `apple_objects::runtime`.
//!
//! `collection` is `UITraitCollection`, `inherited` finds what a view or controller has from everything around it
//! and its own overrides, `changes` tells who asked when that changes, `overrides` is what programs change it
//! with, `kinds` are the classes iOS 17 has for the single traits, and `colors` are colors that depend on it.
//!
//! Main parts, in order: `register`, and `register_owners`.

mod changes;
mod collection;
pub mod colors;
pub mod inherited;
mod kinds;
mod overrides;

pub(in crate::apple::screens) use changes::{remember, tell_changes};
pub(crate) use collection::wanted;
pub use colors::make_dynamic;
pub use colors::resolved_now;
pub(in crate::apple::screens) use colors::{dynamic_pair, shade, shade_color, system_blue, tint_blue, Shade};
pub use inherited::Look;
pub(in crate::apple::screens) use inherited::{has_overrides, is_dark_for};

pub(in crate::apple::screens) fn register() {
    collection::register();
    kinds::register();
    overrides::register();
}

/// Gives the classes that have traits their messages, once all of them exist.
pub fn register_owners() {
    overrides::register_owners();
    inherited::register();
    changes::register();
}

/// Registers colors that change with their surroundings; the plain color class has to exist.
pub(in crate::apple::screens) fn register_colors() {
    colors::register();
}

/// Snapshots traits across the screen, scenes, and windows before an orientation change.
pub(in crate::apple::screens) fn remember_device_traits() -> changes::Before {
    changes::remember_many(&device_trait_roots())
}

fn device_trait_roots() -> Vec<crate::apple_objects::runtime::Id> {
    use crate::apple::core_data::collections;
    use crate::apple_objects::runtime;

    if runtime::class_named("UIScreen") == 0 {
        return Vec::new();
    }
    let mut roots = Vec::new();
    let screen = runtime::send(runtime::class_named("UIScreen"), "mainScreen", &[]);
    if screen != 0 {
        roots.push(screen);
    }
    if runtime::class_named("UIApplication") != 0 {
        let app = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
        if app != 0 {
            let scenes = runtime::send(app, "connectedScenes", &[]);
            if scenes != 0 {
                let all = runtime::send(scenes, "allObjects", &[]);
                roots.extend(collections::array_items(all));
            }
        }
    }
    roots.extend(crate::apple::screens::views::windows());
    roots
}

/// Applies live phone configuration changes (dark mode, text size category, layout direction) and,
/// when `notify` is true, posts Dynamic Type and trait-change notifications across the screen.
pub fn apply_device_configuration(dark: bool, category: usize, right_to_left: bool, notify: bool) {
    use crate::apple::core_data::{collections, foundation, string};
    use crate::apple::screens::{controls::dynamic_type, views};
    use crate::apple_objects::runtime;

    let before = notify.then(|| changes::remember_many(&device_trait_roots()));
    let dark_changed = views::screen::set_system_dark(dark);
    let category_changed = dynamic_type::set_device_category(category);
    let direction_changed = collection::set_device_direction(right_to_left);

    if let Some(before) = before {
        if category_changed {
            let app = if runtime::class_named("UIApplication") != 0 {
                runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[])
            } else {
                0
            };
            let value = dynamic_type::device_category_object();
            let info = if value != 0 {
                collections::dictionary_from(&[(string::hand_out("UIContentSizeCategoryNewValueKey"), value)])
            } else {
                0
            };
            foundation::post("UIContentSizeCategoryDidChangeNotification", app, info);
        }
        changes::tell_changes(before);
        if dark_changed || category_changed || direction_changed {
            crate::apple::graphics::pictures::draw_soon();
        }
    }
}

/// Applies live bold-text and high-contrast accessibility traits and notifies trait environments.
pub(in crate::apple::screens) fn apply_accessibility_traits(bold: bool, high_contrast: bool) {
    let before = changes::remember_many(&device_trait_roots());
    if collection::set_device_accessibility(bold, high_contrast) {
        changes::tell_changes(before);
        crate::apple::graphics::pictures::draw_soon();
    }
}
