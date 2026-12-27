//! `UIBarAppearance` and its kin: how navigation bars, toolbars, tab bars and their items look.
//!
//! Used by `controls::register`; `looks` is read by the code that draws the bars. Uses `shared::{counted,
//! described, object, properties}`, `controls::bar_items`, `core_data::collections` and `apple_objects::runtime`.
//!
//! Each class keeps its settings as properties; the objects within (buttons, item states) are parts made
//! when first asked for and copied with their owner. Bars copy an appearance when it is set.
//!
//! Main parts, in order: the tables, `register`, defaults and parts, copying and coding, and the bars'
//! own appearance properties.

mod looks;

pub(super) use looks::{
    background_color, button_look, button_state, edge_color, object, of, tab_state, title_look, Button, Part,
};

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Pair, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object, stored_properties};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIBlurEffectStyleSystemChromeMaterial`, the frosted look of a bar.
const CHROME_MATERIAL: usize = 10;

const TABLES: &[Described] = &[
    Described {
        name: "UIBarButtonItemStateAppearance",
        properties: &[
            ("titleTextAttributes", Copied),
            ("titlePositionAdjustment", Pair("titlePositionVertical")),
            ("backgroundImage", Strong),
            ("backgroundImagePositionAdjustment", Pair("backgroundImageVertical")),
        ],
        ..BARE
    },
    Described {
        name: "UIBarButtonItemAppearance",
        ..BARE
    },
    Described {
        name: "UITabBarItemStateAppearance",
        properties: &[
            ("titleTextAttributes", Copied),
            ("titlePositionAdjustment", Pair("titlePositionVertical")),
            ("iconColor", Strong),
            ("badgeBackgroundColor", Strong),
            ("badgeTextAttributes", Copied),
            ("badgePositionAdjustment", Pair("badgePositionVertical")),
            ("badgeTitlePositionAdjustment", Pair("badgeTitleVertical")),
        ],
        ..BARE
    },
    Described {
        name: "UITabBarItemAppearance",
        ..BARE
    },
    Described {
        name: "UIBarAppearance",
        properties: &[
            ("backgroundEffect", Copied),
            ("backgroundColor", Strong),
            ("backgroundImage", Strong),
            ("backgroundImageContentMode", Whole(0)),
            ("shadowColor", Strong),
            ("shadowImage", Strong),
        ],
        ..BARE
    },
    Described {
        name: "UINavigationBarAppearance",
        parent: "UIBarAppearance",
        properties: &[
            ("titleTextAttributes", Copied),
            ("titlePositionAdjustment", Pair("titlePositionVertical")),
            ("largeTitleTextAttributes", Copied),
            ("subtitleTextAttributes", Copied),
            ("largeSubtitleTextAttributes", Copied),
            ("backIndicatorImage", Strong),
            ("backIndicatorTransitionMaskImage", Strong),
        ],
        ..BARE
    },
    Described {
        name: "UIToolbarAppearance",
        parent: "UIBarAppearance",
        ..BARE
    },
    Described {
        name: "UITabBarAppearance",
        parent: "UIBarAppearance",
        properties: &[
            ("selectionIndicatorTintColor", Strong),
            ("selectionIndicatorImage", Strong),
            ("stackedItemPositioning", Whole(0)),
            ("stackedItemWidth", Real(0.0)),
            ("stackedItemSpacing", Real(0.0)),
        ],
        ..BARE
    },
];

/// Generates the getter and setter of a part: made of `$class` when first asked for, copied when set.
macro_rules! part {
    ($get:ident, $set:ident, $key:ident, $class:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> Id {
            made_part(this, $key, $class)
        }
        extern "C" fn $set(this: Id, _: Sel, value: Id) {
            keep_copy(this, $key, value);
        }
    };
}

const NORMAL: &str = "normalPart";
const HIGHLIGHTED: &str = "highlightedPart";
const SELECTED: &str = "selectedPart";
const DISABLED: &str = "disabledPart";
const FOCUSED: &str = "focusedPart";
const BUTTON: &str = "buttonPart";
const PROMINENT: &str = "prominentButtonPart";
const DONE: &str = "doneButtonPart";
const BACK: &str = "backButtonPart";
const STACKED: &str = "stackedPart";
const INLINE: &str = "inlinePart";
const COMPACT_INLINE: &str = "compactInlinePart";
const PARTS: &[&str] = &[
    NORMAL,
    HIGHLIGHTED,
    SELECTED,
    DISABLED,
    FOCUSED,
    BUTTON,
    PROMINENT,
    DONE,
    BACK,
    STACKED,
    INLINE,
    COMPACT_INLINE,
];

part!(normal, set_normal, NORMAL, "UIBarButtonItemStateAppearance");
part!(
    highlighted,
    set_highlighted,
    HIGHLIGHTED,
    "UIBarButtonItemStateAppearance"
);
part!(disabled, set_disabled, DISABLED, "UIBarButtonItemStateAppearance");
part!(focused, set_focused, FOCUSED, "UIBarButtonItemStateAppearance");
part!(tab_normal, set_tab_normal, NORMAL, "UITabBarItemStateAppearance");
part!(tab_selected, set_tab_selected, SELECTED, "UITabBarItemStateAppearance");
part!(tab_disabled, set_tab_disabled, DISABLED, "UITabBarItemStateAppearance");
part!(tab_focused, set_tab_focused, FOCUSED, "UITabBarItemStateAppearance");
part!(button, set_button, BUTTON, "UIBarButtonItemAppearance");
part!(prominent, set_prominent, PROMINENT, "UIBarButtonItemAppearance");
part!(done, set_done, DONE, "UIBarButtonItemAppearance");
part!(back, set_back, BACK, "UIBarButtonItemAppearance");
part!(stacked, set_stacked, STACKED, "UITabBarItemAppearance");
part!(inline_layout, set_inline_layout, INLINE, "UITabBarItemAppearance");
part!(
    compact_inline,
    set_compact_inline,
    COMPACT_INLINE,
    "UITabBarItemAppearance"
);

/// Registers the appearance classes and the bars' appearance properties; after `bars`.
pub(super) fn register() {
    describe(TABLES);
    let copying: (&str, usize) = ("copyWithZone:", copy as usize);
    for name in ["UIBarButtonItemStateAppearance", "UITabBarItemStateAppearance"] {
        methods(runtime::class_named(name), &[copying]);
    }
    methods(
        runtime::class_named("UIBarButtonItemAppearance"),
        &[
            ("init", item_init as usize),
            ("initWithStyle:", item_init_style as usize),
            ("configureWithDefaultForStyle:", item_configure as usize),
            ("normal", normal as usize),
            ("setNormal:", set_normal as usize),
            ("highlighted", highlighted as usize),
            ("setHighlighted:", set_highlighted as usize),
            ("disabled", disabled as usize),
            ("setDisabled:", set_disabled as usize),
            ("focused", focused as usize),
            ("setFocused:", set_focused as usize),
            copying,
        ],
    );
    methods(
        runtime::class_named("UITabBarItemAppearance"),
        &[
            ("init", item_init as usize),
            ("initWithStyle:", item_init_style as usize),
            ("configureWithDefaultForStyle:", item_configure as usize),
            ("normal", tab_normal as usize),
            ("setNormal:", set_tab_normal as usize),
            ("selected", tab_selected as usize),
            ("setSelected:", set_tab_selected as usize),
            ("disabled", tab_disabled as usize),
            ("setDisabled:", set_tab_disabled as usize),
            ("focused", tab_focused as usize),
            ("setFocused:", set_tab_focused as usize),
            copying,
        ],
    );
    methods(
        runtime::class_named("UIBarAppearance"),
        &[
            ("init", bar_init as usize),
            ("initWithIdiom:", bar_init_idiom as usize),
            ("initWithBarAppearance:", bar_init_copy as usize),
            ("initWithCoder:", bar_init_coder as usize),
            ("encodeWithCoder:", encode as usize),
            ("idiom", idiom as usize),
            ("configureWithDefaultBackground", default_background as usize),
            ("configureWithOpaqueBackground", opaque_background as usize),
            ("configureWithTransparentBackground", transparent_background as usize),
            copying,
        ],
    );
    let buttons: [(&str, usize); 4] = [
        ("buttonAppearance", button as usize),
        ("setButtonAppearance:", set_button as usize),
        ("prominentButtonAppearance", prominent as usize),
        ("setProminentButtonAppearance:", set_prominent as usize),
    ];
    let done_button: [(&str, usize); 2] = [
        ("doneButtonAppearance", done as usize),
        ("setDoneButtonAppearance:", set_done as usize),
    ];
    for name in ["UINavigationBarAppearance", "UIToolbarAppearance"] {
        methods(runtime::class_named(name), &buttons);
        methods(runtime::class_named(name), &done_button);
    }
    methods(
        runtime::class_named("UINavigationBarAppearance"),
        &[
            ("backButtonAppearance", back as usize),
            ("setBackButtonAppearance:", set_back as usize),
            ("setBackIndicatorImage:transitionMaskImage:", set_indicator as usize),
        ],
    );
    methods(
        runtime::class_named("UITabBarAppearance"),
        &[
            ("stackedLayoutAppearance", stacked as usize),
            ("setStackedLayoutAppearance:", set_stacked as usize),
            ("inlineLayoutAppearance", inline_layout as usize),
            ("setInlineLayoutAppearance:", set_inline_layout as usize),
            ("compactInlineLayoutAppearance", compact_inline as usize),
            ("setCompactInlineLayoutAppearance:", set_compact_inline as usize),
        ],
    );
    register_bar_properties();
}

// ----- Defaults and parts -----

fn made_part(owner: Id, key: &'static str, class: &str) -> Id {
    if let Some(known) = property_get(owner, key).filter(|&known| known != 0) {
        return known as Id;
    }
    let made = runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[]);
    property_set_object(owner, key, made);
    counted::release(made);
    made
}

/// Keeps a copy of what was set, and has the bars drawn again.
fn keep_copy(owner: Id, key: &'static str, value: Id) {
    let own = match value {
        0 => 0,
        value => runtime::send(value, "copy", &[]),
    };
    property_set_object(owner, key, own);
    counted::release(own);
    super::bar_items::changed();
}

extern "C" fn item_init(this: Id, _: Sel) -> Id {
    this
}

/// The style only says which defaults the states start from, and ours are all empty.
extern "C" fn item_init_style(this: Id, _: Sel, style: isize) -> Id {
    property_set(this, "appearanceStyle", style as u64);
    this
}

extern "C" fn item_configure(this: Id, _: Sel, style: isize) {
    property_set(this, "appearanceStyle", style as u64);
    for &key in PARTS {
        if property_get(this, key).is_some_and(|part| part != 0) {
            property_set_object(this, key, 0);
        }
    }
    super::bar_items::changed();
}

extern "C" fn bar_init(this: Id, selector: Sel) -> Id {
    default_background(this, selector);
    this
}

extern "C" fn bar_init_idiom(this: Id, selector: Sel, idiom: isize) -> Id {
    default_background(this, selector);
    property_set(this, "idiom", idiom as u64);
    this
}

extern "C" fn idiom(this: Id, _: Sel) -> isize {
    match property_get(this, "idiom") {
        Some(known) => known as isize,
        None => {
            let device = runtime::send(runtime::class_named("UIDevice"), "currentDevice", &[]);
            runtime::send(device, "userInterfaceIdiom", &[]) as isize
        }
    }
}

fn color(name: &str) -> Id {
    runtime::send(runtime::class_named("UIColor"), name, &[])
}

fn fill(this: Id, effect: Id, background: Id, shadow: Id) {
    property_set_object(this, "backgroundEffect", effect);
    property_set_object(this, "backgroundColor", background);
    property_set_object(this, "backgroundImage", 0);
    property_set_object(this, "shadowColor", shadow);
    property_set_object(this, "shadowImage", 0);
    super::bar_items::changed();
}

extern "C" fn default_background(this: Id, _: Sel) {
    let effect = runtime::send(
        runtime::class_named("UIBlurEffect"),
        "effectWithStyle:",
        &[CHROME_MATERIAL],
    );
    fill(this, effect, 0, color("separatorColor"));
}

extern "C" fn opaque_background(this: Id, _: Sel) {
    fill(this, 0, color("systemBackgroundColor"), color("separatorColor"));
}

extern "C" fn transparent_background(this: Id, _: Sel) {
    fill(this, 0, 0, 0);
}

extern "C" fn set_indicator(this: Id, _: Sel, image: Id, mask: Id) {
    property_set_object(this, "backIndicatorImage", image);
    property_set_object(this, "backIndicatorTransitionMaskImage", mask);
    super::bar_items::changed();
}

// ----- Copying and coding -----

/// Gives `made` everything `from` keeps, with copies of its parts.
fn take_over(made: Id, from: Id) {
    for (key, value, held) in stored_properties(from) {
        if PARTS.contains(&key) {
            keep_copy(made, key, value as Id);
        } else if held {
            property_set_object(made, key, value as Id);
        } else {
            property_set(made, key, value);
        }
    }
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::send(this, "class", &[]);
    let made = runtime::alloc_instance(class);
    take_over(made, this);
    made
}

extern "C" fn bar_init_copy(this: Id, selector: Sel, other: Id) -> Id {
    default_background(this, selector);
    if other != 0 {
        take_over(this, other);
    }
    this
}

/// What an archive keeps: the objects set on the appearance, under their property names.
const CODED: &[&str] = &[
    "backgroundEffect",
    "backgroundColor",
    "backgroundImage",
    "shadowColor",
    "shadowImage",
    "titleTextAttributes",
    "largeTitleTextAttributes",
    "subtitleTextAttributes",
    "largeSubtitleTextAttributes",
    "backIndicatorImage",
    "backIndicatorTransitionMaskImage",
    "selectionIndicatorTintColor",
    "selectionIndicatorImage",
];

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    let held = stored_properties(this);
    for &(key, value, is_object) in &held {
        if is_object && (CODED.contains(&key) || PARTS.contains(&key)) {
            runtime::send(coder, "encodeObject:forKey:", &[value as Id, string::hand_out(key)]);
        }
    }
}

extern "C" fn bar_init_coder(this: Id, selector: Sel, coder: Id) -> Id {
    default_background(this, selector);
    for &key in CODED.iter().chain(PARTS) {
        let name = string::hand_out(key);
        if runtime::send(coder, "containsValueForKey:", &[name]) & 0xFF != 0 {
            let value = runtime::send(coder, "decodeObjectForKey:", &[name]);
            property_set_object(this, key, value);
        }
    }
    this
}

/// The attribute dictionary under `key`, or 0 for none or an empty one.
fn attributes_of(owner: Id, key: &'static str) -> Id {
    let attributes = property_get(owner, key).unwrap_or(0) as Id;
    match attributes != 0 && !collections::dictionary_pairs(attributes).is_empty() {
        true => attributes,
        false => 0,
    }
}

// ----- The bars' appearance properties -----

/// Generates a bar's appearance property; `$usual` is what a bar that was given none answers.
macro_rules! bar_property {
    ($get:ident, $set:ident, $key:literal, $usual:expr) => {
        extern "C" fn $get(this: Id, _: Sel) -> Id {
            let known = property_get(this, $key).unwrap_or(0) as Id;
            match (known, $usual) {
                (0, Some(class)) => made_part(this, $key, class),
                _ => known,
            }
        }
        extern "C" fn $set(this: Id, _: Sel, value: Id) {
            keep_copy(this, $key, value);
        }
    };
}

bar_property!(
    nav_standard,
    set_nav_standard,
    "standardAppearance",
    Some("UINavigationBarAppearance")
);
bar_property!(
    tool_standard,
    set_tool_standard,
    "standardAppearance",
    Some("UIToolbarAppearance")
);
bar_property!(
    tab_standard,
    set_tab_standard,
    "standardAppearance",
    Some("UITabBarAppearance")
);
bar_property!(compact_look, set_compact_look, "compactAppearance", None::<&str>);
bar_property!(edge_look, set_edge_look, "scrollEdgeAppearance", None::<&str>);
bar_property!(
    compact_edge_look,
    set_compact_edge_look,
    "compactScrollEdgeAppearance",
    None::<&str>
);

fn register_bar_properties() {
    let edges: [(&str, usize); 2] = [
        ("scrollEdgeAppearance", edge_look as usize),
        ("setScrollEdgeAppearance:", set_edge_look as usize),
    ];
    let compacts: [(&str, usize); 4] = [
        ("compactAppearance", compact_look as usize),
        ("setCompactAppearance:", set_compact_look as usize),
        ("compactScrollEdgeAppearance", compact_edge_look as usize),
        ("setCompactScrollEdgeAppearance:", set_compact_edge_look as usize),
    ];
    for name in ["UINavigationBar", "UIToolbar"] {
        methods(runtime::class_named(name), &edges);
        methods(runtime::class_named(name), &compacts);
    }
    methods(
        runtime::class_named("UINavigationBar"),
        &[
            ("standardAppearance", nav_standard as usize),
            ("setStandardAppearance:", set_nav_standard as usize),
        ],
    );
    methods(
        runtime::class_named("UIToolbar"),
        &[
            ("standardAppearance", tool_standard as usize),
            ("setStandardAppearance:", set_tool_standard as usize),
        ],
    );
    methods(runtime::class_named("UITabBar"), &edges);
    methods(
        runtime::class_named("UITabBar"),
        &[
            ("standardAppearance", tab_standard as usize),
            ("setStandardAppearance:", set_tab_standard as usize),
        ],
    );
    methods(runtime::class_named("UITabBarItem"), &edges);
    methods(
        runtime::class_named("UITabBarItem"),
        &[
            ("standardAppearance", compact_look as usize),
            ("setStandardAppearance:", set_compact_look as usize),
        ],
    );
}
