//! `AVVideoCompositionInstruction` and its mutable subclass.
//!
//! Used by `super::compositor` and `super::building` for time-range instructions, background
//! colors and the layers to draw at a moment.
//!
//! Uses `super::layer_instructions`, Foundation arrays, `crate::apple::shared` and the runtime.
//!
//! Main parts, in order: state, `register`, readings for the compositor, copying and the
//! Objective-C handlers.

use std::sync::Mutex;

use super::layer_instructions::{self, changes_over_time, clone_layer, evaluate_layer_instruction};
use super::layer_instructions::{is_built_in, plain_track, track_of_layer};
use crate::apple::core_data::collections;
use crate::apple::media::core_video::CmTimeRange;
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) use super::layer_instructions::{make_layer_instruction_for_track, EvaluatedLayer};

const OBJECT_SIZE: usize = 16;

struct InstructionState {
    time_range: CmTimeRange,
    background_color: Id,
    layer_instructions: Vec<Id>,
    enable_post_processing: bool,
    required_sample_data_track_ids: Vec<Id>,
}

impl Drop for InstructionState {
    fn drop(&mut self) {
        counted::release(self.background_color);
        for layer in self.layer_instructions.drain(..) {
            counted::release(layer);
        }
        for track in self.required_sample_data_track_ids.drain(..) {
            counted::release(track);
        }
    }
}

static INSTRUCTIONS: Kind<Mutex<InstructionState>> = Kind::new("AVVideoCompositionInstruction");

/// Registers the instruction classes and, with them, the layer instruction classes.
pub(super) fn register() {
    layer_instructions::register();

    INSTRUCTIONS.define();
    let instruction_class = INSTRUCTIONS.class();
    methods(
        instruction_class,
        &[
            ("timeRange", instruction_time_range as usize),
            ("backgroundColor", instruction_background_color as usize),
            ("layerInstructions", instruction_layer_instructions as usize),
            ("enablePostProcessing", instruction_enable_post_processing as usize),
            ("requiredSourceTrackIDs", instruction_required_tracks as usize),
            (
                "requiredSourceSampleDataTrackIDs",
                instruction_required_sample_data_tracks as usize,
            ),
            ("passthroughTrackID", instruction_passthrough_track_id as usize),
            ("containsTweening", instruction_contains_tweening as usize),
            ("copyWithZone:", instruction_copy as usize),
            ("mutableCopyWithZone:", instruction_mutable_copy as usize),
        ],
    );

    let mutable_instruction = define_class(
        "AVMutableVideoCompositionInstruction",
        "AVVideoCompositionInstruction",
        OBJECT_SIZE,
    );
    class_methods(
        mutable_instruction,
        &[("videoCompositionInstruction", mutable_instruction_make as usize)],
    );
    methods(
        mutable_instruction,
        &[
            ("setTimeRange:", instruction_set_time_range as usize),
            ("setBackgroundColor:", instruction_set_background_color as usize),
            ("setLayerInstructions:", instruction_set_layer_instructions as usize),
            (
                "setEnablePostProcessing:",
                instruction_set_enable_post_processing as usize,
            ),
            (
                "setRequiredSourceSampleDataTrackIDs:",
                instruction_set_required_sample_data_tracks as usize,
            ),
        ],
    );
}

/// Allocates a `+1` retained `AVMutableVideoCompositionInstruction` covering `time_range`.
pub(super) fn make_instruction(time_range: CmTimeRange, layer_instructions: Vec<Id>) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("AVMutableVideoCompositionInstruction"));
    INSTRUCTIONS.adopt(
        instance,
        Mutex::new(InstructionState {
            time_range,
            background_color: 0,
            layer_instructions,
            enable_post_processing: true,
            required_sample_data_track_ids: Vec::new(),
        }),
    )
}

/// Reads the `timeRange` of any built-in or custom `AVVideoCompositionInstruction`.
pub(super) fn read_instruction_time_range(instruction: Id) -> CmTimeRange {
    if let Some(lock) = INSTRUCTIONS.value(instruction) {
        return lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).time_range;
    }
    let selector = runtime::sel("timeRange");
    if let Some(implementation) = runtime::imp_for(instruction, selector) {
        let query: extern "C" fn(Id, Sel) -> CmTimeRange = unsafe { std::mem::transmute(implementation) };
        return query(instruction, selector);
    }
    CmTimeRange::default()
}

/// Reads the required source track IDs of any built-in or custom instruction.
pub(super) fn read_instruction_source_tracks(instruction: Id) -> Vec<i32> {
    if let Some(lock) = INSTRUCTIONS.value(instruction) {
        let layers = lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .layer_instructions
            .clone();
        return layers
            .into_iter()
            .map(track_of_layer)
            .filter(|&track_id| track_id > 0)
            .collect();
    }
    if runtime::responds(instruction, "requiredSourceTrackIDs") {
        let array = runtime::send(instruction, "requiredSourceTrackIDs", &[]);
        let ids: Vec<i32> = collections::array_items(array)
            .into_iter()
            .map(|number| collections::number_as_f64(number) as i32)
            .filter(|&track_id| track_id > 0)
            .collect();
        if !ids.is_empty() {
            return ids;
        }
    }
    if runtime::responds(instruction, "layerInstructions") {
        let array = runtime::send(instruction, "layerInstructions", &[]);
        return collections::array_items(array)
            .into_iter()
            .map(|layer| runtime::send(layer, "trackID", &[]) as i32)
            .filter(|&track_id| track_id > 0)
            .collect();
    }
    Vec::new()
}

/// Evaluates `backgroundColor` and all `layerInstructions` for a built-in instruction at `seconds`.
pub(super) fn evaluate_instruction(instruction: Id, seconds: f64) -> Option<(Id, Vec<EvaluatedLayer>)> {
    let (background_color, layers) = if let Some(lock) = INSTRUCTIONS.value(instruction) {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (
            counted::retain(state.background_color),
            state
                .layer_instructions
                .iter()
                .copied()
                .map(counted::retain)
                .collect::<Vec<_>>(),
        )
    } else if runtime::responds(instruction, "layerInstructions") {
        let color = if runtime::responds(instruction, "backgroundColor") {
            counted::retain(runtime::send(instruction, "backgroundColor", &[]))
        } else {
            0
        };
        let list: Vec<Id> = collections::array_items(runtime::send(instruction, "layerInstructions", &[]))
            .into_iter()
            .map(counted::retain)
            .collect();
        (color, list)
    } else {
        return None;
    };
    let mut evaluated = Vec::with_capacity(layers.len());
    for layer in layers {
        evaluated.push(evaluate_layer_instruction(layer, seconds));
        counted::release(layer);
    }
    Some((background_color, evaluated))
}

fn ensure_instruction_state(object: Id) -> &'static Mutex<InstructionState> {
    if let Some(lock) = INSTRUCTIONS.value(object) {
        return lock;
    }
    INSTRUCTIONS.adopt(
        object,
        Mutex::new(InstructionState {
            time_range: CmTimeRange::default(),
            background_color: 0,
            layer_instructions: Vec::new(),
            enable_post_processing: true,
            required_sample_data_track_ids: Vec::new(),
        }),
    );
    INSTRUCTIONS.value(object).expect("instruction just adopted")
}

fn clone_instruction(source: Id, mutable: bool) -> Id {
    let class_name = if mutable {
        "AVMutableVideoCompositionInstruction"
    } else {
        "AVVideoCompositionInstruction"
    };
    let state = ensure_instruction_state(source)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let copy = InstructionState {
        time_range: state.time_range,
        background_color: counted::retain(state.background_color),
        layer_instructions: state
            .layer_instructions
            .iter()
            .copied()
            .map(|layer| {
                if is_built_in(layer) {
                    clone_layer(layer, false)
                } else {
                    counted::retain(layer)
                }
            })
            .collect(),
        enable_post_processing: state.enable_post_processing,
        required_sample_data_track_ids: state
            .required_sample_data_track_ids
            .iter()
            .copied()
            .map(counted::retain)
            .collect(),
    };
    drop(state);
    let instance = runtime::alloc_instance(runtime::class_named(class_name));
    INSTRUCTIONS.adopt(instance, Mutex::new(copy))
}

extern "C" fn mutable_instruction_make(class: Class, _: Sel) -> Id {
    let instance = runtime::alloc_instance(class);
    ensure_instruction_state(instance);
    counted::autorelease(instance)
}

extern "C" fn instruction_time_range(this: Id, _: Sel) -> CmTimeRange {
    ensure_instruction_state(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .time_range
}

extern "C" fn instruction_set_time_range(this: Id, _: Sel, range: CmTimeRange) {
    ensure_instruction_state(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .time_range = range;
}

extern "C" fn instruction_background_color(this: Id, _: Sel) -> Id {
    ensure_instruction_state(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .background_color
}

extern "C" fn instruction_set_background_color(this: Id, _: Sel, color: Id) {
    let old = {
        let mut state = ensure_instruction_state(this)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::replace(&mut state.background_color, counted::retain(color))
    };
    counted::release(old);
}

extern "C" fn instruction_layer_instructions(this: Id, _: Sel) -> Id {
    let items = ensure_instruction_state(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .layer_instructions
        .clone();
    collections::array_autoreleased(&items)
}

extern "C" fn instruction_set_layer_instructions(this: Id, _: Sel, layers: Id) {
    let copied: Vec<Id> = collections::array_items(layers)
        .into_iter()
        .map(|layer| {
            if is_built_in(layer) {
                clone_layer(layer, false)
            } else {
                counted::retain(layer)
            }
        })
        .collect();
    let old = {
        let mut state = ensure_instruction_state(this)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::replace(&mut state.layer_instructions, copied)
    };
    for layer in old {
        counted::release(layer);
    }
}

extern "C" fn instruction_enable_post_processing(this: Id, _: Sel) -> bool {
    ensure_instruction_state(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .enable_post_processing
}

extern "C" fn instruction_set_enable_post_processing(this: Id, _: Sel, enabled: bool) {
    ensure_instruction_state(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .enable_post_processing = enabled;
}

extern "C" fn instruction_required_tracks(this: Id, _: Sel) -> Id {
    let ids = read_instruction_source_tracks(this);
    let numbers: Vec<Id> = ids
        .into_iter()
        .map(|track_id| collections::number_int(i64::from(track_id)))
        .collect();
    let array = collections::array_autoreleased(&numbers);
    for number in numbers {
        counted::release(number);
    }
    array
}

extern "C" fn instruction_required_sample_data_tracks(this: Id, _: Sel) -> Id {
    let items = ensure_instruction_state(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .required_sample_data_track_ids
        .clone();
    collections::array_autoreleased(&items)
}

extern "C" fn instruction_set_required_sample_data_tracks(this: Id, _: Sel, track_ids: Id) {
    let retained: Vec<Id> = collections::array_items(track_ids)
        .into_iter()
        .map(counted::retain)
        .collect();
    let old = {
        let mut state = ensure_instruction_state(this)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::replace(&mut state.required_sample_data_track_ids, retained)
    };
    for item in old {
        counted::release(item);
    }
}

extern "C" fn instruction_passthrough_track_id(this: Id, _: Sel) -> i32 {
    let state = ensure_instruction_state(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.layer_instructions.len() != 1 || state.background_color != 0 {
        return 0;
    }
    plain_track(state.layer_instructions[0]).unwrap_or(0)
}

extern "C" fn instruction_contains_tweening(this: Id, _: Sel) -> bool {
    let layers = ensure_instruction_state(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .layer_instructions
        .clone();
    if layers.len() > 1 {
        return true;
    }
    layers.into_iter().any(changes_over_time)
}

extern "C" fn instruction_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_instruction(this, false)
}

extern "C" fn instruction_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_instruction(this, true)
}
