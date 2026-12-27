//! `UISpringLoadedInteraction`: hovering a dragged item over a view activates it after a pause.
//!
//! Used by `super::{register, carrying}`. Uses `super::super::{control, helpers}`,
//! `screens::touch`, `core_data::{collections, run_loop}`, `graphics::{geometry, layers}`,
//! `shared`, `apple_objects::runtime`, and `apple_system::mach`.
//!
//! Main parts, in order: timing constants and hover state, `register`, `UISpringLoadedInteraction`,
//! context and defaults, control `springLoaded` support, and drag-hover tracking.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use crate::apple::core_data::{collections, run_loop};
use crate::apple::graphics::geometry::Point;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::control::TOUCH_UP_INSIDE;
use crate::apple::screens::controls::helpers::{get_id, tell, OBJECT_INSTANCE_SIZE};
use crate::apple::screens::touch::{hit_test, point_in_view};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const INTERACTION_CLASS: &str = "UISpringLoadedInteraction";
const CONTEXT_CLASS: &str = "_UISpringLoadedInteractionContext";
const DEFAULT_BEHAVIOR_CLASS: &str = "_UISpringLoadedDefaultBehavior";
const DEFAULT_EFFECT_CLASS: &str = "_UISpringLoadedDefaultEffect";

const HANDLER_KEY: &str = "springActivationHandler";
const BUTTON_INTERACTION_KEY: &str = "buttonSpringInteraction";

/// `UISpringLoadedInteractionEffectState` values.
const STATE_INACTIVE: usize = 0;
const STATE_POSSIBLE: usize = 1;
const STATE_ACTIVATING: usize = 2;
const STATE_ACTIVATED: usize = 3;

/// Seconds of drag hover before visual activation and before firing the activation handler.
const ACTIVATING_SECONDS: f64 = 0.35;
const ACTIVATED_SECONDS: f64 = 0.70;
const HIGHLIGHT_ALPHA: f64 = 0.55;

#[derive(Clone, Copy)]
struct ActiveHover {
    interaction: Id,
    context: Id,
    started_at: f64,
    state: usize,
    generation: u64,
}

static ACTIVE_HOVER: Mutex<Option<ActiveHover>> = Mutex::new(None);
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Registers `UISpringLoadedInteraction`, its context/defaults, and control `springLoaded` properties.
pub(super) fn register() {
    runtime::on_object_finished(forget);
    register_context();
    register_defaults();
    let interaction = define_class(INTERACTION_CLASS, "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        interaction,
        &[
            ("initWithActivationHandler:", init_with_handler as usize),
            (
                "initWithInteractionBehavior:interactionEffect:activationHandler:",
                init_full as usize,
            ),
            ("view", view as usize),
            ("interactionBehavior", interaction_behavior as usize),
            ("interactionEffect", interaction_effect as usize),
            ("willMoveToView:", will_move as usize),
            ("didMoveToView:", did_move as usize),
        ],
    );
    for class_name in ["UIButton", "UISegmentedControl", "UIBarButtonItem", "UITableView"] {
        let class = runtime::class_named(class_name);
        if class != 0 {
            methods(
                class,
                &[
                    ("isSpringLoaded", is_spring_loaded as usize),
                    ("springLoaded", is_spring_loaded as usize),
                    ("setSpringLoaded:", set_spring_loaded as usize),
                ],
            );
        }
    }
}

/// Updates spring-loading state while a drag finger hovers over `window` at `finger`.
pub(super) fn hover(window: Id, finger: Point) {
    let found = find_interaction(window, finger);
    let current = *ACTIVE_HOVER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(active) = current {
        if found != Some(active.interaction) {
            cancel();
        } else {
            update_context_point(active.context, finger);
            advance(active.generation);
            return;
        }
    }
    if let Some(interaction) = found {
        begin_hover(interaction, finger);
    }
}

/// Ends any active spring-loading hover without activating it.
pub(super) fn cancel() {
    let removed = ACTIVE_HOVER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take();
    if let Some(active) = removed {
        property_set(active.context, "springState", STATE_INACTIVE as u64);
        notify_effect(active.interaction, active.context);
        notify_behavior_finished(active.interaction);
        counted::release(active.context);
        counted::release(active.interaction);
    }
}

// ----- Class registrations -----

fn register_context() {
    let context = define_class(CONTEXT_CLASS, "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        context,
        &[
            ("state", context_state as usize),
            ("targetView", context_target_view as usize),
            ("setTargetView:", context_set_target_view as usize),
            ("targetItem", context_target_item as usize),
            ("setTargetItem:", context_set_target_item as usize),
            ("locationInView:", context_location_in_view as usize),
        ],
    );
}

fn register_defaults() {
    let behavior = define_class(DEFAULT_BEHAVIOR_CLASS, "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        behavior,
        &[
            ("shouldAllowInteraction:withContext:", allow_always as usize),
            ("interactionDidFinish:", ignore_interaction as usize),
        ],
    );
    let effect = define_class(DEFAULT_EFFECT_CLASS, "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        effect,
        &[("interaction:didChangeWithContext:", default_effect_change as usize)],
    );
}

// ----- UISpringLoadedInteraction -----

fn make_instance(name: &str) -> Id {
    let class = runtime::class_named(name);
    runtime::send(runtime::send(class, "alloc", &[]), "init", &[])
}

extern "C" fn init_with_handler(this: Id, selector: Sel, handler: usize) -> Id {
    init_full(this, selector, 0, 0, handler)
}

extern "C" fn init_full(this: Id, _: Sel, behavior: Id, effect: Id, handler: usize) -> Id {
    let chosen_behavior = if behavior != 0 {
        behavior
    } else {
        counted::autorelease(make_instance(DEFAULT_BEHAVIOR_CLASS))
    };
    let chosen_effect = if effect != 0 {
        effect
    } else {
        counted::autorelease(make_instance(DEFAULT_EFFECT_CLASS))
    };
    property_set_object(this, "interactionBehavior", chosen_behavior);
    property_set_object(this, "interactionEffect", chosen_effect);
    handler_blocks::set(this, HANDLER_KEY, handler);
    this
}

extern "C" fn view(this: Id, _: Sel) -> Id {
    property_get(this, "view").unwrap_or(0) as Id
}

extern "C" fn interaction_behavior(this: Id, _: Sel) -> Id {
    get_id(this, "interactionBehavior")
}

extern "C" fn interaction_effect(this: Id, _: Sel) -> Id {
    get_id(this, "interactionEffect")
}

extern "C" fn will_move(this: Id, _: Sel, next_view: Id) {
    if next_view == 0 {
        let is_active = ACTIVE_HOVER
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some_and(|active| active.interaction == this);
        if is_active {
            cancel();
        }
    }
}

extern "C" fn did_move(this: Id, _: Sel, next_view: Id) {
    property_set(this, "view", next_view as u64);
}

// ----- Context and defaults -----

extern "C" fn context_state(this: Id, _: Sel) -> usize {
    property_get(this, "springState").unwrap_or(0) as usize
}

extern "C" fn context_target_view(this: Id, _: Sel) -> Id {
    get_id(this, "targetView")
}

extern "C" fn context_set_target_view(this: Id, _: Sel, target: Id) {
    property_set_object(this, "targetView", target);
}

extern "C" fn context_target_item(this: Id, _: Sel) -> Id {
    get_id(this, "targetItem")
}

extern "C" fn context_set_target_item(this: Id, _: Sel, target: Id) {
    property_set_object(this, "targetItem", target);
}

extern "C" fn context_location_in_view(this: Id, _: Sel, target: Id) -> Point {
    let window_point = Point {
        x: property_get(this, "windowX").map_or(0.0, f64::from_bits),
        y: property_get(this, "windowY").map_or(0.0, f64::from_bits),
    };
    if target == 0 {
        window_point
    } else {
        point_in_view(target, window_point)
    }
}

extern "C" fn allow_always(_this: Id, _: Sel, _interaction: Id, _context: Id) -> bool {
    true
}

extern "C" fn ignore_interaction(_this: Id, _: Sel, _interaction: Id) {}

extern "C" fn default_effect_change(_this: Id, _: Sel, interaction: Id, context: Id) {
    let target = match context_target_view(context, 0) {
        0 => view(interaction, 0),
        target => target,
    };
    if target == 0 {
        return;
    }
    match context_state(context, 0) {
        STATE_ACTIVATING => {
            if property_get(target, "springSavedAlpha").is_none() {
                let current = ask::<f64>(target, "alpha");
                property_set(target, "springSavedAlpha", current.to_bits());
            }
            send_struct(target, "setAlpha:", HIGHLIGHT_ALPHA);
        }
        STATE_INACTIVE | STATE_ACTIVATED => {
            if let Some(saved) = property_get(target, "springSavedAlpha") {
                send_struct(target, "setAlpha:", f64::from_bits(saved));
                property_set(target, "springSavedAlpha", 1.0_f64.to_bits());
            }
        }
        _ => {}
    }
}

// ----- Control springLoaded support -----

extern "C" fn is_spring_loaded(this: Id, _: Sel) -> bool {
    property_get(this, "springLoaded").unwrap_or(0) != 0
}

extern "C" fn set_spring_loaded(this: Id, _: Sel, enabled: u8) {
    let active = enabled & 1 != 0;
    property_set(this, "springLoaded", u64::from(active));
    if !runtime::is_kind_of(this, runtime::class_named("UIButton")) {
        return;
    }
    let existing = get_id(this, BUTTON_INTERACTION_KEY);
    if active && existing == 0 {
        let interaction = make_instance(INTERACTION_CLASS);
        property_set(interaction, "buttonTarget", this as u64);
        runtime::send(this, "addInteraction:", &[interaction]);
        property_set_object(this, BUTTON_INTERACTION_KEY, interaction);
        counted::release(interaction);
    } else if !active && existing != 0 {
        runtime::send(this, "removeInteraction:", &[existing]);
        property_set_object(this, BUTTON_INTERACTION_KEY, 0);
    }
}

// ----- Hover progression -----

fn find_interaction(window: Id, finger: Point) -> Option<Id> {
    let class = runtime::class_named(INTERACTION_CLASS);
    let mut current = hit_test(window, finger);
    while current != 0 {
        let list = collections::array_items(runtime::send(current, "interactions", &[]));
        if let Some(found) = list.into_iter().find(|&one| runtime::is_kind_of(one, class)) {
            return Some(found);
        }
        current = runtime::send(current, "superview", &[]);
    }
    None
}

fn update_context_point(context: Id, finger: Point) {
    property_set(context, "windowX", finger.x.to_bits());
    property_set(context, "windowY", finger.y.to_bits());
}

fn begin_hover(interaction: Id, finger: Point) {
    let context = make_instance(CONTEXT_CLASS);
    property_set(context, "springState", STATE_POSSIBLE as u64);
    property_set_object(context, "targetView", view(interaction, 0));
    update_context_point(context, finger);

    let behavior = interaction_behavior(interaction, 0);
    let allowed = if behavior != 0 && runtime::responds(behavior, "shouldAllowInteraction:withContext:") {
        runtime::send(behavior, "shouldAllowInteraction:withContext:", &[interaction, context]) & 0xFF != 0
    } else {
        true
    };
    if !allowed {
        counted::release(context);
        return;
    }
    let generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
    let active = ActiveHover {
        interaction: counted::retain(interaction),
        context,
        started_at: run_loop::media_time(),
        state: STATE_POSSIBLE,
        generation,
    };
    *ACTIVE_HOVER.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(active);
    notify_effect(interaction, context);
    run_loop::post_after(ACTIVATING_SECONDS, Box::new(move || advance(generation)));
    run_loop::post_after(ACTIVATED_SECONDS, Box::new(move || advance(generation)));
}

fn advance(generation: u64) {
    let now = run_loop::media_time();
    let activating = {
        let mut guard = ACTIVE_HOVER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(active) = guard.as_mut() {
            if active.generation == generation
                && active.state == STATE_POSSIBLE
                && now - active.started_at >= ACTIVATING_SECONDS
            {
                active.state = STATE_ACTIVATING;
                Some((active.interaction, active.context))
            } else {
                None
            }
        } else {
            None
        }
    };
    if let Some((interaction, context)) = activating {
        property_set(context, "springState", STATE_ACTIVATING as u64);
        notify_effect(interaction, context);
    }
    let done = {
        let mut guard = ACTIVE_HOVER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let ready = guard.is_some_and(|active| {
            active.generation == generation
                && active.state == STATE_ACTIVATING
                && now - active.started_at >= ACTIVATED_SECONDS
        });
        if ready {
            guard.take()
        } else {
            None
        }
    };
    if let Some(done) = done {
        property_set(done.context, "springState", STATE_ACTIVATED as u64);
        notify_effect(done.interaction, done.context);
        fire_handler(done.interaction, done.context);
        property_set(done.context, "springState", STATE_INACTIVE as u64);
        notify_effect(done.interaction, done.context);
        notify_behavior_finished(done.interaction);
        counted::release(done.context);
        counted::release(done.interaction);
    }
}

fn notify_effect(interaction: Id, context: Id) {
    let effect = interaction_effect(interaction, 0);
    tell(effect, "interaction:didChangeWithContext:", &[interaction, context]);
}

fn notify_behavior_finished(interaction: Id) {
    let behavior = interaction_behavior(interaction, 0);
    tell(behavior, "interactionDidFinish:", &[interaction]);
}

fn fire_handler(interaction: Id, context: Id) {
    let block = handler_blocks::copy_for_call(interaction, HANDLER_KEY);
    if block != 0 {
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, interaction, context);
        handler_blocks::release(block);
        return;
    }
    let button = property_get(interaction, "buttonTarget").unwrap_or(0) as Id;
    if button != 0 {
        runtime::send(button, "sendActionsForControlEvents:", &[TOUCH_UP_INSIDE]);
    }
}

fn forget(object: Id) {
    handler_blocks::set(object, HANDLER_KEY, 0);
    let matches = ACTIVE_HOVER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .is_some_and(|active| active.interaction == object);
    if matches {
        cancel();
    }
}
