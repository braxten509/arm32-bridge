//! `SCNAction` definitions, Objective-C factories, and action reversal/property accessors.
//!
//! Used by `super::register` and `super::action_runner`. Stores immutable action recipes for
//! move, rotate, scale, fade, hide, wait, remove, block, custom, sequence, group, repeat, and
//! reversed actions.
//!
//! Uses `super::math`, `crate::apple::core_data::collections`, `crate::apple::shared::{counted,
//! object}`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: timing-mode constants and definition table, `ActionKind` and
//! `ActionDefinition`, public `register` and `action_definition`, and `SCNAction` Objective-C
//! factory and property methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::math::{vector3_scale, ScnVector3, ScnVector4};
use super::quaternion::{quaternion_from_axis_angle, quaternion_to_euler};
use super::scene_sounds;
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, BlockHeader};

const OBJECT_INSTANCE_SIZE: usize = 8;
pub const TIMING_LINEAR: isize = 0;
pub const TIMING_EASE_IN: isize = 1;
pub const TIMING_EASE_OUT: isize = 2;
pub const TIMING_EASE_IN_OUT: isize = 3;

static ACTION_DEFINITIONS: Mutex<Option<HashMap<Id, ActionDefinition>>> = Mutex::new(None);

/// Declarative action payload stored per `SCNAction` instance.
#[derive(Clone)]
pub enum ActionKind {
    MoveBy(ScnVector3),
    MoveTo(ScnVector3),
    RotateByEuler(ScnVector3),
    /// To these angles, straight there or the short way around.
    RotateToEuler(ScnVector3, bool),
    RotateByAxisAngle {
        axis: ScnVector3,
        angle: f32,
    },
    ScaleBy(f32),
    ScaleTo(f32),
    FadeOpacityBy(f64),
    FadeOpacityTo(f64),
    SetHidden(bool),
    Wait,
    RemoveFromParent,
    RunBlock(usize),
    /// Plays this `SCNAudioSource`.
    PlaySound(Id),
    CustomBlock(usize),
    Sequence(Vec<ActionDefinition>),
    Group(Vec<ActionDefinition>),
    Repeat {
        inner: Box<ActionDefinition>,
        count: Option<usize>,
    },
}

/// Complete recipe of an `SCNAction` instance.
#[derive(Clone)]
pub struct ActionDefinition {
    pub kind: ActionKind,
    pub duration: f64,
    pub timing_mode: isize,
    /// The game's own `float (^)(float)` curve (a copied block), or 0.
    pub timing_function: usize,
    pub speed: f64,
}

/// Registers `SCNAction` class factories and instance methods.
pub(super) fn register() {
    let action_class = define_class("SCNAction", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        action_class,
        &[
            ("moveByX:y:z:duration:", action_move_by_xyz as usize),
            ("moveBy:duration:", action_move_by as usize),
            ("moveTo:duration:", action_move_to as usize),
            ("rotateByX:y:z:duration:", action_rotate_by_xyz as usize),
            ("rotateToX:y:z:duration:", action_rotate_to_xyz as usize),
            (
                "rotateToX:y:z:duration:shortestUnitArc:",
                action_rotate_to_xyz_arc as usize,
            ),
            ("rotateByAngle:aroundAxis:duration:", action_rotate_by_axis as usize),
            ("scaleBy:duration:", action_scale_by as usize),
            ("scaleTo:duration:", action_scale_to as usize),
            ("fadeInWithDuration:", action_fade_in as usize),
            ("fadeOutWithDuration:", action_fade_out as usize),
            ("fadeOpacityBy:duration:", action_fade_opacity_by as usize),
            ("fadeOpacityTo:duration:", action_fade_opacity_to as usize),
            ("hide", action_hide as usize),
            ("unhide", action_unhide as usize),
            ("waitForDuration:", action_wait as usize),
            ("waitForDuration:withRange:", action_wait_range as usize),
            ("removeFromParentNode", action_remove_from_parent as usize),
            ("runBlock:", action_run_block as usize),
            ("playAudioSource:waitForCompletion:", action_play as usize),
            ("rotateToAxisAngle:duration:", action_rotate_to_axis as usize),
            // Scripts written in JavaScript are not run.
            ("javaScriptActionWithScript:duration:", action_script as usize),
            ("runBlock:queue:", action_run_block_queue as usize),
            ("customActionWithDuration:actionBlock:", action_custom as usize),
            ("sequence:", action_sequence as usize),
            ("group:", action_group as usize),
            ("repeatAction:count:", action_repeat_count as usize),
            ("repeatActionForever:", action_repeat_forever as usize),
        ],
    );
    methods(
        action_class,
        &[
            ("reversedAction", action_reversed as usize),
            ("duration", action_duration as usize),
            ("setDuration:", action_set_duration as usize),
            ("timingMode", action_timing_mode as usize),
            ("setTimingMode:", action_set_timing_mode as usize),
            ("timingFunction", action_timing_function as usize),
            ("setTimingFunction:", action_set_timing_function as usize),
            ("speed", action_speed as usize),
            ("setSpeed:", action_set_speed as usize),
            ("copyWithZone:", action_copy_with_zone as usize),
        ],
    );
}

/// Returns a cloned copy of `action`'s stored definition, if present.
pub fn action_definition(action: Id) -> Option<ActionDefinition> {
    ACTION_DEFINITIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&action).cloned())
}

fn store_action(kind: ActionKind, duration: f64) -> Id {
    let created = runtime::alloc_instance(runtime::class_named("SCNAction"));
    ACTION_DEFINITIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            created,
            ActionDefinition {
                kind,
                duration: duration.max(0.0),
                timing_mode: TIMING_LINEAR,
                timing_function: 0,
                speed: 1.0,
            },
        );
    counted::autorelease(created)
}

fn reverse_definition(definition: &ActionDefinition) -> ActionDefinition {
    let mut reversed = definition.clone();
    reversed.kind = match &definition.kind {
        ActionKind::MoveBy(delta) => ActionKind::MoveBy(vector3_scale(*delta, -1.0)),
        ActionKind::RotateByEuler(delta) => ActionKind::RotateByEuler(vector3_scale(*delta, -1.0)),
        ActionKind::RotateByAxisAngle { axis, angle } => ActionKind::RotateByAxisAngle {
            axis: *axis,
            angle: -*angle,
        },
        ActionKind::ScaleBy(factor) if factor.abs() > 1e-6 => ActionKind::ScaleBy(1.0 / factor),
        ActionKind::FadeOpacityBy(delta) => ActionKind::FadeOpacityBy(-*delta),
        ActionKind::SetHidden(hidden) => ActionKind::SetHidden(!*hidden),
        ActionKind::Sequence(items) => ActionKind::Sequence(items.iter().rev().map(reverse_definition).collect()),
        ActionKind::Group(items) => ActionKind::Group(items.iter().map(reverse_definition).collect()),
        ActionKind::Repeat { inner, count } => ActionKind::Repeat {
            inner: Box::new(reverse_definition(inner)),
            count: *count,
        },
        other => other.clone(),
    };
    reversed
}

extern "C" fn action_move_by_xyz(_: Class, _: Sel, x: f64, y: f64, z: f64, duration: f64) -> Id {
    store_action(
        ActionKind::MoveBy(ScnVector3 {
            x: x as f32,
            y: y as f32,
            z: z as f32,
        }),
        duration,
    )
}
extern "C" fn action_move_by(_: Class, _: Sel, delta: ScnVector3, duration: f64) -> Id {
    store_action(ActionKind::MoveBy(delta), duration)
}
extern "C" fn action_move_to(_: Class, _: Sel, target: ScnVector3, duration: f64) -> Id {
    store_action(ActionKind::MoveTo(target), duration)
}
extern "C" fn action_rotate_by_xyz(_: Class, _: Sel, x: f64, y: f64, z: f64, duration: f64) -> Id {
    store_action(
        ActionKind::RotateByEuler(ScnVector3 {
            x: x as f32,
            y: y as f32,
            z: z as f32,
        }),
        duration,
    )
}
extern "C" fn action_rotate_to_xyz(_: Class, _: Sel, x: f64, y: f64, z: f64, duration: f64) -> Id {
    make_rotate_to(x, y, z, duration, false)
}
fn make_rotate_to(x: f64, y: f64, z: f64, duration: f64, short: bool) -> Id {
    let [x, y, z] = [x, y, z].map(|angle| angle as f32);
    store_action(ActionKind::RotateToEuler(ScnVector3 { x, y, z }, short), duration)
}
extern "C" fn action_rotate_to_xyz_arc(_: Class, _: Sel, x: f64, y: f64, z: f64, duration: f64, shortest: u8) -> Id {
    make_rotate_to(x, y, z, duration, shortest != 0)
}
extern "C" fn action_rotate_by_axis(_: Class, _: Sel, angle: f64, axis: ScnVector3, duration: f64) -> Id {
    store_action(
        ActionKind::RotateByAxisAngle {
            axis,
            angle: angle as f32,
        },
        duration,
    )
}
extern "C" fn action_scale_by(_: Class, _: Sel, scale: f64, duration: f64) -> Id {
    store_action(ActionKind::ScaleBy(scale as f32), duration)
}
extern "C" fn action_scale_to(_: Class, _: Sel, scale: f64, duration: f64) -> Id {
    store_action(ActionKind::ScaleTo(scale as f32), duration)
}
extern "C" fn action_fade_in(_: Class, _: Sel, duration: f64) -> Id {
    store_action(ActionKind::FadeOpacityTo(1.0), duration)
}
extern "C" fn action_fade_out(_: Class, _: Sel, duration: f64) -> Id {
    store_action(ActionKind::FadeOpacityTo(0.0), duration)
}
extern "C" fn action_fade_opacity_by(_: Class, _: Sel, factor: f64, duration: f64) -> Id {
    store_action(ActionKind::FadeOpacityBy(factor), duration)
}
extern "C" fn action_fade_opacity_to(_: Class, _: Sel, opacity: f64, duration: f64) -> Id {
    store_action(ActionKind::FadeOpacityTo(opacity), duration)
}
extern "C" fn action_hide(_: Class, _: Sel) -> Id {
    store_action(ActionKind::SetHidden(true), 0.0)
}
extern "C" fn action_unhide(_: Class, _: Sel) -> Id {
    store_action(ActionKind::SetHidden(false), 0.0)
}
extern "C" fn action_wait(_: Class, _: Sel, duration: f64) -> Id {
    store_action(ActionKind::Wait, duration)
}
extern "C" fn action_wait_range(_: Class, _: Sel, duration: f64, range: f64) -> Id {
    let jitter = ((crate::apple::core_data::run_loop::media_time().fract() - 0.5) * range.abs()) as f64;
    store_action(ActionKind::Wait, (duration + jitter).max(0.0))
}
extern "C" fn action_remove_from_parent(_: Class, _: Sel) -> Id {
    store_action(ActionKind::RemoveFromParent, 0.0)
}
extern "C" fn action_play(_: Class, _: Sel, source: Id, waits: u8) -> Id {
    counted::keep(source);
    let length = if waits != 0 && source != 0 {
        scene_sounds::length_of(source)
    } else {
        0.0
    };
    store_action(ActionKind::PlaySound(source), length)
}
extern "C" fn action_rotate_to_axis(class: Class, selector: Sel, turn: ScnVector4, duration: f64) -> Id {
    let angles = quaternion_to_euler(quaternion_from_axis_angle(turn));
    let [x, y, z] = [angles.x, angles.y, angles.z].map(f64::from);
    action_rotate_to_xyz(class, selector, x, y, z, duration)
}
extern "C" fn action_script(_: Class, _: Sel, _script: Id, duration: f64) -> Id {
    store_action(ActionKind::Wait, duration)
}
extern "C" fn action_run_block(_: Class, _: Sel, block: usize) -> Id {
    let copied = if block != 0 {
        block_copy(block as *mut BlockHeader) as usize
    } else {
        0
    };
    store_action(ActionKind::RunBlock(copied), 0.0)
}
extern "C" fn action_run_block_queue(class: Class, selector: Sel, block: usize, _queue: usize) -> Id {
    action_run_block(class, selector, block)
}
extern "C" fn action_custom(_: Class, _: Sel, duration: f64, block: usize) -> Id {
    let copied = if block != 0 {
        block_copy(block as *mut BlockHeader) as usize
    } else {
        0
    };
    store_action(ActionKind::CustomBlock(copied), duration)
}
extern "C" fn action_sequence(_: Class, _: Sel, array: Id) -> Id {
    let items: Vec<ActionDefinition> = collections::array_items(array)
        .into_iter()
        .filter_map(action_definition)
        .collect();
    let total: f64 = items.iter().map(|item| item.duration).sum();
    store_action(ActionKind::Sequence(items), total)
}
extern "C" fn action_group(_: Class, _: Sel, array: Id) -> Id {
    let items: Vec<ActionDefinition> = collections::array_items(array)
        .into_iter()
        .filter_map(action_definition)
        .collect();
    let total = items.iter().map(|item| item.duration).fold(0.0f64, f64::max);
    store_action(ActionKind::Group(items), total)
}
extern "C" fn action_repeat_count(_: Class, _: Sel, action: Id, count: usize) -> Id {
    let Some(inner) = action_definition(action) else {
        return store_action(ActionKind::Wait, 0.0);
    };
    let total = inner.duration * count as f64;
    store_action(
        ActionKind::Repeat {
            inner: Box::new(inner),
            count: Some(count),
        },
        total,
    )
}
extern "C" fn action_repeat_forever(_: Class, _: Sel, action: Id) -> Id {
    let Some(inner) = action_definition(action) else {
        return store_action(ActionKind::Wait, 0.0);
    };
    store_action(
        ActionKind::Repeat {
            inner: Box::new(inner),
            count: None,
        },
        // Apple says an endless action takes no time at all.
        0.0,
    )
}
extern "C" fn action_reversed(this: Id, _: Sel) -> Id {
    let Some(definition) = action_definition(this) else {
        return 0;
    };
    let created = runtime::alloc_instance(runtime::class_named("SCNAction"));
    ACTION_DEFINITIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(created, reverse_definition(&definition));
    counted::autorelease(created)
}
extern "C" fn action_duration(this: Id, _: Sel) -> f64 {
    action_definition(this).map_or(0.0, |definition| definition.duration)
}
extern "C" fn action_set_duration(this: Id, _: Sel, value: f64) {
    if let Some(definition) = ACTION_DEFINITIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&this))
    {
        definition.duration = value.max(0.0);
    }
}
extern "C" fn action_timing_mode(this: Id, _: Sel) -> isize {
    action_definition(this).map_or(TIMING_LINEAR, |definition| definition.timing_mode)
}
extern "C" fn action_set_timing_mode(this: Id, _: Sel, value: isize) {
    if let Some(definition) = ACTION_DEFINITIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&this))
    {
        definition.timing_mode = value;
    }
}
extern "C" fn action_timing_function(this: Id, _: Sel) -> usize {
    action_definition(this).map_or(0, |definition| definition.timing_function)
}
/// The replaced block is not released: actions already running may still call it.
extern "C" fn action_set_timing_function(this: Id, _: Sel, block: usize) {
    let copied = block_copy(block as *mut BlockHeader) as usize;
    if let Some(definition) = ACTION_DEFINITIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&this))
    {
        definition.timing_function = copied;
    }
}
extern "C" fn action_speed(this: Id, _: Sel) -> f64 {
    action_definition(this).map_or(1.0, |definition| definition.speed)
}
extern "C" fn action_set_speed(this: Id, _: Sel, value: f64) {
    if let Some(definition) = ACTION_DEFINITIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&this))
    {
        definition.speed = value;
    }
}
extern "C" fn action_copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    let created = runtime::alloc_instance(runtime::class_named("SCNAction"));
    if let Some(definition) = action_definition(this) {
        ACTION_DEFINITIONS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(created, definition);
    }
    created
}
