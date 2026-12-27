//! `+[UIImage systemImageNamed:]`: symbol pictures by name, with a size, weight and scale.
//!
//! Used by `super::{pictures, saved_pictures}`, `screens::views::image_view`, buttons, bars, tabs and text attachments.
//! Uses `super::symbol_looks`, `graphics::drawing` for the pictures, `screens::views`, `core_data::string`, `shared`
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `named`, `with_configuration`, `resolved_with_preferred`, `is_symbol`, and configuration
//! helpers.

use super::symbol_looks;
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::{color_rgba, symbol_picture_in, tinted_image, SymbolLook};
use crate::apple::graphics::geometry::Size;
use crate::apple::screens::views::{image_changed, image_info, image_points};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id};

/// The property for how much of a symbol lights up.
const VALUE: &str = "symbolVariableValue";
const TINT: &str = "symbolTintColor";
const CUSTOM_BASELINE: &str = "customBaseline";
const CUSTOM_ALIGNED: &str = "customAligned";

/// The symbol's picture, or 0 when Apple has none of that name: apps then show a picture of their own.
pub(super) fn named(name: Id, configuration: Id, value: Option<f64>) -> Id {
    named_for_traits(name, configuration, value, 0)
}

/// The symbol's picture resolved with `traits` (used for Dynamic Type text styles), or 0 when unknown.
pub(super) fn named_for_traits(name: Id, configuration: Id, value: Option<f64>, traits: Id) -> Id {
    if name == 0 {
        return 0;
    }
    let text = string::get(name);
    let look = symbol_looks::look_of_for_traits(configuration, traits);
    let look = SymbolLook {
        points: look.points,
        weight: look.weight,
        weight_level: look.weight_level,
        scale: look.scale,
        colors: look.colors,
        value,
    };
    let picture = symbol_picture_in(&text, &look);
    if picture == 0 {
        crate::log!("no symbol called \"{text}\"");
        return 0;
    }
    property_set_object(picture, "symbolName", name);
    property_set_object(picture, "symbolConfiguration", configuration);
    if let Some(value) = value {
        property_set(picture, VALUE, value.to_bits());
    }
    picture
}

/// A symbol's picture in another size or weight; any other picture stays as it is.
pub(super) fn with_configuration(picture: Id, configuration: Id) -> Id {
    match property_get(picture, "symbolName") {
        Some(name) if name != 0 => {
            let old = property_get(picture, "symbolConfiguration").unwrap_or(0) as Id;
            let combined = symbol_looks::over(old, configuration);
            rebuild_symbol_for_traits(picture, name as Id, combined, 0)
        }
        _ => counted::autorelease(counted::retain(picture)),
    }
}

/// Resolves a symbol `picture` with `preferred` underneath the picture's own configuration.
///
/// Non-symbol pictures and calls with a nil `preferred` return `picture` unchanged with no allocation.
pub(crate) fn resolved_with_preferred(picture: Id, preferred: Id) -> Id {
    resolved_with_preferred_for_traits(picture, preferred, 0)
}

/// Resolves a symbol `picture` with `preferred` underneath its own configuration, using `traits` for text styles.
pub(crate) fn resolved_with_preferred_for_traits(picture: Id, preferred: Id, traits: Id) -> Id {
    if picture == 0 {
        return 0;
    }
    let Some(name) = property_get(picture, "symbolName").filter(|&name| name != 0) else {
        return picture;
    };
    let own = property_get(picture, "symbolConfiguration").unwrap_or(0) as Id;
    if preferred == 0 && (traits == 0 || !symbol_looks::merged_has_text_style(preferred, own)) {
        return picture;
    }
    let combined = symbol_looks::over(preferred, own);
    rebuild_symbol_for_traits(picture, name as Id, combined, traits)
}

/// Resolves a symbol `picture` with `override_configuration` on top of the picture's own configuration.
///
/// Used by `NSTextAttachment` so the surrounding text font wins over the symbol's own point size.
pub(crate) fn resolved_with_override(picture: Id, override_configuration: Id) -> Id {
    if picture == 0 || override_configuration == 0 {
        return picture;
    }
    let Some(name) = property_get(picture, "symbolName").filter(|&name| name != 0) else {
        return picture;
    };
    let own = property_get(picture, "symbolConfiguration").unwrap_or(0) as Id;
    let combined = symbol_looks::over(own, override_configuration);
    rebuild_symbol_for_traits(picture, name as Id, combined, 0)
}

/// Whether `picture` (combined with `preferred`) uses a Dynamic Type text style, without allocating.
pub(crate) fn symbol_uses_text_style(picture: Id, preferred: Id) -> bool {
    if !is_symbol(picture) {
        return false;
    }
    let own = property_get(picture, "symbolConfiguration").unwrap_or(0) as Id;
    symbol_looks::merged_has_text_style(preferred, own)
}

/// Combines two symbol configurations with `top` winning over `base`.
pub(crate) fn symbol_configuration_over(base: Id, top: Id) -> Id {
    symbol_looks::over(base, top)
}

/// Computes the effective symbol configuration for a `UIButtonConfiguration`.
///
/// What a button was told for a state (`setPreferredSymbolConfiguration:forImageInState:`) doesn't count here.
pub(super) fn configured_button_symbol(config_symbol: Id, title_font: Id, has_title: bool, small: bool) -> Id {
    let base = if small {
        symbol_configuration_for_font(title_font)
    } else if has_title {
        symbol_configuration_over(
            symbol_configuration_for_font(title_font),
            symbol_configuration_with_scale(3),
        )
    } else {
        symbol_configuration_with_scale(3)
    };
    symbol_configuration_over(base, config_symbol)
}

/// Returns `(resolved_image, frame_size, alignment_rect_size)` of `image` resolved under `preferred`.
pub(super) fn resolved_image_and_sizes(image: Id, preferred: Id) -> (Id, Size, Size) {
    let resolved = resolved_with_preferred(image, preferred);
    let frame = image_points(resolved);
    let [top, left, bottom, right] = image_info(resolved).map_or([0.0; 4], |info| info.aligned);
    let aligned = Size {
        width: (frame.width - left - right).max(0.0),
        height: (frame.height - top - bottom).max(0.0),
    };
    (resolved, frame, aligned)
}

/// Whether `picture` is a system symbol image.
pub(crate) fn is_symbol(picture: Id) -> bool {
    property_get(picture, "symbolName").is_some_and(|name| name != 0)
}

/// Creates an autoreleased `UIImageSymbolConfiguration` matching `font` (size and weight).
pub(crate) fn symbol_configuration_for_font(font: Id) -> Id {
    if font == 0 {
        return 0;
    }
    let class = runtime::class_named("UIImageSymbolConfiguration");
    runtime::send(class, "configurationWithFont:", &[font])
}

/// Creates an autoreleased `UIImageSymbolConfiguration` with `scale` (`1` small, `2` medium, `3` large).
pub(crate) fn symbol_configuration_with_scale(scale: isize) -> Id {
    let class = runtime::class_named("UIImageSymbolConfiguration");
    runtime::send(class, "configurationWithScale:", &[scale as usize])
}

/// Rebuilds a symbol image under `combined` and `traits`, keeping tint, mode, orientation, RTL flip, and custom marks.
fn rebuild_symbol_for_traits(source: Id, name: Id, combined: Id, traits: Id) -> Id {
    let value = property_get(source, VALUE).map(f64::from_bits);
    let mut made = named_for_traits(name, combined, value, traits);
    if made == 0 {
        return counted::autorelease(counted::retain(source));
    }
    let tint = property_get(source, TINT).unwrap_or(0) as Id;
    if tint != 0 {
        if let Some(rgba) = color_rgba(tint) {
            let tinted = tinted_image(made, rgba);
            if tinted != 0 {
                let Some(made_info) = image_info(made) else {
                    return made;
                };
                let (aligned, baseline) = (made_info.aligned, made_info.baseline);
                made = image_changed(tinted, |info| {
                    info.aligned = aligned;
                    info.baseline = baseline;
                });
                property_set_object(made, "symbolName", name);
                property_set_object(made, "symbolConfiguration", combined);
                if let Some(value) = value {
                    property_set(made, VALUE, value.to_bits());
                }
                property_set_object(made, TINT, tint);
            }
        }
    }
    let Some(source_info) = image_info(source) else {
        return made;
    };
    let custom_baseline = property_get(source, CUSTOM_BASELINE) == Some(1);
    let custom_aligned = property_get(source, CUSTOM_ALIGNED) == Some(1);
    let needs_change = image_info(made).is_some_and(|made_info| {
        made_info.rendering_mode != source_info.rendering_mode
            || made_info.orientation != source_info.orientation
            || made_info.flips != source_info.flips
            || made_info.caps != source_info.caps
            || made_info.tile != source_info.tile
            || custom_baseline
            || custom_aligned
    });
    if needs_change {
        made = image_changed(made, |info| {
            info.rendering_mode = source_info.rendering_mode;
            info.orientation = source_info.orientation;
            info.flips = source_info.flips;
            info.caps = source_info.caps;
            info.tile = source_info.tile;
            if custom_baseline {
                info.baseline = source_info.baseline;
            }
            if custom_aligned {
                info.aligned = source_info.aligned;
            }
        });
        if custom_baseline {
            property_set(made, CUSTOM_BASELINE, 1);
        }
        if custom_aligned {
            property_set(made, CUSTOM_ALIGNED, 1);
        }
    }
    made
}
