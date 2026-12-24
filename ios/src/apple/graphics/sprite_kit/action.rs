//! `SKAction` definitions, factory constructors, timing properties, and reversal.
//!
//! Used by `sprite_kit::register`, `node`, and `action_engine` to construct immutable SpriteKit
//! action blueprints and reverse or copy them on demand.
//!
//! Uses `super::state`, `super::Vector`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared::object`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `ActionKind` and `ActionSpec` definitions, global action table,
//! `action_spec`/`cleanup_action`/`register`, reversal logic, and Objective-C factory methods.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::bridge::{attach_protocols, read_color, RetainedBlock};
use super::state::DEFAULT_WHITE;
use super::{Vector, OBJECT_INSTANCE_SIZE, TIMING_LINEAR};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Point;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Behavioral payload of an `SKAction`.
#[derive(Clone)]
pub(super) enum ActionKind {
    MoveBy {
        delta_x: f64,
        delta_y: f64,
    },
    MoveTo {
        target: Point,
    },
    MoveToX {
        target_x: f64,
    },
    MoveToY {
        target_y: f64,
    },
    RotateBy {
        delta_angle: f64,
    },
    RotateTo {
        target_angle: f64,
        shortest_unit_arc: bool,
    },
    ScaleBy {
        scale_x: f64,
        scale_y: f64,
    },
    ScaleTo {
        target_x: f64,
        target_y: f64,
    },
    ScaleXTo {
        target_x: f64,
    },
    ScaleYTo {
        target_y: f64,
    },
    FadeAlphaBy {
        delta_alpha: f64,
    },
    FadeAlphaTo {
        target_alpha: f64,
    },
    SetHidden {
        hidden: bool,
    },
    SetTexture {
        texture: Id,
        resize: bool,
    },
    AnimateTextures {
        textures: Vec<Id>,
        time_per_frame: f64,
        resize: bool,
        restore: bool,
    },
    Colorize {
        color: Option<[f64; 4]>,
        color_object: Id,
        blend_factor: f64,
    },
    Wait {
        duration_range: f64,
    },
    RemoveFromParent,
    RunBlock {
        block: Option<Arc<RetainedBlock>>,
        queue: usize,
    },
    RunActionOnChild {
        action: Box<ActionSpec>,
        child_name: String,
    },
    CustomAction {
        block: Option<Arc<RetainedBlock>>,
    },
    Sequence {
        actions: Vec<ActionSpec>,
    },
    Group {
        actions: Vec<ActionSpec>,
    },
    Repeat {
        action: Box<ActionSpec>,
        count: Option<usize>,
    },
    PlaySound {
        file_name: String,
        wait_for_completion: bool,
    },
}

/// Complete specification stored for an `SKAction` Objective-C instance.
#[derive(Clone)]
pub(super) struct ActionSpec {
    pub(super) kind: ActionKind,
    pub(super) duration: f64,
    pub(super) timing_mode: isize,
    pub(super) timing_function: Option<Arc<RetainedBlock>>,
    pub(super) speed: f64,
}

impl ActionSpec {
    fn new(kind: ActionKind, duration: f64) -> Self {
        Self {
            kind,
            duration: duration.max(0.0),
            timing_mode: TIMING_LINEAR,
            timing_function: None,
            speed: 1.0,
        }
    }

    /// Produces the reversed counterpart of this action following SpriteKit rules.
    pub(super) fn reversed(&self) -> Self {
        let kind = match &self.kind {
            ActionKind::MoveBy { delta_x, delta_y } => ActionKind::MoveBy {
                delta_x: -delta_x,
                delta_y: -delta_y,
            },
            ActionKind::RotateBy { delta_angle } => ActionKind::RotateBy {
                delta_angle: -delta_angle,
            },
            ActionKind::ScaleBy { scale_x, scale_y } => ActionKind::ScaleBy {
                scale_x: if *scale_x != 0.0 { 1.0 / scale_x } else { 1.0 },
                scale_y: if *scale_y != 0.0 { 1.0 / scale_y } else { 1.0 },
            },
            ActionKind::FadeAlphaBy { delta_alpha } => ActionKind::FadeAlphaBy {
                delta_alpha: -delta_alpha,
            },
            ActionKind::FadeAlphaTo { target_alpha } => ActionKind::FadeAlphaTo {
                target_alpha: (1.0 - *target_alpha).clamp(0.0, 1.0),
            },
            ActionKind::SetHidden { hidden } => ActionKind::SetHidden { hidden: !hidden },
            ActionKind::AnimateTextures {
                textures,
                time_per_frame,
                resize,
                restore,
            } => {
                let mut reversed_textures = textures.clone();
                reversed_textures.reverse();
                ActionKind::AnimateTextures {
                    textures: reversed_textures,
                    time_per_frame: *time_per_frame,
                    resize: *resize,
                    restore: *restore,
                }
            }
            ActionKind::Sequence { actions } => ActionKind::Sequence {
                actions: actions.iter().rev().map(ActionSpec::reversed).collect(),
            },
            ActionKind::Group { actions } => ActionKind::Group {
                actions: actions.iter().map(ActionSpec::reversed).collect(),
            },
            ActionKind::Repeat { action, count } => ActionKind::Repeat {
                action: Box::new(action.reversed()),
                count: *count,
            },
            ActionKind::RunActionOnChild { action, child_name } => ActionKind::RunActionOnChild {
                action: Box::new(action.reversed()),
                child_name: child_name.clone(),
            },
            other => other.clone(),
        };
        ActionSpec {
            kind,
            duration: self.duration,
            timing_mode: self.timing_mode,
            timing_function: self.timing_function.clone(),
            speed: self.speed,
        }
    }
}

static ACTIONS: Mutex<Option<HashMap<Id, ActionSpec>>> = Mutex::new(None);

/// Returns a cloned copy of `action`'s specification, if registered.
pub(super) fn action_spec(action: Id) -> Option<ActionSpec> {
    if action == 0 {
        return None;
    }
    ACTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&action).cloned())
}

/// Removes `object` from the action table when deallocated.
pub(super) fn cleanup_action(object: Id) {
    if let Some(map) = ACTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        map.remove(&object);
    }
}

/// Registers `SKAction` and all factory/property methods.
pub(super) fn register() {
    let action_class = define_class("SKAction", "NSObject", OBJECT_INSTANCE_SIZE);
    attach_protocols(action_class, &["NSCopying", "NSCoding"]);
    class_methods(
        action_class,
        &[
            ("moveByX:y:duration:", action_move_by_xy as usize),
            ("moveBy:duration:", action_move_by_vector as usize),
            ("moveTo:duration:", action_move_to as usize),
            ("moveToX:duration:", action_move_to_x as usize),
            ("moveToY:duration:", action_move_to_y as usize),
            ("rotateByAngle:duration:", action_rotate_by as usize),
            ("rotateToAngle:duration:", action_rotate_to as usize),
            (
                "rotateToAngle:duration:shortestUnitArc:",
                action_rotate_to_shortest as usize,
            ),
            ("scaleBy:duration:", action_scale_by as usize),
            ("scaleXBy:y:duration:", action_scale_xy_by as usize),
            ("scaleTo:duration:", action_scale_to as usize),
            ("scaleXTo:y:duration:", action_scale_xy_to as usize),
            ("scaleXTo:duration:", action_scale_x_to as usize),
            ("scaleYTo:duration:", action_scale_y_to as usize),
            ("fadeInWithDuration:", action_fade_in as usize),
            ("fadeOutWithDuration:", action_fade_out as usize),
            ("fadeAlphaBy:duration:", action_fade_alpha_by as usize),
            ("fadeAlphaTo:duration:", action_fade_alpha_to as usize),
            ("hide", action_hide as usize),
            ("unhide", action_unhide as usize),
            ("setTexture:", action_set_texture as usize),
            ("setTexture:resize:", action_set_texture_resize as usize),
            ("animateWithTextures:timePerFrame:", action_animate_textures as usize),
            (
                "animateWithTextures:timePerFrame:resize:restore:",
                action_animate_textures_full as usize,
            ),
            ("colorizeWithColor:colorBlendFactor:duration:", action_colorize as usize),
            ("colorizeWithColorBlendFactor:duration:", action_colorize_blend as usize),
            ("waitForDuration:", action_wait as usize),
            ("waitForDuration:withRange:", action_wait_range as usize),
            ("removeFromParent", action_remove_from_parent as usize),
            ("runBlock:", action_run_block as usize),
            ("runBlock:queue:", action_run_block_queue as usize),
            ("runAction:onChildWithName:", action_run_on_child as usize),
            ("customActionWithDuration:actionBlock:", action_custom as usize),
            ("sequence:", action_sequence as usize),
            ("group:", action_group as usize),
            ("repeatAction:count:", action_repeat_count as usize),
            ("repeatActionForever:", action_repeat_forever as usize),
            ("playSoundFileNamed:waitForCompletion:", action_play_sound as usize),
        ],
    );
    methods(
        action_class,
        &[
            ("duration", action_duration as usize),
            ("setDuration:", action_set_duration as usize),
            ("timingMode", action_timing_mode as usize),
            ("setTimingMode:", action_set_timing_mode as usize),
            ("timingFunction", action_timing_function as usize),
            ("setTimingFunction:", action_set_timing_function as usize),
            ("speed", action_speed as usize),
            ("setSpeed:", action_set_speed as usize),
            ("reversedAction", action_reversed as usize),
            ("copyWithZone:", action_copy_with_zone as usize),
        ],
    );
}

fn make_action(spec: ActionSpec) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("SKAction"));
    ACTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(instance, spec);
    instance
}

extern "C" fn action_move_by_xy(_class: Class, _selector: Sel, delta_x: f64, delta_y: f64, duration: f64) -> Id {
    make_action(ActionSpec::new(ActionKind::MoveBy { delta_x, delta_y }, duration))
}

extern "C" fn action_move_by_vector(_class: Class, _selector: Sel, delta: Vector, duration: f64) -> Id {
    make_action(ActionSpec::new(
        ActionKind::MoveBy {
            delta_x: delta.x,
            delta_y: delta.y,
        },
        duration,
    ))
}

extern "C" fn action_move_to(_class: Class, _selector: Sel, target: Point, duration: f64) -> Id {
    make_action(ActionSpec::new(ActionKind::MoveTo { target }, duration))
}

extern "C" fn action_move_to_x(_class: Class, _selector: Sel, target_x: f64, duration: f64) -> Id {
    make_action(ActionSpec::new(ActionKind::MoveToX { target_x }, duration))
}

extern "C" fn action_move_to_y(_class: Class, _selector: Sel, target_y: f64, duration: f64) -> Id {
    make_action(ActionSpec::new(ActionKind::MoveToY { target_y }, duration))
}

extern "C" fn action_rotate_by(_class: Class, _selector: Sel, delta_angle: f64, duration: f64) -> Id {
    make_action(ActionSpec::new(ActionKind::RotateBy { delta_angle }, duration))
}

extern "C" fn action_rotate_to(_class: Class, _selector: Sel, target_angle: f64, duration: f64) -> Id {
    make_action(ActionSpec::new(
        ActionKind::RotateTo {
            target_angle,
            shortest_unit_arc: false,
        },
        duration,
    ))
}

extern "C" fn action_rotate_to_shortest(
    _class: Class,
    _selector: Sel,
    target_angle: f64,
    duration: f64,
    shortest: u8,
) -> Id {
    make_action(ActionSpec::new(
        ActionKind::RotateTo {
            target_angle,
            shortest_unit_arc: shortest != 0,
        },
        duration,
    ))
}

extern "C" fn action_scale_by(_class: Class, _selector: Sel, scale: f64, duration: f64) -> Id {
    make_action(ActionSpec::new(
        ActionKind::ScaleBy {
            scale_x: scale,
            scale_y: scale,
        },
        duration,
    ))
}

extern "C" fn action_scale_xy_by(_class: Class, _selector: Sel, scale_x: f64, scale_y: f64, duration: f64) -> Id {
    make_action(ActionSpec::new(ActionKind::ScaleBy { scale_x, scale_y }, duration))
}

extern "C" fn action_scale_to(_class: Class, _selector: Sel, scale: f64, duration: f64) -> Id {
    make_action(ActionSpec::new(
        ActionKind::ScaleTo {
            target_x: scale,
            target_y: scale,
        },
        duration,
    ))
}

extern "C" fn action_scale_xy_to(_class: Class, _selector: Sel, target_x: f64, target_y: f64, duration: f64) -> Id {
    make_action(ActionSpec::new(ActionKind::ScaleTo { target_x, target_y }, duration))
}

extern "C" fn action_scale_x_to(_class: Class, _selector: Sel, target_x: f64, duration: f64) -> Id {
    make_action(ActionSpec::new(ActionKind::ScaleXTo { target_x }, duration))
}

extern "C" fn action_scale_y_to(_class: Class, _selector: Sel, target_y: f64, duration: f64) -> Id {
    make_action(ActionSpec::new(ActionKind::ScaleYTo { target_y }, duration))
}

extern "C" fn action_fade_in(_class: Class, _selector: Sel, duration: f64) -> Id {
    make_action(ActionSpec::new(ActionKind::FadeAlphaTo { target_alpha: 1.0 }, duration))
}

extern "C" fn action_fade_out(_class: Class, _selector: Sel, duration: f64) -> Id {
    make_action(ActionSpec::new(ActionKind::FadeAlphaTo { target_alpha: 0.0 }, duration))
}

extern "C" fn action_fade_alpha_by(_class: Class, _selector: Sel, delta_alpha: f64, duration: f64) -> Id {
    make_action(ActionSpec::new(ActionKind::FadeAlphaBy { delta_alpha }, duration))
}

extern "C" fn action_fade_alpha_to(_class: Class, _selector: Sel, target_alpha: f64, duration: f64) -> Id {
    make_action(ActionSpec::new(ActionKind::FadeAlphaTo { target_alpha }, duration))
}

extern "C" fn action_hide(_class: Class, _selector: Sel) -> Id {
    make_action(ActionSpec::new(ActionKind::SetHidden { hidden: true }, 0.0))
}

extern "C" fn action_unhide(_class: Class, _selector: Sel) -> Id {
    make_action(ActionSpec::new(ActionKind::SetHidden { hidden: false }, 0.0))
}

extern "C" fn action_set_texture(_class: Class, _selector: Sel, texture: Id) -> Id {
    make_action(ActionSpec::new(ActionKind::SetTexture { texture, resize: false }, 0.0))
}

extern "C" fn action_set_texture_resize(_class: Class, _selector: Sel, texture: Id, resize: u8) -> Id {
    make_action(ActionSpec::new(
        ActionKind::SetTexture {
            texture,
            resize: resize != 0,
        },
        0.0,
    ))
}

extern "C" fn action_animate_textures(_class: Class, _selector: Sel, textures_array: Id, time_per_frame: f64) -> Id {
    action_animate_textures_full(0, 0, textures_array, time_per_frame, 0, 0)
}

extern "C" fn action_animate_textures_full(
    _class: Class,
    _selector: Sel,
    textures_array: Id,
    time_per_frame: f64,
    resize: u8,
    restore: u8,
) -> Id {
    let textures = collections::array_items(textures_array);
    let step = time_per_frame.max(0.0);
    let duration = step * textures.len() as f64;
    make_action(ActionSpec::new(
        ActionKind::AnimateTextures {
            textures,
            time_per_frame: step,
            resize: resize != 0,
            restore: restore != 0,
        },
        duration,
    ))
}

extern "C" fn action_colorize(_class: Class, _selector: Sel, color: Id, blend_factor: f64, duration: f64) -> Id {
    let rgba = read_color(color, DEFAULT_WHITE);
    make_action(ActionSpec::new(
        ActionKind::Colorize {
            color: Some(rgba),
            color_object: color,
            blend_factor,
        },
        duration,
    ))
}

extern "C" fn action_colorize_blend(_class: Class, _selector: Sel, blend_factor: f64, duration: f64) -> Id {
    make_action(ActionSpec::new(
        ActionKind::Colorize {
            color: None,
            color_object: 0,
            blend_factor,
        },
        duration,
    ))
}

extern "C" fn action_wait(_class: Class, _selector: Sel, duration: f64) -> Id {
    make_action(ActionSpec::new(ActionKind::Wait { duration_range: 0.0 }, duration))
}

extern "C" fn action_wait_range(_class: Class, _selector: Sel, duration: f64, range: f64) -> Id {
    make_action(ActionSpec::new(
        ActionKind::Wait {
            duration_range: range.abs(),
        },
        duration,
    ))
}

extern "C" fn action_remove_from_parent(_class: Class, _selector: Sel) -> Id {
    make_action(ActionSpec::new(ActionKind::RemoveFromParent, 0.0))
}

extern "C" fn action_run_block(_class: Class, _selector: Sel, block: usize) -> Id {
    make_action(ActionSpec::new(
        ActionKind::RunBlock {
            block: RetainedBlock::capture(block),
            queue: 0,
        },
        0.0,
    ))
}

extern "C" fn action_run_block_queue(_class: Class, _selector: Sel, block: usize, queue: usize) -> Id {
    make_action(ActionSpec::new(
        ActionKind::RunBlock {
            block: RetainedBlock::capture(block),
            queue,
        },
        0.0,
    ))
}

extern "C" fn action_run_on_child(_class: Class, _selector: Sel, action: Id, child_name: Id) -> Id {
    let inner = action_spec(action).unwrap_or_else(|| ActionSpec::new(ActionKind::Wait { duration_range: 0.0 }, 0.0));
    let duration = inner.duration;
    make_action(ActionSpec::new(
        ActionKind::RunActionOnChild {
            action: Box::new(inner),
            child_name: string::get(child_name),
        },
        duration,
    ))
}

extern "C" fn action_custom(_class: Class, _selector: Sel, duration: f64, block: usize) -> Id {
    make_action(ActionSpec::new(
        ActionKind::CustomAction {
            block: RetainedBlock::capture(block),
        },
        duration,
    ))
}

extern "C" fn action_sequence(_class: Class, _selector: Sel, actions_array: Id) -> Id {
    let specs: Vec<ActionSpec> = collections::array_items(actions_array)
        .into_iter()
        .filter_map(action_spec)
        .collect();
    let duration: f64 = specs.iter().map(|spec| spec.duration).sum();
    make_action(ActionSpec::new(ActionKind::Sequence { actions: specs }, duration))
}

extern "C" fn action_group(_class: Class, _selector: Sel, actions_array: Id) -> Id {
    let specs: Vec<ActionSpec> = collections::array_items(actions_array)
        .into_iter()
        .filter_map(action_spec)
        .collect();
    let duration = specs.iter().map(|spec| spec.duration).fold(0.0f64, f64::max);
    make_action(ActionSpec::new(ActionKind::Group { actions: specs }, duration))
}

extern "C" fn action_repeat_count(_class: Class, _selector: Sel, action: Id, count: usize) -> Id {
    let inner = action_spec(action).unwrap_or_else(|| ActionSpec::new(ActionKind::Wait { duration_range: 0.0 }, 0.0));
    let duration = inner.duration * count as f64;
    make_action(ActionSpec::new(
        ActionKind::Repeat {
            action: Box::new(inner),
            count: Some(count),
        },
        duration,
    ))
}

extern "C" fn action_repeat_forever(_class: Class, _selector: Sel, action: Id) -> Id {
    let inner = action_spec(action).unwrap_or_else(|| ActionSpec::new(ActionKind::Wait { duration_range: 0.0 }, 0.0));
    make_action(ActionSpec::new(
        ActionKind::Repeat {
            action: Box::new(inner),
            count: None,
        },
        0.0,
    ))
}

extern "C" fn action_play_sound(_class: Class, _selector: Sel, file_name: Id, wait_for_completion: u8) -> Id {
    make_action(ActionSpec::new(
        ActionKind::PlaySound {
            file_name: string::get(file_name),
            wait_for_completion: wait_for_completion != 0,
        },
        0.0,
    ))
}

extern "C" fn action_duration(this: Id, _selector: Sel) -> f64 {
    action_spec(this).map_or(0.0, |spec| spec.duration)
}

extern "C" fn action_set_duration(this: Id, _selector: Sel, duration: f64) {
    let mut guard = ACTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(spec) = guard.as_mut().and_then(|map| map.get_mut(&this)) {
        spec.duration = duration.max(0.0);
    }
}

extern "C" fn action_timing_mode(this: Id, _selector: Sel) -> isize {
    action_spec(this).map_or(TIMING_LINEAR, |spec| spec.timing_mode)
}

extern "C" fn action_set_timing_mode(this: Id, _selector: Sel, mode: isize) {
    let mut guard = ACTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(spec) = guard.as_mut().and_then(|map| map.get_mut(&this)) {
        spec.timing_mode = mode;
    }
}

extern "C" fn action_timing_function(this: Id, _selector: Sel) -> usize {
    action_spec(this)
        .and_then(|spec| spec.timing_function)
        .map_or(0, |block| block.raw())
}

extern "C" fn action_set_timing_function(this: Id, _selector: Sel, block: usize) {
    let captured = RetainedBlock::capture(block);
    let mut guard = ACTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(spec) = guard.as_mut().and_then(|map| map.get_mut(&this)) {
        spec.timing_function = captured;
    }
}

extern "C" fn action_speed(this: Id, _selector: Sel) -> f64 {
    action_spec(this).map_or(1.0, |spec| spec.speed)
}

extern "C" fn action_set_speed(this: Id, _selector: Sel, speed: f64) {
    let mut guard = ACTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(spec) = guard.as_mut().and_then(|map| map.get_mut(&this)) {
        spec.speed = speed;
    }
}

extern "C" fn action_reversed(this: Id, _selector: Sel) -> Id {
    match action_spec(this) {
        Some(spec) => make_action(spec.reversed()),
        None => make_action(ActionSpec::new(ActionKind::Wait { duration_range: 0.0 }, 0.0)),
    }
}

extern "C" fn action_copy_with_zone(this: Id, _selector: Sel, _zone: usize) -> Id {
    match action_spec(this) {
        Some(spec) => make_action(spec),
        None => make_action(ActionSpec::new(ActionKind::Wait { duration_range: 0.0 }, 0.0)),
    }
}
