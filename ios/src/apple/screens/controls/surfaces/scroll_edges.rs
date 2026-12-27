//! `UIScrollEdgeEffect` and `UIScrollEdgeElementContainerInteraction`: fading edges under bars and controls.
//!
//! Used by `super::register`. Uses `screens::views`, `controls::helpers`, `graphics::{drawing, geometry,
//! layers}`, `core_data`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: the classes, the scroll view's four effects, the interaction, watching the scrolling,
//! and drawing the fade.
//!
//! A scroll view's own edge fades where its safe area covers content; an interaction fades behind its view.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::super::helpers::{get_id, new_object};
use super::glass::with_alpha;
use crate::apple::core_data::{collections, string};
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
            if crate::apple::graphics::drawing::color_rgba(cg_color).is_some_and(|rgba| rgba[3] > 0.5) {
                return color;
            }
        }
        current = view_state(current).superview;
    }
    runtime::send(runtime::class_named("UIColor"), "systemBackgroundColor", &[])
}

extern "C" fn follow(this: Id, _: Sel, _link: Id) {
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
        let element = covered[place];
        if hidden || element <= 0.0 || !under[place] {
            drop_fade(this, fade_key);
            continue;
        }
        let hard = effect != 0 && style_kind(effect) == HARD;
        let reach = if hard { element } else { element + FEATHER };
        let area = match place {
            0 => Rect::new(offset.x, offset.y, size.width, reach),
            1 => Rect::new(offset.x, offset.y, reach, size.height),
            2 => Rect::new(offset.x, offset.y + size.height - reach, size.width, reach),
            _ => Rect::new(offset.x + size.width - reach, offset.y, reach, size.height),
        };
        show_fade(this, this, fade_key, area, place, hard, true);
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
    show_fade(interaction, view, INTERACTION_FADE, area, place, hard, false);
}

// ----- Drawing -----

fn drop_fade(owner: Id, key: &'static str) {
    let layer = get_id(owner, key);
    if layer != 0 {
        runtime::send(layer, "removeFromSuperlayer", &[]);
        property_set_object(owner, key, 0);
    }
}

/// The fade at one edge in `view`'s layer, over its content or behind it.
fn show_fade(owner: Id, view: Id, key: &'static str, area: Rect, place: usize, hard: bool, over: bool) {
    let layer = match get_id(owner, key) {
        0 => {
            let made = runtime::send(runtime::class_named("CAGradientLayer"), "layer", &[]);
            let parent = runtime::send(view, "layer", &[]);
            if over {
                runtime::send(parent, "addSublayer:", &[made]);
                send_struct(made, "setZPosition:", 900.0_f64);
            } else {
                runtime::send(parent, "insertSublayer:atIndex:", &[made, 0]);
            }
            property_set_object(owner, key, made);
            made
        }
        layer => layer,
    };
    send_struct(layer, "setFrame:", area);
    let color = behind_color(view);
    let solid = if hard { 0.96 } else { 0.9 };
    let strong = runtime::send(with_alpha(color, solid), "CGColor", &[]);
    let gone = if hard {
        strong
    } else {
        runtime::send(with_alpha(color, 0.0), "CGColor", &[])
    };
    let colors = collections::array_autoreleased(&[strong, gone]);
    runtime::send(layer, "setColors:", &[colors]);
    let (start, end) = match place {
        0 => ((0.5, 0.0), (0.5, 1.0)),
        1 => ((0.0, 0.5), (1.0, 0.5)),
        2 => ((0.5, 1.0), (0.5, 0.0)),
        _ => ((1.0, 0.5), (0.0, 0.5)),
    };
    send_struct(layer, "setStartPoint:", Point { x: start.0, y: start.1 });
    send_struct(layer, "setEndPoint:", Point { x: end.0, y: end.1 });
}

fn forget(object: Id) {
    if let Some(all) = elements().as_mut() {
        all.remove(&object);
        all.values_mut().for_each(|list| list.retain(|&one| one != object));
    }
}
