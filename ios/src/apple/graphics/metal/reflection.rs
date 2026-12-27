//! Metal pipeline reflection objects (`MTLRenderPipelineReflection`, `MTLComputePipelineReflection`, and argument types).
//!
//! Covers `MTLArgument`, `MTLStructType`, `MTLStructMember`, `MTLArrayType`, `MTLPointerType`, and `MTLType`.
//!
//! Used by `super::{device, mod, pipelines}` to return real shader argument, binding, struct
//! member, size, and byte-offset reflection from translated MSL and AIR shaders.
//!
//! Uses `super::define_metal_class`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::metal_shaders`, `crate::apple::shared::{counted, object}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: state tables, `register`, reflection builders (`make_render_reflection`,
//! `make_compute_reflection`), and Objective-C accessor handlers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::define_metal_class;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::metal_shaders::{
    ReflectedArgument, ReflectedArgumentKind, ReflectedArray, ReflectedMember, ReflectedStruct, TranslatedFunction,
    DATA_TYPE_ARRAY, DATA_TYPE_POINTER, DATA_TYPE_STRUCT,
};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

struct RenderReflectionState {
    vertex_arguments: Vec<ReflectedArgument>,
    fragment_arguments: Vec<ReflectedArgument>,
}

struct ComputeReflectionState {
    arguments: Vec<ReflectedArgument>,
}

struct PointerReflectionState {
    element_type: usize,
    access: usize,
    alignment: usize,
    data_size: usize,
    element_struct: Option<ReflectedStruct>,
    element_array: Option<ReflectedArray>,
}

static RENDER_REFLECTIONS: OnceLock<Mutex<HashMap<Id, RenderReflectionState>>> = OnceLock::new();
static COMPUTE_REFLECTIONS: OnceLock<Mutex<HashMap<Id, ComputeReflectionState>>> = OnceLock::new();
static ARGUMENTS: OnceLock<Mutex<HashMap<Id, ReflectedArgument>>> = OnceLock::new();
static STRUCT_TYPES: OnceLock<Mutex<HashMap<Id, ReflectedStruct>>> = OnceLock::new();
static STRUCT_MEMBERS: OnceLock<Mutex<HashMap<Id, ReflectedMember>>> = OnceLock::new();
static ARRAY_TYPES: OnceLock<Mutex<HashMap<Id, ReflectedArray>>> = OnceLock::new();
static POINTER_TYPES: OnceLock<Mutex<HashMap<Id, PointerReflectionState>>> = OnceLock::new();

fn render_reflections() -> &'static Mutex<HashMap<Id, RenderReflectionState>> {
    RENDER_REFLECTIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn compute_reflections() -> &'static Mutex<HashMap<Id, ComputeReflectionState>> {
    COMPUTE_REFLECTIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn arguments() -> &'static Mutex<HashMap<Id, ReflectedArgument>> {
    ARGUMENTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn struct_types() -> &'static Mutex<HashMap<Id, ReflectedStruct>> {
    STRUCT_TYPES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn struct_members() -> &'static Mutex<HashMap<Id, ReflectedMember>> {
    STRUCT_MEMBERS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn array_types() -> &'static Mutex<HashMap<Id, ReflectedArray>> {
    ARRAY_TYPES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pointer_types() -> &'static Mutex<HashMap<Id, PointerReflectionState>> {
    POINTER_TYPES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers Metal reflection Objective-C classes and protocols.
pub(super) fn register() {
    let base_type = define_metal_class("MTLType", "NSObject", &[]);
    methods(base_type, &[("dataType", base_type_none as usize)]);

    let struct_member = define_metal_class("MTLStructMember", "NSObject", &[]);
    methods(
        struct_member,
        &[
            ("name", member_name as usize),
            ("offset", member_offset as usize),
            ("dataType", member_data_type as usize),
            ("structType", member_struct_type as usize),
            ("arrayType", member_array_type as usize),
            ("pointerType", member_nil as usize),
            ("argumentIndex", member_zero as usize),
        ],
    );

    let struct_type = define_metal_class("MTLStructType", "MTLType", &[]);
    methods(
        struct_type,
        &[
            ("dataType", struct_type_code as usize),
            ("members", struct_type_members as usize),
            ("memberByName:", struct_type_member_by_name as usize),
        ],
    );

    let array_type = define_metal_class("MTLArrayType", "MTLType", &[]);
    methods(
        array_type,
        &[
            ("dataType", array_type_code as usize),
            ("elementType", array_element_type as usize),
            ("arrayLength", array_length as usize),
            ("stride", array_stride as usize),
            ("argumentIndexStride", array_stride as usize),
            ("elementStructType", array_element_struct as usize),
            ("elementArrayType", array_element_array as usize),
        ],
    );

    let pointer_type = define_metal_class("MTLPointerType", "MTLType", &[]);
    methods(
        pointer_type,
        &[
            ("dataType", pointer_type_code as usize),
            ("elementType", pointer_element_type as usize),
            ("access", pointer_access as usize),
            ("alignment", pointer_alignment as usize),
            ("dataSize", pointer_data_size as usize),
            ("elementStructType", pointer_element_struct as usize),
            ("elementArrayType", pointer_element_array as usize),
            ("elementIsArgumentBuffer", pointer_false as usize),
        ],
    );

    let argument = define_metal_class("MTLArgument", "NSObject", &["MTLBinding", "MTLBufferBinding"]);
    methods(
        argument,
        &[
            ("name", argument_name as usize),
            ("type", argument_type as usize),
            ("access", argument_access as usize),
            ("index", argument_index as usize),
            ("isActive", argument_is_active as usize),
            ("isUsed", argument_is_active as usize),
            ("bufferAlignment", argument_buffer_alignment as usize),
            ("bufferDataSize", argument_buffer_data_size as usize),
            ("bufferDataType", argument_buffer_data_type as usize),
            ("bufferStructType", argument_buffer_struct as usize),
            ("bufferPointerType", argument_buffer_pointer as usize),
            ("threadgroupMemoryAlignment", argument_buffer_alignment as usize),
            ("threadgroupMemoryDataSize", argument_buffer_data_size as usize),
            ("textureType", argument_texture_type as usize),
            ("textureDataType", argument_texture_data_type as usize),
            ("isDepthTexture", argument_is_depth_texture as usize),
            ("arrayLength", argument_array_length as usize),
        ],
    );

    let render_reflection = define_metal_class("MTLRenderPipelineReflection", "NSObject", &[]);
    methods(
        render_reflection,
        &[
            ("vertexArguments", render_vertex_arguments as usize),
            ("fragmentArguments", render_fragment_arguments as usize),
            ("vertexBindings", render_vertex_arguments as usize),
            ("fragmentBindings", render_fragment_arguments as usize),
            ("tileArguments", empty_array as usize),
            ("tileBindings", empty_array as usize),
            ("objectArguments", empty_array as usize),
            ("meshArguments", empty_array as usize),
        ],
    );

    let compute_reflection = define_metal_class("MTLComputePipelineReflection", "NSObject", &[]);
    methods(
        compute_reflection,
        &[
            ("arguments", compute_arguments as usize),
            ("bindings", compute_arguments as usize),
        ],
    );
}

/// Builds an autoreleased `MTLRenderPipelineReflection` from translated vertex/fragment stages.
pub(super) fn make_render_reflection(vertex: Option<&TranslatedFunction>, fragment: Option<&TranslatedFunction>) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MTLRenderPipelineReflection"));
    render_reflections().lock().unwrap().insert(
        object,
        RenderReflectionState {
            vertex_arguments: vertex.map(|item| item.reflected_arguments.clone()).unwrap_or_default(),
            fragment_arguments: fragment
                .map(|item| item.reflected_arguments.clone())
                .unwrap_or_default(),
        },
    );
    counted::track(object, |dead| {
        render_reflections().lock().unwrap().remove(&dead);
    });
    counted::autorelease(object)
}

/// Builds an autoreleased `MTLComputePipelineReflection` from a translated compute kernel.
pub(super) fn make_compute_reflection(compute: Option<&TranslatedFunction>) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MTLComputePipelineReflection"));
    compute_reflections().lock().unwrap().insert(
        object,
        ComputeReflectionState {
            arguments: compute.map(|item| item.reflected_arguments.clone()).unwrap_or_default(),
        },
    );
    counted::track(object, |dead| {
        compute_reflections().lock().unwrap().remove(&dead);
    });
    counted::autorelease(object)
}

fn make_argument_array(items: &[ReflectedArgument]) -> Id {
    let objects: Vec<Id> = items
        .iter()
        .map(|item| {
            let object = runtime::alloc_instance(runtime::class_named("MTLArgument"));
            arguments().lock().unwrap().insert(object, item.clone());
            counted::track(object, |dead| {
                arguments().lock().unwrap().remove(&dead);
            });
            counted::autorelease(object)
        })
        .collect();
    collections::array_autoreleased(&objects)
}

fn make_struct_type(structure: ReflectedStruct) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MTLStructType"));
    struct_types().lock().unwrap().insert(object, structure);
    counted::track(object, |dead| {
        struct_types().lock().unwrap().remove(&dead);
    });
    counted::autorelease(object)
}

fn make_struct_member(member: ReflectedMember) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MTLStructMember"));
    struct_members().lock().unwrap().insert(object, member);
    counted::track(object, |dead| {
        struct_members().lock().unwrap().remove(&dead);
    });
    counted::autorelease(object)
}

fn make_array_type(array: ReflectedArray) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MTLArrayType"));
    array_types().lock().unwrap().insert(object, array);
    counted::track(object, |dead| {
        array_types().lock().unwrap().remove(&dead);
    });
    counted::autorelease(object)
}

extern "C" fn base_type_none(_this: Id, _: Sel) -> usize {
    0
}

extern "C" fn struct_type_code(_this: Id, _: Sel) -> usize {
    DATA_TYPE_STRUCT
}

extern "C" fn array_type_code(_this: Id, _: Sel) -> usize {
    DATA_TYPE_ARRAY
}

extern "C" fn pointer_type_code(_this: Id, _: Sel) -> usize {
    DATA_TYPE_POINTER
}

extern "C" fn empty_array(_this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn render_vertex_arguments(this: Id, _: Sel) -> Id {
    let items = render_reflections()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.vertex_arguments.clone())
        .unwrap_or_default();
    make_argument_array(&items)
}

extern "C" fn render_fragment_arguments(this: Id, _: Sel) -> Id {
    let items = render_reflections()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.fragment_arguments.clone())
        .unwrap_or_default();
    make_argument_array(&items)
}

extern "C" fn compute_arguments(this: Id, _: Sel) -> Id {
    let items = compute_reflections()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.arguments.clone())
        .unwrap_or_default();
    make_argument_array(&items)
}

extern "C" fn argument_name(this: Id, _: Sel) -> Id {
    arguments()
        .lock()
        .unwrap()
        .get(&this)
        .map(|item| string::make(&item.name))
        .unwrap_or(0)
}

extern "C" fn argument_type(this: Id, _: Sel) -> usize {
    arguments()
        .lock()
        .unwrap()
        .get(&this)
        .map(|item| match item.kind {
            ReflectedArgumentKind::Buffer => 0,
            ReflectedArgumentKind::ThreadgroupMemory => 1,
            ReflectedArgumentKind::Texture => 2,
            ReflectedArgumentKind::Sampler => 3,
        })
        .unwrap_or(0)
}

extern "C" fn argument_access(this: Id, _: Sel) -> usize {
    arguments().lock().unwrap().get(&this).map_or(0, |item| item.access)
}

extern "C" fn argument_index(this: Id, _: Sel) -> usize {
    arguments().lock().unwrap().get(&this).map_or(0, |item| item.index)
}

extern "C" fn argument_is_active(this: Id, _: Sel) -> bool {
    arguments().lock().unwrap().get(&this).is_some_and(|item| item.active)
}

extern "C" fn argument_buffer_alignment(this: Id, _: Sel) -> usize {
    arguments()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |item| item.buffer_alignment)
}

extern "C" fn argument_buffer_data_size(this: Id, _: Sel) -> usize {
    arguments()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |item| item.buffer_data_size)
}

extern "C" fn argument_buffer_data_type(this: Id, _: Sel) -> usize {
    arguments()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |item| item.buffer_data_type)
}

extern "C" fn argument_buffer_struct(this: Id, _: Sel) -> Id {
    let found = arguments()
        .lock()
        .unwrap()
        .get(&this)
        .and_then(|item| item.buffer_struct.clone());
    found.map_or(0, make_struct_type)
}

extern "C" fn argument_buffer_pointer(this: Id, _: Sel) -> Id {
    let state = arguments().lock().unwrap().get(&this).and_then(|item| {
        matches!(item.kind, ReflectedArgumentKind::Buffer).then(|| PointerReflectionState {
            element_type: item.buffer_data_type,
            access: item.access,
            alignment: item.buffer_alignment,
            data_size: item.buffer_data_size,
            element_struct: item.buffer_struct.clone(),
            element_array: item.buffer_array.clone(),
        })
    });
    let Some(pointer) = state else {
        return 0;
    };
    let object = runtime::alloc_instance(runtime::class_named("MTLPointerType"));
    pointer_types().lock().unwrap().insert(object, pointer);
    counted::track(object, |dead| {
        pointer_types().lock().unwrap().remove(&dead);
    });
    counted::autorelease(object)
}

extern "C" fn argument_texture_type(this: Id, _: Sel) -> usize {
    arguments()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |item| item.texture_type)
}

extern "C" fn argument_texture_data_type(this: Id, _: Sel) -> usize {
    arguments()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |item| item.texture_data_type)
}

extern "C" fn argument_is_depth_texture(this: Id, _: Sel) -> bool {
    arguments()
        .lock()
        .unwrap()
        .get(&this)
        .is_some_and(|item| item.is_depth_texture)
}

extern "C" fn argument_array_length(this: Id, _: Sel) -> usize {
    arguments()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(1, |item| item.array_length)
}

extern "C" fn struct_type_members(this: Id, _: Sel) -> Id {
    let members = struct_types()
        .lock()
        .unwrap()
        .get(&this)
        .map(|structure| structure.members.clone())
        .unwrap_or_default();
    let objects: Vec<Id> = members.into_iter().map(make_struct_member).collect();
    collections::array_autoreleased(&objects)
}

extern "C" fn struct_type_member_by_name(this: Id, _: Sel, name: Id) -> Id {
    if name == 0 {
        return 0;
    }
    let wanted = string::get(name);
    let found = struct_types()
        .lock()
        .unwrap()
        .get(&this)
        .and_then(|structure| structure.members.iter().find(|member| member.name == wanted).cloned());
    found.map_or(0, make_struct_member)
}

extern "C" fn member_name(this: Id, _: Sel) -> Id {
    struct_members()
        .lock()
        .unwrap()
        .get(&this)
        .map(|member| string::make(&member.name))
        .unwrap_or(0)
}

extern "C" fn member_offset(this: Id, _: Sel) -> usize {
    struct_members()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |member| member.offset)
}

extern "C" fn member_data_type(this: Id, _: Sel) -> usize {
    struct_members()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |member| member.data_type)
}

extern "C" fn member_struct_type(this: Id, _: Sel) -> Id {
    let found = struct_members()
        .lock()
        .unwrap()
        .get(&this)
        .and_then(|member| member.struct_type.clone());
    found.map_or(0, make_struct_type)
}

extern "C" fn member_array_type(this: Id, _: Sel) -> Id {
    let found = struct_members()
        .lock()
        .unwrap()
        .get(&this)
        .and_then(|member| member.array_type.clone());
    found.map_or(0, make_array_type)
}

extern "C" fn member_nil(_this: Id, _: Sel) -> Id {
    0
}

extern "C" fn member_zero(_this: Id, _: Sel) -> usize {
    0
}

extern "C" fn array_element_type(this: Id, _: Sel) -> usize {
    array_types()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |array| array.element_type)
}

extern "C" fn array_length(this: Id, _: Sel) -> usize {
    array_types()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |array| array.array_length)
}

extern "C" fn array_stride(this: Id, _: Sel) -> usize {
    array_types().lock().unwrap().get(&this).map_or(0, |array| array.stride)
}

extern "C" fn array_element_struct(this: Id, _: Sel) -> Id {
    let found = array_types()
        .lock()
        .unwrap()
        .get(&this)
        .and_then(|array| array.element_struct.clone());
    found.map_or(0, make_struct_type)
}

extern "C" fn array_element_array(this: Id, _: Sel) -> Id {
    let found = array_types()
        .lock()
        .unwrap()
        .get(&this)
        .and_then(|array| array.element_array.as_deref().cloned());
    found.map_or(0, make_array_type)
}

extern "C" fn pointer_element_type(this: Id, _: Sel) -> usize {
    pointer_types()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |pointer| pointer.element_type)
}

extern "C" fn pointer_access(this: Id, _: Sel) -> usize {
    pointer_types()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |pointer| pointer.access)
}

extern "C" fn pointer_alignment(this: Id, _: Sel) -> usize {
    pointer_types()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |pointer| pointer.alignment)
}

extern "C" fn pointer_data_size(this: Id, _: Sel) -> usize {
    pointer_types()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |pointer| pointer.data_size)
}

extern "C" fn pointer_element_struct(this: Id, _: Sel) -> Id {
    let found = pointer_types()
        .lock()
        .unwrap()
        .get(&this)
        .and_then(|pointer| pointer.element_struct.clone());
    found.map_or(0, make_struct_type)
}

extern "C" fn pointer_element_array(this: Id, _: Sel) -> Id {
    let found = pointer_types()
        .lock()
        .unwrap()
        .get(&this)
        .and_then(|pointer| pointer.element_array.clone());
    found.map_or(0, make_array_type)
}

extern "C" fn pointer_false(_this: Id, _: Sel) -> bool {
    false
}
