//! Metal pipeline state objects, depth-stencil descriptors, and pipeline reflections.
//!
//! Used by `super::{compute_encoder, device, mod, render_encoder}` to compile and hold backend
//! render/compute pipeline handles and depth-stencil test specifications.
//!
//! Uses `super::{backend, constants, libraries, define_metal_class, define_u32_property,
//! define_usize_property, descriptor_parts, write_error}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: pipeline state tables, `register`, sibling builders and handle lookups,
//! Objective-C method handlers, and depth-stencil descriptor property accessors.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::backend::{backend, ComputePipelineSpec, DepthStencilSpec, RenderPipelineSpec, StencilOpSpec};
use super::constants::{COMPARE_ALWAYS, LIBRARY_ERROR_DOMAIN, STENCIL_KEEP};
use super::descriptor_parts::{allow_copies, ensure_child_object, set_copy};
use super::newer::linking::linked_translation;
use super::{define_metal_class, define_u32_property, define_usize_property, write_error};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get};
use crate::apple_objects::runtime::{self, Id, Sel};

const LIBRARY_ERROR_COMPILE_FAILURE: isize = 3;
const LIBRARY_ERROR_FUNCTION_NOT_FOUND: isize = 5;
/// What iPhone chips from the A11 on report.
const COMPUTE_MAX_THREADS_PER_GROUP: usize = 1024;
const COMPUTE_EXECUTION_WIDTH: usize = 32;

struct RenderPipelineState {
    device: Id,
    handle: u64,
    label: String,
}

struct ComputePipelineState {
    device: Id,
    handle: u64,
    label: String,
}

struct DepthStencilState {
    device: Id,
    spec: DepthStencilSpec,
    label: String,
}

static RENDER_PIPELINES: OnceLock<Mutex<HashMap<Id, RenderPipelineState>>> = OnceLock::new();
static COMPUTE_PIPELINES: OnceLock<Mutex<HashMap<Id, ComputePipelineState>>> = OnceLock::new();
static DEPTH_STENCILS: OnceLock<Mutex<HashMap<Id, DepthStencilState>>> = OnceLock::new();

fn render_pipelines() -> &'static Mutex<HashMap<Id, RenderPipelineState>> {
    RENDER_PIPELINES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn compute_pipelines() -> &'static Mutex<HashMap<Id, ComputePipelineState>> {
    COMPUTE_PIPELINES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn depth_stencils() -> &'static Mutex<HashMap<Id, DepthStencilState>> {
    DEPTH_STENCILS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers render/compute pipeline state, depth-stencil state, and reflection classes.
pub(super) fn register() {
    let render_pipeline = define_metal_class("MTLRenderPipelineState", "NSObject", &["MTLRenderPipelineState"]);
    methods(
        render_pipeline,
        &[
            ("device", render_pipeline_device as usize),
            ("label", render_pipeline_label as usize),
        ],
    );

    let compute_pipeline = define_metal_class("MTLComputePipelineState", "NSObject", &["MTLComputePipelineState"]);
    methods(
        compute_pipeline,
        &[
            ("device", compute_pipeline_device as usize),
            ("label", compute_pipeline_label as usize),
            ("maxTotalThreadsPerThreadgroup", compute_max_threads as usize),
            ("threadExecutionWidth", compute_execution_width as usize),
            ("staticThreadgroupMemoryLength", compute_zero as usize),
        ],
    );

    let depth_stencil = define_metal_class("MTLDepthStencilState", "NSObject", &["MTLDepthStencilState"]);
    methods(
        depth_stencil,
        &[
            ("device", depth_stencil_device as usize),
            ("label", depth_stencil_label as usize),
        ],
    );

    let render_reflection = define_metal_class("MTLRenderPipelineReflection", "NSObject", &[]);
    methods(
        render_reflection,
        &[
            ("vertexArguments", reflection_empty_array as usize),
            ("fragmentArguments", reflection_empty_array as usize),
        ],
    );

    let compute_reflection = define_metal_class("MTLComputePipelineReflection", "NSObject", &[]);
    methods(compute_reflection, &[("arguments", reflection_empty_array as usize)]);

    register_depth_stencil_descriptors();
}

fn register_depth_stencil_descriptors() {
    let stencil = define_metal_class("MTLStencilDescriptor", "NSObject", &[]);
    methods(
        stencil,
        &[
            ("stencilCompareFunction", prop_stencil_compare as usize),
            ("setStencilCompareFunction:", prop_set_stencil_compare as usize),
            ("stencilFailureOperation", prop_stencil_fail as usize),
            ("setStencilFailureOperation:", prop_set_stencil_fail as usize),
            ("depthFailureOperation", prop_depth_fail as usize),
            ("setDepthFailureOperation:", prop_set_depth_fail as usize),
            ("depthStencilPassOperation", prop_depth_stencil_pass as usize),
            ("setDepthStencilPassOperation:", prop_set_depth_stencil_pass as usize),
            ("readMask", prop_read_mask as usize),
            ("setReadMask:", prop_set_read_mask as usize),
            ("writeMask", prop_stencil_write_mask as usize),
            ("setWriteMask:", prop_set_stencil_write_mask as usize),
        ],
    );
    let depth_stencil = define_metal_class("MTLDepthStencilDescriptor", "NSObject", &[]);
    methods(
        depth_stencil,
        &[
            ("depthCompareFunction", prop_depth_compare as usize),
            ("setDepthCompareFunction:", prop_set_depth_compare as usize),
            ("isDepthWriteEnabled", prop_depth_write as usize),
            ("setDepthWriteEnabled:", prop_set_depth_write as usize),
            ("frontFaceStencil", prop_front_stencil as usize),
            ("setFrontFaceStencil:", prop_set_front_stencil as usize),
            ("backFaceStencil", prop_back_stencil as usize),
            ("setBackFaceStencil:", prop_set_back_stencil as usize),
            ("label", prop_descriptor_label as usize),
            ("setLabel:", prop_set_descriptor_label as usize),
        ],
    );
    allow_copies(&["MTLStencilDescriptor", "MTLDepthStencilDescriptor"]);
}

fn depth_stencil_spec(descriptor: Id) -> DepthStencilSpec {
    if descriptor == 0 {
        return DepthStencilSpec::default();
    }
    let read_stencil = |key: &'static str| -> Option<StencilOpSpec> {
        let stencil = property_get(descriptor, key).unwrap_or(0) as Id;
        (stencil != 0).then(|| StencilOpSpec {
            compare_function: property_get(stencil, "stencilCompareFunction").unwrap_or(COMPARE_ALWAYS as u64) as usize,
            stencil_failure: property_get(stencil, "stencilFailureOperation").unwrap_or(STENCIL_KEEP as u64) as usize,
            depth_failure: property_get(stencil, "depthFailureOperation").unwrap_or(STENCIL_KEEP as u64) as usize,
            depth_stencil_pass: property_get(stencil, "depthStencilPassOperation").unwrap_or(STENCIL_KEEP as u64)
                as usize,
            read_mask: property_get(stencil, "readMask").unwrap_or(u32::MAX as u64) as u32,
            write_mask: property_get(stencil, "writeMask").unwrap_or(u32::MAX as u64) as u32,
        })
    };
    DepthStencilSpec {
        depth_compare: property_get(descriptor, "depthCompareFunction").unwrap_or(COMPARE_ALWAYS as u64) as usize,
        depth_write_enabled: property_get(descriptor, "depthWriteEnabled").unwrap_or(0) != 0,
        front_stencil: read_stencil("frontFaceStencil"),
        back_stencil: read_stencil("backFaceStencil"),
    }
}

/// Builds a `+1` `MTLRenderPipelineState` backed by a compiled backend pipeline.
pub(super) fn make_render_pipeline_state(
    device: Id,
    descriptor: Id,
    spec: RenderPipelineSpec,
    out_error: *mut Id,
) -> Id {
    let handle = match backend().create_render_pipeline(&spec) {
        Ok(handle) => handle,
        Err(reason) => {
            crate::log!("Metal: render pipeline build failed: {reason}");
            write_error(out_error, LIBRARY_ERROR_DOMAIN, LIBRARY_ERROR_COMPILE_FAILURE, &reason);
            return 0;
        }
    };
    let label_id = property_get(descriptor, "label").unwrap_or(0) as Id;
    let label = if label_id != 0 {
        string::get(label_id)
    } else {
        String::new()
    };
    let object = runtime::alloc_instance(runtime::class_named("MTLRenderPipelineState"));
    render_pipelines()
        .lock()
        .unwrap()
        .insert(object, RenderPipelineState { device, handle, label });
    counted::track(object, |dead| {
        if let Some(state) = render_pipelines().lock().unwrap().remove(&dead) {
            backend().destroy_render_pipeline(state.handle);
        }
    });
    object
}

/// Returns the backend pipeline handle for an `MTLRenderPipelineState`, or `0`.
pub(super) fn render_pipeline_handle(object: Id) -> u64 {
    render_pipelines()
        .lock()
        .unwrap()
        .get(&object)
        .map(|state| state.handle)
        .unwrap_or(0)
}

/// Builds a `+1` `MTLComputePipelineState` from an `MTLFunction`.
pub(super) fn make_compute_pipeline_state(device: Id, function: Id, out_error: *mut Id) -> Id {
    make_linked_compute_pipeline(device, function, 0, out_error)
}

/// The same with the functions a pipeline descriptor links to the kernel.
pub(super) fn make_linked_compute_pipeline(device: Id, function: Id, descriptor: Id, out_error: *mut Id) -> Id {
    let found = linked_translation(function, descriptor);
    let Some(found) = found else {
        write_error(
            out_error,
            LIBRARY_ERROR_DOMAIN,
            LIBRARY_ERROR_FUNCTION_NOT_FOUND,
            "Compute function is nil or invalid",
        );
        return 0;
    };
    let translated = match found {
        Ok(translated) => translated,
        Err(reason) => {
            write_error(out_error, LIBRARY_ERROR_DOMAIN, LIBRARY_ERROR_COMPILE_FAILURE, &reason);
            return 0;
        }
    };
    let spec = ComputePipelineSpec {
        compute_function: translated,
    };
    let handle = match backend().create_compute_pipeline(&spec) {
        Ok(handle) => handle,
        Err(reason) => {
            crate::log!("Metal: compute pipeline build failed: {reason}");
            write_error(out_error, LIBRARY_ERROR_DOMAIN, LIBRARY_ERROR_COMPILE_FAILURE, &reason);
            return 0;
        }
    };
    let object = runtime::alloc_instance(runtime::class_named("MTLComputePipelineState"));
    compute_pipelines().lock().unwrap().insert(
        object,
        ComputePipelineState {
            device,
            handle,
            label: String::new(),
        },
    );
    counted::track(object, |dead| {
        if let Some(state) = compute_pipelines().lock().unwrap().remove(&dead) {
            backend().destroy_compute_pipeline(state.handle);
        }
    });
    object
}

/// Returns the backend compute pipeline handle for an `MTLComputePipelineState`, or `0`.
pub(super) fn compute_pipeline_handle(object: Id) -> u64 {
    compute_pipelines()
        .lock()
        .unwrap()
        .get(&object)
        .map(|state| state.handle)
        .unwrap_or(0)
}

/// Builds a `+1` `MTLDepthStencilState` from an `MTLDepthStencilDescriptor`.
pub(super) fn make_depth_stencil_state(device: Id, descriptor: Id) -> Id {
    let spec = depth_stencil_spec(descriptor);
    let label_id = property_get(descriptor, "label").unwrap_or(0) as Id;
    let label = if label_id != 0 {
        string::get(label_id)
    } else {
        String::new()
    };
    let object = runtime::alloc_instance(runtime::class_named("MTLDepthStencilState"));
    depth_stencils()
        .lock()
        .unwrap()
        .insert(object, DepthStencilState { device, spec, label });
    counted::track(object, |dead| {
        depth_stencils().lock().unwrap().remove(&dead);
    });
    object
}

/// Returns the `DepthStencilSpec` stored in an `MTLDepthStencilState`.
pub(super) fn depth_stencil_state_spec(object: Id) -> Option<DepthStencilSpec> {
    depth_stencils().lock().unwrap().get(&object).map(|state| state.spec)
}

extern "C" fn render_pipeline_device(this: Id, _: Sel) -> Id {
    render_pipelines()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.device)
        .unwrap_or(0)
}

extern "C" fn render_pipeline_label(this: Id, _: Sel) -> Id {
    render_pipelines()
        .lock()
        .unwrap()
        .get(&this)
        .filter(|state| !state.label.is_empty())
        .map(|state| string::make(&state.label))
        .unwrap_or(0)
}

extern "C" fn compute_pipeline_device(this: Id, _: Sel) -> Id {
    compute_pipelines()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.device)
        .unwrap_or(0)
}

extern "C" fn compute_pipeline_label(this: Id, _: Sel) -> Id {
    compute_pipelines()
        .lock()
        .unwrap()
        .get(&this)
        .filter(|state| !state.label.is_empty())
        .map(|state| string::make(&state.label))
        .unwrap_or(0)
}

extern "C" fn compute_max_threads(_this: Id, _: Sel) -> usize {
    backend().most_group_threads().min(COMPUTE_MAX_THREADS_PER_GROUP)
}

extern "C" fn compute_execution_width(_this: Id, _: Sel) -> usize {
    backend().threads_in_step().unwrap_or(COMPUTE_EXECUTION_WIDTH)
}

extern "C" fn compute_zero(_this: Id, _: Sel) -> usize {
    0
}

extern "C" fn depth_stencil_device(this: Id, _: Sel) -> Id {
    depth_stencils()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.device)
        .unwrap_or(0)
}

extern "C" fn depth_stencil_label(this: Id, _: Sel) -> Id {
    depth_stencils()
        .lock()
        .unwrap()
        .get(&this)
        .filter(|state| !state.label.is_empty())
        .map(|state| string::make(&state.label))
        .unwrap_or(0)
}

extern "C" fn reflection_empty_array(_this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

define_property!(prop_descriptor_label, prop_set_descriptor_label, "label", copy, 0);
define_usize_property!(
    prop_stencil_compare,
    prop_set_stencil_compare,
    "stencilCompareFunction",
    COMPARE_ALWAYS
);
define_usize_property!(
    prop_stencil_fail,
    prop_set_stencil_fail,
    "stencilFailureOperation",
    STENCIL_KEEP
);
define_usize_property!(
    prop_depth_fail,
    prop_set_depth_fail,
    "depthFailureOperation",
    STENCIL_KEEP
);
define_usize_property!(
    prop_depth_stencil_pass,
    prop_set_depth_stencil_pass,
    "depthStencilPassOperation",
    STENCIL_KEEP
);
define_u32_property!(prop_read_mask, prop_set_read_mask, "readMask", u32::MAX);
define_u32_property!(
    prop_stencil_write_mask,
    prop_set_stencil_write_mask,
    "writeMask",
    u32::MAX
);
define_usize_property!(
    prop_depth_compare,
    prop_set_depth_compare,
    "depthCompareFunction",
    COMPARE_ALWAYS
);
define_property!(prop_depth_write, prop_set_depth_write, "depthWriteEnabled", bool, false);

// Both stencil descriptors are `null_resettable`: reading one never gives `nil`.
extern "C" fn prop_front_stencil(this: Id, _: Sel) -> Id {
    ensure_child_object(this, "frontFaceStencil", "MTLStencilDescriptor")
}
extern "C" fn prop_set_front_stencil(this: Id, _: Sel, value: Id) {
    set_copy(this, "frontFaceStencil", value);
}
extern "C" fn prop_back_stencil(this: Id, _: Sel) -> Id {
    ensure_child_object(this, "backFaceStencil", "MTLStencilDescriptor")
}
extern "C" fn prop_set_back_stencil(this: Id, _: Sel, value: Id) {
    set_copy(this, "backFaceStencil", value);
}
