//! Missing UIKit attributed-string, coder, layout-anchor, color, and image methods.
//!
//! Used by `super::register`. Adds real implementations for `NSAttributedString` attachment and
//! file-URL loading, `NSCoder` directional edge insets, `NSLayoutXAxisAnchor` /
//! `NSLayoutYAxisAnchor` system spacing constraints, `UIColor` dynamic providers and HDR
//! exposure, and `UIImage` system badges.
//!
//! Uses `crate::apple::core_data`, `crate::apple::graphics::drawing`,
//! `crate::apple::screens::controls::Insets`, `crate::apple::shared`, `crate::apple_objects`,
//! and `crate::apple_system::mach`.
//!
//! Main parts, in order: `register`, attributed strings & coder, layout anchors, and colors &
//! images.

use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::graphics::drawing::{color_rgba, make_color};
use crate::apple::screens::controls::Insets;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const SYSTEM_SPACING: f64 = 8.0;

/// Registers attributed-string, coder, layout-anchor, color, and image UIKit methods.
pub(super) fn register() {
    register_attributed_and_coder();
    register_layout_anchors();
    register_color_and_image();
}

fn register_attributed_and_coder() {
    let attributed = runtime::class_named("NSAttributedString");
    if attributed != 0 {
        class_methods(
            attributed,
            &[(
                "attributedStringWithAttachment:attributes:",
                attributed_with_attachment_attributes as usize,
            )],
        );
        methods(
            attributed,
            &[
                (
                    "initWithFileURL:options:documentAttributes:error:",
                    attributed_init_file_url as usize,
                ),
                ("containsAttachmentsInRange:", attributed_contains_attachments as usize),
                ("prefersRTFDInRange:", attributed_contains_attachments as usize),
            ],
        );
    }

    let mutable_attributed = runtime::class_named("NSMutableAttributedString");
    if mutable_attributed != 0 {
        methods(
            mutable_attributed,
            &[(
                "readFromFileURL:options:documentAttributes:error:",
                mutable_read_file_url as usize,
            )],
        );
    }

    let coder = runtime::class_named("NSCoder");
    if coder != 0 {
        methods(
            coder,
            &[
                (
                    "encodeDirectionalEdgeInsets:forKey:",
                    coder_encode_directional_insets as usize,
                ),
                (
                    "decodeDirectionalEdgeInsetsForKey:",
                    coder_decode_directional_insets as usize,
                ),
            ],
        );
    }
}

fn register_layout_anchors() {
    let x_axis = runtime::class_named("NSLayoutXAxisAnchor");
    if x_axis != 0 {
        methods(
            x_axis,
            &[
                ("anchorWithOffsetToAnchor:", axis_anchor_offset as usize),
                (
                    "constraintEqualToSystemSpacingAfterAnchor:multiplier:",
                    anchor_equal_system_spacing as usize,
                ),
                (
                    "constraintGreaterThanOrEqualToSystemSpacingAfterAnchor:multiplier:",
                    anchor_greater_system_spacing as usize,
                ),
                (
                    "constraintLessThanOrEqualToSystemSpacingAfterAnchor:multiplier:",
                    anchor_less_system_spacing as usize,
                ),
            ],
        );
    }

    let y_axis = runtime::class_named("NSLayoutYAxisAnchor");
    if y_axis != 0 {
        methods(
            y_axis,
            &[
                ("anchorWithOffsetToAnchor:", axis_anchor_offset as usize),
                (
                    "constraintEqualToSystemSpacingBelowAnchor:multiplier:",
                    anchor_equal_system_spacing as usize,
                ),
                (
                    "constraintGreaterThanOrEqualToSystemSpacingBelowAnchor:multiplier:",
                    anchor_greater_system_spacing as usize,
                ),
                (
                    "constraintLessThanOrEqualToSystemSpacingBelowAnchor:multiplier:",
                    anchor_less_system_spacing as usize,
                ),
            ],
        );
    }
}

fn register_color_and_image() {
    let color = runtime::class_named("UIColor");
    if color != 0 {
        class_methods(
            color,
            &[
                ("colorWithRed:green:blue:alpha:exposure:", color_with_exposure as usize),
                (
                    "colorWithRed:green:blue:alpha:linearExposure:",
                    color_with_linear_exposure as usize,
                ),
            ],
        );
        methods(
            color,
            &[
                ("initWithDynamicProvider:", color_init_dynamic_provider as usize),
                ("initWithRed:green:blue:alpha:exposure:", color_init_exposure as usize),
                (
                    "initWithRed:green:blue:alpha:linearExposure:",
                    color_init_linear_exposure as usize,
                ),
                ("colorByApplyingContentHeadroom:", color_applying_headroom as usize),
                ("colorWithProminence:", color_with_prominence as usize),
                ("prominence", color_prominence as usize),
                ("linearExposure", color_linear_exposure as usize),
                ("standardDynamicRangeColor", color_standard_range as usize),
                ("accessibilityName", color_accessibility_name as usize),
            ],
        );
    }

    let image = runtime::class_named("UIImage");
    if image != 0 {
        class_methods(
            image,
            &[
                ("actionsImage", image_actions as usize),
                ("checkmarkImage", image_checkmark as usize),
                ("strokedCheckmarkImage", image_checkmark as usize),
                ("removeImage", image_remove as usize),
            ],
        );
        methods(
            image,
            &[("imageRestrictedToStandardDynamicRange", return_self as usize)],
        );
    }
}

extern "C" fn return_self(this: Id, _: Sel) -> Id {
    this
}

extern "C" fn attributed_with_attachment_attributes(class: Class, _: Sel, attachment: Id, attributes: Id) -> Id {
    let mut pairs = if attributes != 0 {
        collections::dictionary_pairs(attributes)
    } else {
        Vec::new()
    };
    pairs.push((string::make("NSAttachment"), attachment));
    let combined = collections::dictionary_from(&pairs);
    let marker = string::hand_out("\u{FFFC}");
    let instance = runtime::send(
        runtime::alloc_instance(class),
        "initWithString:attributes:",
        &[marker, combined],
    );
    counted::autorelease(instance)
}

extern "C" fn attributed_init_file_url(
    this: Id,
    _: Sel,
    url: Id,
    options: Id,
    document_attributes: usize,
    error_out: usize,
) -> Id {
    runtime::send(
        this,
        "initWithURL:options:documentAttributes:error:",
        &[url, options, document_attributes, error_out],
    )
}

extern "C" fn mutable_read_file_url(
    this: Id,
    _: Sel,
    url: Id,
    options: Id,
    document_attributes: usize,
    error_out: usize,
) -> bool {
    runtime::send(
        this,
        "readFromURL:options:documentAttributes:error:",
        &[url, options, document_attributes, error_out],
    ) & 0xFF
        != 0
}

extern "C" fn attributed_contains_attachments(this: Id, _: Sel, range: Range) -> bool {
    let text = string::get(runtime::send(this, "string", &[]));
    let units: Vec<u16> = text.encode_utf16().collect();
    let start = range.location.min(units.len());
    let end = start.saturating_add(range.length).min(units.len());
    units[start..end].contains(&0xFFFC)
}

extern "C" fn coder_encode_directional_insets(this: Id, _: Sel, insets: Insets, key: Id) {
    let text = string::hand_out(&format!(
        "{{{}, {}, {}, {}}}",
        insets.top, insets.left, insets.bottom, insets.right
    ));
    runtime::send(this, "encodeObject:forKey:", &[text, key]);
}

extern "C" fn coder_decode_directional_insets(this: Id, _: Sel, key: Id) -> Insets {
    let object = runtime::send(this, "decodeObjectForKey:", &[key]);
    if object == 0 {
        return Insets::default();
    }
    let text = string::get(object);
    let trimmed = text.trim_matches(|character| character == '{' || character == '}');
    let parts: Vec<f64> = trimmed
        .split(',')
        .filter_map(|piece| piece.trim().parse::<f64>().ok())
        .collect();
    if parts.len() == 4 {
        Insets {
            top: parts[0],
            left: parts[1],
            bottom: parts[2],
            right: parts[3],
        }
    } else {
        Insets::default()
    }
}

extern "C" fn axis_anchor_offset(_this: Id, _: Sel, _other: Id) -> Id {
    let dimension = runtime::class_named("NSLayoutDimension");
    if dimension != 0 {
        counted::autorelease(runtime::send(runtime::alloc_instance(dimension), "init", &[]))
    } else {
        0
    }
}

fn system_spacing_constraint(this: Id, selector_name: &str, other: Id, multiplier: f64) -> Id {
    let selector = runtime::sel(selector_name);
    match runtime::imp_for(this, selector) {
        Some(implementation) => {
            let method: extern "C" fn(Id, Sel, Id, f64) -> Id = unsafe { std::mem::transmute(implementation) };
            method(this, selector, other, SYSTEM_SPACING * multiplier)
        }
        None => 0,
    }
}

extern "C" fn anchor_equal_system_spacing(this: Id, _: Sel, other: Id, multiplier: f64) -> Id {
    system_spacing_constraint(this, "constraintEqualToAnchor:constant:", other, multiplier)
}

extern "C" fn anchor_greater_system_spacing(this: Id, _: Sel, other: Id, multiplier: f64) -> Id {
    system_spacing_constraint(
        this,
        "constraintGreaterThanOrEqualToAnchor:constant:",
        other,
        multiplier,
    )
}

extern "C" fn anchor_less_system_spacing(this: Id, _: Sel, other: Id, multiplier: f64) -> Id {
    system_spacing_constraint(this, "constraintLessThanOrEqualToAnchor:constant:", other, multiplier)
}

extern "C" fn color_init_dynamic_provider(this: Id, _: Sel, provider: usize) -> Id {
    if provider != 0 {
        let current = runtime::send(runtime::class_named("UITraitCollection"), "currentTraitCollection", &[]);
        let invoke: extern "C" fn(usize, Id) -> Id =
            unsafe { std::mem::transmute((*(provider as *const BlockHeader)).invoke) };
        let resolved = invoke(provider, current);
        if resolved != 0 {
            return counted::retain(resolved);
        }
    }
    this
}

extern "C" fn color_with_exposure(
    class: Class,
    _: Sel,
    red: f64,
    green: f64,
    blue: f64,
    alpha: f64,
    exposure: f64,
) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(color_init_exposure(instance, 0, red, green, blue, alpha, exposure))
}

extern "C" fn color_with_linear_exposure(
    class: Class,
    _: Sel,
    red: f64,
    green: f64,
    blue: f64,
    alpha: f64,
    linear_exposure: f64,
) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(color_init_linear_exposure(
        instance,
        0,
        red,
        green,
        blue,
        alpha,
        linear_exposure,
    ))
}

extern "C" fn color_init_exposure(this: Id, _: Sel, red: f64, green: f64, blue: f64, alpha: f64, exposure: f64) -> Id {
    color_init_linear_exposure(this, 0, red, green, blue, alpha, exposure.exp2())
}

extern "C" fn color_init_linear_exposure(
    this: Id,
    _: Sel,
    red: f64,
    green: f64,
    blue: f64,
    alpha: f64,
    linear_exposure: f64,
) -> Id {
    let selector = runtime::sel("initWithRed:green:blue:alpha:");
    let initialized = match runtime::imp_for(this, selector) {
        Some(implementation) => {
            let method: extern "C" fn(Id, Sel, f64, f64, f64, f64) -> Id =
                unsafe { std::mem::transmute(implementation) };
            method(this, selector, red, green, blue, alpha)
        }
        None => this,
    };
    property_set(initialized, "uiColorLinearExposure", linear_exposure.max(1.0).to_bits());
    initialized
}

extern "C" fn color_applying_headroom(this: Id, _: Sel, headroom: f64) -> Id {
    let copy = runtime::send(this, "copy", &[]);
    property_set(copy, "uiColorLinearExposure", headroom.max(1.0).to_bits());
    counted::autorelease(copy)
}

extern "C" fn color_with_prominence(this: Id, _: Sel, prominence: isize) -> Id {
    let copy = runtime::send(this, "copy", &[]);
    property_set(copy, "uiColorProminence", prominence as u64);
    counted::autorelease(copy)
}

extern "C" fn color_prominence(this: Id, _: Sel) -> isize {
    property_get(this, "uiColorProminence").unwrap_or(0) as isize
}

extern "C" fn color_linear_exposure(this: Id, _: Sel) -> f64 {
    property_get(this, "uiColorLinearExposure").map_or(1.0, f64::from_bits)
}

extern "C" fn color_standard_range(this: Id, _: Sel) -> Id {
    if let Some([red, green, blue, alpha]) = color_rgba(this) {
        let clamped = make_color([
            red.clamp(0.0, 1.0),
            green.clamp(0.0, 1.0),
            blue.clamp(0.0, 1.0),
            alpha.clamp(0.0, 1.0),
        ]);
        let color = runtime::send(runtime::class_named("UIColor"), "colorWithCGColor:", &[clamped]);
        counted::release(clamped);
        return color;
    }
    this
}

extern "C" fn color_accessibility_name(this: Id, _: Sel) -> Id {
    if let Some([red, green, blue, _]) = color_rgba(this) {
        let label = if red > 0.8 && green > 0.8 && blue > 0.8 {
            "white"
        } else if red < 0.2 && green < 0.2 && blue < 0.2 {
            "black"
        } else if red >= green && red >= blue {
            "red"
        } else if green >= red && green >= blue {
            "green"
        } else {
            "blue"
        };
        return string::hand_out(label);
    }
    string::hand_out("color")
}

fn system_badge(symbol_name: &str) -> Id {
    let image = runtime::send(
        runtime::class_named("UIImage"),
        "systemImageNamed:",
        &[string::hand_out(symbol_name)],
    );
    if image != 0 {
        image
    } else {
        counted::autorelease(runtime::send(
            runtime::alloc_instance(runtime::class_named("UIImage")),
            "init",
            &[],
        ))
    }
}

extern "C" fn image_actions(_class: Class, _: Sel) -> Id {
    system_badge("ellipsis.circle")
}

extern "C" fn image_checkmark(_class: Class, _: Sel) -> Id {
    system_badge("checkmark.circle.fill")
}

extern "C" fn image_remove(_class: Class, _: Sel) -> Id {
    system_badge("minus.circle.fill")
}
