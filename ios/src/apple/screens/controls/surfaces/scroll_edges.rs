//! `UIScrollEdgeEffect` and `UIScrollEdgeElementContainerInteraction`: fading edges under bars and controls.
//!
//! Used by `super::register`. Uses `screens::views`, `controls::helpers`, `graphics::{drawing, geometry,
//! layers}`, `core_data`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: the classes, the scroll view's four effects, the interaction, watching the scrolling,
//! and drawing the fade.
//!
//! A scroll view's own edge fades where its safe area covers content; an interaction fades behind its view.
//! In the newer looks every scroll view fades so once it scrolls (`scrolled`).

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::super::helpers::{get_id, new_object};
use super::super::scroll_bars;
use super::glass::with_alpha;
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::color_rgba;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::Insets;
use crate::apple::screens::views::{view_state, window_of};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Flag, Strong, Weak, Whole as Number};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `UIScrollEdgeEffectStyle` kinds, kept on the style objects.
const HARD: u64 = 2;
/// How far past its element a soft fade reaches.
const FEATHER: f64 = 24.0;
/// `UIRectEdge` bits, in the order the four effects are kept: top, left, bottom, right.
const EDGES: [(usize, &str, &str); 4] = [
    (1, "topEdgeEffect", "edgeTop"),
    (2, "leftEdgeEffect", "edgeLeft"),
    (4, "bottomEdgeEffect", "edgeBottom"),
    (8, "rightEdgeEffect", "edgeRight"),
];
const LINK: &str = "edgeEffectLink";
const FADES: [&str; 4] = ["edgeFadeTop", "edgeFadeLeft", "edgeFadeBottom", "edgeFadeRight"];
const INTERACTION_FADE: &str = "interactionFade";
/// What a fade's layer remembers: the view it lies above, its place in depth, its colors and whether it shows.
const SEATED: &str = "fadeAbove";
const DEPTH: &str = "fadeDepth";
const SHADE: &str = "fadeShade";
const HIDDEN: &str = "fadeHidden";

const CLASSES: &[Described] = &[
    Described {
        name: "UIScrollEdgeEffectStyle",
        ..BARE
    },
    Described {
        name: "UIScrollEdgeEffect",
        properties: &[("style", Strong), ("hidden", Flag(false))],
        ..BARE
    },
    Described {
        name: "UIScrollEdgeElementContainerInteraction",
        properties: &[("scrollView", Weak), ("view", Weak), ("edge", Number(1))],
        ..BARE
    },
];

/// The interactions that fade behind their views for each scroll view.
static ELEMENTS: Mutex<Option<HashMap<Id, Vec<Id>>>> = Mutex::new(None);

fn elements() -> MutexGuard<'static, Option<HashMap<Id, Vec<Id>>>> {
    ELEMENTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    runtime::on_object_finished(forget);
    describe(CLASSES);
    let style = runtime::class_named("UIScrollEdgeEffectStyle");
    class_methods(
        style,
        &[
            ("automaticStyle", automatic_style as usize),
            ("softStyle", soft_style as usize),
            ("hardStyle", hard_style as usize),
        ],
    );
    let scroll = runtime::class_named("UIScrollView");
    methods(
        scroll,
        &[
            ("topEdgeEffect", top_effect as usize),
            ("leftEdgeEffect", left_effect as usize),
            ("bottomEdgeEffect", bottom_effect as usize),
            ("rightEdgeEffect", right_effect as usize),
            ("_edgeEffects:", follow as usize),
        ],
    );
    methods(
        runtime::class_named("UIScrollEdgeElementContainerInteraction"),
        &[
            ("setScrollView:", set_scroll_view as usize),
            ("willMoveToView:", will_move as usize),
            ("didMoveToView:", did_move as usize),
        ],
    );
}

fn style_numbered(kind: u64) -> Id {
    static MADE: Mutex<[Id; 3]> = Mutex::new([0; 3]);
    let mut made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let place = (kind as usize).min(2);
    if made[place] == 0 {
        made[place] = new_object("UIScrollEdgeEffectStyle");
        property_set(made[place], "edgeStyleKind", kind);
    }
    made[place]
}

extern "C" fn automatic_style(_: Class, _: Sel) -> Id {
    style_numbered(0)
}

extern "C" fn soft_style(_: Class, _: Sel) -> Id {
    style_numbered(1)
}

extern "C" fn hard_style(_: Class, _: Sel) -> Id {
    style_numbered(HARD)
}

// ----- The scroll view's own -----

fn effect_at(scroll: Id, place: usize) -> Id {
    let key = EDGES[place].2;
    let known = get_id(scroll, key);
    if known != 0 {
        return known;
    }
    let made = new_object("UIScrollEdgeEffect");
    runtime::send(made, "setStyle:", &[style_numbered(0)]);
    property_set_object(scroll, key, made);
    counted::release(made);
    watch(scroll);
    made
}

extern "C" fn top_effect(this: Id, _: Sel) -> Id {
    effect_at(this, 0)
}

extern "C" fn left_effect(this: Id, _: Sel) -> Id {
    effect_at(this, 1)
}

extern "C" fn bottom_effect(this: Id, _: Sel) -> Id {
    effect_at(this, 2)
}

extern "C" fn right_effect(this: Id, _: Sel) -> Id {
    effect_at(this, 3)
}

// ----- The interaction -----

extern "C" fn set_scroll_view(this: Id, _: Sel, scroll: Id) {
    let old = property_get(this, "scrollView").unwrap_or(0) as Id;
    if old == scroll {
        return;
    }
    if let Some(list) = elements().as_mut().and_then(|all| all.get_mut(&old)) {
        list.retain(|&one| one != this);
    }
    property_set(this, "scrollView", scroll as u64);
    if scroll != 0 {
        elements()
            .get_or_insert_with(HashMap::new)
            .entry(scroll)
            .or_default()
            .push(this);
        watch(scroll);
    }
}

extern "C" fn will_move(this: Id, _: Sel, view: Id) {
    if view == 0 {
        drop_fade(this, INTERACTION_FADE);
    }
}

extern "C" fn did_move(this: Id, _: Sel, view: Id) {
    property_set(this, "view", view as u64);
}

// ----- Following the scrolling -----

fn watch(scroll: Id) {
    if get_id(scroll, LINK) != 0 {
        return;
    }
    let class = runtime::class_named("CADisplayLink");
    let link = runtime::send(
        class,
        "displayLinkWithTarget:selector:",
        &[scroll, runtime::sel("_edgeEffects:")],
    );
    let run_loop = runtime::send(runtime::class_named("NSRunLoop"), "mainRunLoop", &[]);
    let mode = string::hand_out("kCFRunLoopCommonModes");
    runtime::send(link, "addToRunLoop:forMode:", &[run_loop, mode]);
    property_set_object(scroll, LINK, link);
}

/// Whether content lies past each edge: top, left, bottom, right.
fn beyond(scroll: Id) -> [bool; 4] {
    let offset = ask::<Point>(scroll, "contentOffset");
    let content = ask::<Size>(scroll, "contentSize");
    let inset = ask::<Insets>(scroll, "adjustedContentInset");
    let size = view_state(scroll).frame.size;
    [
        offset.y > -inset.top + 0.5,
        offset.x > -inset.left + 0.5,
        offset.y + size.height < content.height + inset.bottom - 0.5,
        offset.x + size.width < content.width + inset.right - 0.5,
    ]
}

/// The colour behind a scroll view, which its edges fade into.
fn behind_color(view: Id) -> Id {
    let mut current = view;
    for _ in 0..32 {
        if current == 0 {
            break;
        }
        let color = runtime::send(current, "backgroundColor", &[]);
        if color != 0 {
            let cg_color = runtime::send(color, "CGColor", &[]);
            if color_rgba(cg_color).is_some_and(|rgba| rgba[3] > 0.5) {
                return color;
            }
        }
        current = view_state(current).superview;
    }
    runtime::send(runtime::class_named("UIColor"), "systemBackgroundColor", &[])
}

extern "C" fn follow(this: Id, _: Sel, _link: Id) {
    update(this);
}

/// The newer looks fade the covered edges of every scroll view, also one the app never asked about.
///
/// Told of each scroll, so that no display link has to keep such a view alive.
pub(in crate::apple::screens::controls) fn scrolled(scroll: Id) {
    if newer_looks() && get_id(scroll, LINK) == 0 {
        update(scroll);
    }
}

fn update(this: Id) {
    if window_of(this) == 0 {
        return;
    }
    let under = beyond(this);
    let offset = ask::<Point>(this, "contentOffset");
    let size = view_state(this).frame.size;
    let insets = ask::<Insets>(this, "safeAreaInsets");
    let covered = [insets.top, insets.left, insets.bottom, insets.right];
    for (place, &fade_key) in FADES.iter().enumerate() {
        let effect = get_id(this, EDGES[place].2);
        let hidden = effect != 0 && property_get(effect, "hidden").unwrap_or(0) != 0;
        // Only the covered strip is faded: past it an app lays out what it shows over its content.
        let reach = covered[place];
        if hidden || reach <= 0.0 || !under[place] {
            hide_fade(get_id(this, fade_key));
            continue;
        }
        let hard = effect != 0 && style_kind(effect) == HARD;
        let area = match place {
            0 => Rect::new(offset.x, offset.y, size.width, reach),
            1 => Rect::new(offset.x, offset.y, reach, size.height),
            2 => Rect::new(offset.x, offset.y + size.height - reach, size.width, reach),
            _ => Rect::new(offset.x + size.width - reach, offset.y, reach, size.height),
        };
        show_own_fade(this, fade_key, area, place, hard);
    }
    let list = elements()
        .as_ref()
        .and_then(|all| all.get(&this))
        .cloned()
        .unwrap_or_default();
    for interaction in list {
        follow_element(this, interaction, under);
    }
}

fn style_kind(effect: Id) -> u64 {
    let style = get_id(effect, "style");
    property_get(style, "edgeStyleKind").unwrap_or(0)
}

/// Fades behind the view of an interaction while the scroll view's content passes under it.
fn follow_element(scroll: Id, interaction: Id, under: [bool; 4]) {
    let view = property_get(interaction, "view").unwrap_or(0) as Id;
    let edge = property_get(interaction, "edge").unwrap_or(1) as usize;
    let place = EDGES.iter().position(|(bit, _, _)| edge & bit != 0).unwrap_or(0);
    let effect = get_id(scroll, EDGES[place].2);
    let hidden = effect != 0 && property_get(effect, "hidden").unwrap_or(0) != 0;
    if view == 0 || hidden || !under[place] {
        return drop_fade(interaction, INTERACTION_FADE);
    }
    let size = view_state(view).frame.size;
    let hard = effect != 0 && style_kind(effect) == HARD;
    let extra = if hard { 0.0 } else { FEATHER };
    let area = match place {
        0 => Rect::new(0.0, 0.0, size.width, size.height + extra),
        1 => Rect::new(0.0, 0.0, size.width + extra, size.height),
        2 => Rect::new(0.0, -extra, size.width, size.height + extra),
        _ => Rect::new(-extra, 0.0, size.width + extra, size.height),
    };
    show_element_fade(interaction, view, area, place, hard);
}

// ----- Drawing -----

fn drop_fade(owner: Id, key: &'static str) {
    let layer = get_id(owner, key);
    if layer != 0 {
        runtime::send(layer, "removeFromSuperlayer", &[]);
        property_set_object(owner, key, 0);
    }
}

/// The scroll view's own fade at one edge, over the content that scrolls and under what lies over it.
///
/// The layer is kept while nothing is under the edge, so that views added later stay above it.
fn show_own_fade(scroll: Id, key: &'static str, area: Rect, place: usize, hard: bool) {
    let mut layer = get_id(scroll, key);
    if layer == 0 {
        layer = gradient_layer(place);
        property_set_object(scroll, key, layer);
        let views = &view_state(scroll).subviews;
        let top = views.iter().rev().find(|&&view| !scroll_bars::is_bar(scroll, view));
        seat(scroll, layer, top.copied().unwrap_or(0));
    }
    // A table or a collection adds rows while it scrolls: the fade goes above the last of them.
    let (content, depth) = rows_of(scroll);
    let views = view_state(scroll).subviews.clone();
    let at = |wanted: Id| views.iter().position(|&view| view == wanted);
    let below = property_get(layer, SEATED).unwrap_or(0) as Id;
    if content != 0 && at(content) > at(below) {
        seat(scroll, layer, content);
    }
    if property_get(layer, DEPTH) != Some(depth.to_bits()) {
        property_set(layer, DEPTH, depth.to_bits());
        send_struct(layer, "setZPosition:", depth);
    }
    dress(layer, area, behind_color(scroll), hard);
}

/// Puts `layer` just above the subview `view` of `scroll`, or behind everything for none.
fn seat(scroll: Id, layer: Id, view: Id) {
    let parent = runtime::send(scroll, "layer", &[]);
    runtime::send(layer, "removeFromSuperlayer", &[]);
    if view == 0 {
        runtime::send(parent, "insertSublayer:atIndex:", &[layer, 0]);
    } else {
        let below = runtime::send(view, "layer", &[]);
        runtime::send(parent, "insertSublayer:above:", &[layer, below]);
    }
    property_set(layer, SEATED, view as u64);
}

/// The last of the rows a table or collection put into `scroll` (0 for none), and their highest place in depth.
fn rows_of(scroll: Id) -> (Id, f64) {
    let rows = get_id(scroll, "insetContainer");
    let collected = runtime::class_named("UICollectionReusableView");
    let mut last = 0;
    let mut depth = 0.0_f64;
    // A copy, since asking a view's layer is a message.
    for view in view_state(scroll).subviews.clone() {
        let is_collected = runtime::is_kind_of(view, collected);
        if view == rows || is_collected {
            last = view;
        }
        if is_collected {
            depth = depth.max(ask::<f64>(runtime::send(view, "layer", &[]), "zPosition"));
        }
    }
    (last, depth)
}

/// The fade behind the view of an interaction.
fn show_element_fade(interaction: Id, view: Id, area: Rect, place: usize, hard: bool) {
    let layer = match get_id(interaction, INTERACTION_FADE) {
        0 => {
            let made = gradient_layer(place);
            let parent = runtime::send(view, "layer", &[]);
            runtime::send(parent, "insertSublayer:atIndex:", &[made, 0]);
            property_set_object(interaction, INTERACTION_FADE, made);
            made
        }
        layer => layer,
    };
    dress(layer, area, behind_color(view), hard);
}

/// A gradient running inward from the edge numbered `place`.
fn gradient_layer(place: usize) -> Id {
    let made = runtime::send(runtime::class_named("CAGradientLayer"), "layer", &[]);
    let (start, end) = match place {
        0 => ((0.5, 0.0), (0.5, 1.0)),
        1 => ((0.0, 0.5), (1.0, 0.5)),
        2 => ((0.5, 1.0), (0.5, 0.0)),
        _ => ((1.0, 0.5), (0.0, 0.5)),
    };
    send_struct(made, "setStartPoint:", Point { x: start.0, y: start.1 });
    send_struct(made, "setEndPoint:", Point { x: end.0, y: end.1 });
    made
}

fn hide_fade(layer: Id) {
    if layer != 0 && property_get(layer, HIDDEN) != Some(1) {
        property_set(layer, HIDDEN, 1);
        runtime::send(layer, "setHidden:", &[1]);
    }
}

/// Puts the fade at `area`, and gives it new colors only when the ground behind or the style changed.
fn dress(layer: Id, area: Rect, color: Id, hard: bool) {
    if property_get(layer, HIDDEN) == Some(1) {
        property_set(layer, HIDDEN, 0);
        runtime::send(layer, "setHidden:", &[0]);
    }
    send_struct(layer, "setFrame:", area);
    let rgba = color_rgba(runtime::send(color, "CGColor", &[])).unwrap_or_default();
    let shade = rgba.iter().fold(u64::from(hard), |packed, part| {
        (packed << 8) | (part.clamp(0.0, 1.0) * 255.0).round() as u64
    });
    if property_get(layer, SHADE) == Some(shade) {
        return;
    }
    property_set(layer, SHADE, shade);
    let solid = if hard { 0.96 } else { 0.9 };
    let strong = runtime::send(with_alpha(color, solid), "CGColor", &[]);
    let gone = if hard {
        strong
    } else {
        runtime::send(with_alpha(color, 0.0), "CGColor", &[])
    };
    let colors = collections::array_autoreleased(&[strong, gone]);
    runtime::send(layer, "setColors:", &[colors]);
}

fn forget(object: Id) {
    if let Some(all) = elements().as_mut() {
        all.remove(&object);
        all.values_mut().for_each(|list| list.retain(|&one| one != object));
    }
}
