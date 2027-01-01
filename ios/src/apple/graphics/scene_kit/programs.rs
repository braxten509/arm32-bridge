//! `SCNProgram` custom shader containers, `SCNBufferStream`, custom KVC uniforms, and `SCNTechnique`.
//!
//! Used by `super::{material, program_draw, chip}` so games configuring Metal `SCNProgram`
//! functions, `handleBindingOfBufferNamed:frequency:usingBlock:`, shader modifier uniforms via
//! `setValue:forKey:`, or `SCNTechnique` multipass post-processing render with real GPU pipelines.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted, object,
//! properties}`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: state tables (`BUFFER_STREAMS`, `BINDINGS`, `CUSTOM_VALUES`), `register`,
//! Rust accessors for `program_draw`, and Objective-C method handlers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods, register_empty_protocol};
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const OBJECT_INSTANCE_SIZE: usize = 8;

/// Stored `handleBindingOfBufferNamed:frequency:usingBlock:` callback on an `SCNProgram`.
#[derive(Clone, Copy)]
pub(super) struct BufferBinding {
    pub(super) block: usize,
}

type BufferBindingMap = HashMap<Id, HashMap<String, BufferBinding>>;
type CustomValueMap = HashMap<Id, HashMap<String, Id>>;
type StreamMap = HashMap<Id, Vec<u8>>;

static BUFFER_BINDINGS: OnceLock<Mutex<BufferBindingMap>> = OnceLock::new();
static CUSTOM_VALUES: OnceLock<Mutex<CustomValueMap>> = OnceLock::new();
static BUFFER_STREAMS: OnceLock<Mutex<StreamMap>> = OnceLock::new();

fn buffer_bindings() -> &'static Mutex<BufferBindingMap> {
    BUFFER_BINDINGS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn custom_values() -> &'static Mutex<CustomValueMap> {
    CUSTOM_VALUES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn buffer_streams() -> &'static Mutex<StreamMap> {
    BUFFER_STREAMS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `SCNProgram`, `SCNBufferStream`, `SCNTechnique`, and KVC shader-uniform hooks on
/// `SCNMaterial` and `SCNGeometry`.
pub(super) fn register() {
    let stream_protocol = register_empty_protocol("SCNBufferStream");
    let stream_class = define_class("SCNBufferStream", "NSObject", OBJECT_INSTANCE_SIZE);
    runtime::add_protocols(stream_class, &[stream_protocol]);
    methods(stream_class, &[("writeBytes:length:", stream_write_bytes as usize)]);

    let program_class = define_class("SCNProgram", "NSObject", OBJECT_INSTANCE_SIZE);
    counted::count_class(program_class);
    class_methods(
        program_class,
        &[
            ("alloc", program_alloc as usize),
            ("allocWithZone:", program_alloc_with_zone as usize),
            ("program", program_create as usize),
        ],
    );
    methods(
        program_class,
        &[
            ("vertexShader", program_vertex_shader as usize),
            ("setVertexShader:", program_set_vertex_shader as usize),
            ("fragmentShader", program_fragment_shader as usize),
            ("setFragmentShader:", program_set_fragment_shader as usize),
            ("vertexFunctionName", program_vertex_function as usize),
            ("setVertexFunctionName:", program_set_vertex_function as usize),
            ("fragmentFunctionName", program_fragment_function as usize),
            ("setFragmentFunctionName:", program_set_fragment_function as usize),
            ("library", program_library as usize),
            ("setLibrary:", program_set_library as usize),
            ("isOpaque", program_opaque as usize),
            ("setOpaque:", program_set_opaque as usize),
            ("delegate", program_delegate as usize),
            ("setDelegate:", program_set_delegate as usize),
            (
                "handleBindingOfBufferNamed:frequency:usingBlock:",
                program_handle_buffer_binding as usize,
            ),
            ("setSemantic:forSymbol:options:", program_set_semantic as usize),
            ("semanticForSymbol:", program_semantic_for_symbol as usize),
        ],
    );

    let technique_class = define_class("SCNTechnique", "NSObject", OBJECT_INSTANCE_SIZE);
    counted::count_class(technique_class);
    class_methods(
        technique_class,
        &[
            ("alloc", technique_alloc as usize),
            ("allocWithZone:", technique_alloc_with_zone as usize),
            ("techniqueWithDictionary:", technique_with_dictionary as usize),
            ("techniqueBySequencingTechniques:", technique_by_sequencing as usize),
        ],
    );
    methods(
        technique_class,
        &[
            ("dictionaryRepresentation", technique_dictionary as usize),
            ("objectForKeyedSubscript:", custom_object_for_key as usize),
            ("setObject:forKeyedSubscript:", custom_set_object_for_key as usize),
            ("valueForUndefinedKey:", custom_object_for_key as usize),
            ("setValue:forUndefinedKey:", custom_set_value_for_key as usize),
            ("handleBindingOfSymbol:usingBlock:", shadable_handle_symbol as usize),
            ("copyWithZone:", technique_copy as usize),
        ],
    );

    for class_name in ["SCNMaterial", "SCNGeometry"] {
        let class = runtime::class_named(class_name);
        if class != 0 {
            methods(
                class,
                &[
                    ("valueForUndefinedKey:", custom_object_for_key as usize),
                    ("setValue:forUndefinedKey:", custom_set_value_for_key as usize),
                    ("objectForKeyedSubscript:", custom_object_for_key as usize),
                    ("setObject:forKeyedSubscript:", custom_set_object_for_key as usize),
                    ("handleBindingOfSymbol:usingBlock:", shadable_handle_symbol as usize),
                    ("handleUnbindingOfSymbol:usingBlock:", shadable_handle_symbol as usize),
                ],
            );
        }
    }
}

/// Returns `(vertex_function, fragment_function, library, is_opaque)` for an `SCNProgram`.
pub(super) fn metal_program_parts(program: Id) -> Option<(String, String, Id, bool)> {
    if program == 0 {
        return None;
    }
    let vertex = program_vertex_function(program, 0);
    let fragment = program_fragment_function(program, 0);
    if vertex == 0 || fragment == 0 {
        return None;
    }
    let vertex_name = string::get(vertex);
    let fragment_name = string::get(fragment);
    if vertex_name.is_empty() || fragment_name.is_empty() {
        return None;
    }
    let library = program_library(program, 0);
    let opaque = program_opaque(program, 0);
    Some((vertex_name, fragment_name, library, opaque))
}

/// Releases stored buffer-binding blocks and custom uniform values owned by `object`.
pub(super) fn forget(object: Id) {
    if object == 0 {
        return;
    }
    let removed_bindings = buffer_bindings()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    if let Some(bindings) = removed_bindings {
        for binding in bindings.into_values() {
            if binding.block != 0 {
                block_release(binding.block as *mut BlockHeader);
            }
        }
    }
    let removed_values = custom_values()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    if let Some(values) = removed_values {
        for value in values.into_values() {
            counted::release(value);
        }
    }
}

/// Runs a registered `handleBindingOfBufferNamed:frequency:usingBlock:` handler and returns its bytes.
pub(super) fn invoke_buffer_binding(program: Id, name: &str, node: Id, shadable: Id, renderer: Id) -> Option<Vec<u8>> {
    let retained_block = {
        let guard = buffer_bindings()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let binding = guard.get(&program)?.get(name).copied()?;
        if binding.block == 0 {
            return None;
        }
        block_copy(binding.block as *mut BlockHeader) as usize
    };
    if retained_block == 0 {
        return None;
    }
    let stream = runtime::alloc_instance(runtime::class_named("SCNBufferStream"));
    buffer_streams()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(stream, Vec::new());
    let invoke_address = unsafe { (*(retained_block as *const BlockHeader)).invoke };
    let invoke: extern "C" fn(usize, Id, Id, Id, Id) = unsafe { std::mem::transmute(invoke_address) };
    invoke(retained_block, stream, node, shadable, renderer);
    block_release(retained_block as *mut BlockHeader);
    let bytes = buffer_streams()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&stream)
        .unwrap_or_default();
    counted::release(stream);
    Some(bytes)
}

/// Looks up a custom KVC shader uniform/texture value stored on `object` (material, geometry, or technique).
pub(super) fn custom_value(object: Id, key: &str) -> Id {
    if object == 0 || key.is_empty() {
        return 0;
    }
    custom_values()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&object)
        .and_then(|map| map.get(key).copied())
        .unwrap_or(0)
}

/// Returns the ordered list of technique dictionaries for an `SCNTechnique` (handling sequenced techniques).
pub(super) fn technique_dictionaries(technique: Id) -> Vec<Id> {
    if technique == 0 {
        return Vec::new();
    }
    let sequence = property_get(technique, "scnTechSequence").unwrap_or(0) as Id;
    if sequence != 0 {
        let mut out = Vec::new();
        for item in collections::array_items(sequence) {
            out.extend(technique_dictionaries(item));
        }
        return out;
    }
    let dictionary = technique_dictionary(technique, 0);
    if dictionary != 0 {
        vec![dictionary]
    } else {
        Vec::new()
    }
}

define_property!(
    program_vertex_shader,
    program_set_vertex_shader,
    "scnProgVertex",
    copy,
    0
);
define_property!(
    program_fragment_shader,
    program_set_fragment_shader,
    "scnProgFragment",
    copy,
    0
);
define_property!(
    program_vertex_function,
    program_set_vertex_function,
    "scnProgVertexFn",
    copy,
    0
);
define_property!(
    program_fragment_function,
    program_set_fragment_function,
    "scnProgFragmentFn",
    copy,
    0
);
define_property!(program_library, program_set_library, "scnProgLibrary", id, 0);
define_property!(program_opaque, program_set_opaque, "scnProgOpaque", bool, true);
define_property!(program_delegate, program_set_delegate, "scnProgDelegate", assign, 0);

extern "C" fn program_alloc(class: Class, _: Sel) -> Id {
    let object = runtime::alloc_instance(class);
    if class == runtime::class_named("SCNProgram") {
        counted::track(object, forget);
    }
    object
}

extern "C" fn program_alloc_with_zone(class: Class, _: Sel, _zone: usize) -> Id {
    program_alloc(class, 0)
}

extern "C" fn program_create(class: Class, _: Sel) -> Id {
    counted::autorelease(program_alloc(class, 0))
}

extern "C" fn technique_alloc(class: Class, _: Sel) -> Id {
    let object = runtime::alloc_instance(class);
    if class == runtime::class_named("SCNTechnique") {
        counted::track(object, forget);
    }
    object
}

extern "C" fn technique_alloc_with_zone(class: Class, _: Sel, _zone: usize) -> Id {
    technique_alloc(class, 0)
}

extern "C" fn stream_write_bytes(this: Id, _: Sel, bytes: *const u8, length: usize) {
    if bytes.is_null() || length == 0 {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(bytes, length) };
    if let Some(buffer) = buffer_streams()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        buffer.extend_from_slice(slice);
    }
}

extern "C" fn program_handle_buffer_binding(this: Id, _: Sel, name: Id, _frequency: isize, block: usize) {
    if this == 0 || name == 0 {
        return;
    }
    let symbol = string::get(name);
    if symbol.is_empty() {
        return;
    }
    let copied = if block != 0 {
        block_copy(block as *mut BlockHeader) as usize
    } else {
        0
    };
    let old = {
        let mut guard = buffer_bindings()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = guard.entry(this).or_default();
        if copied == 0 {
            entry.remove(&symbol)
        } else {
            entry.insert(symbol, BufferBinding { block: copied })
        }
    };
    if let Some(previous) = old {
        if previous.block != 0 {
            block_release(previous.block as *mut BlockHeader);
        }
    }
}

extern "C" fn program_set_semantic(this: Id, _: Sel, semantic: Id, symbol: Id, _options: Id) {
    let stored = property_get(this, "scnProgramSemantics").unwrap_or(0) as Id;
    let dictionary = if stored != 0 {
        stored
    } else {
        let mutable = runtime::send(collections::dictionary_from(&[]), "mutableCopy", &[]);
        property_set_object(this, "scnProgramSemantics", mutable);
        counted::release(mutable);
        property_get(this, "scnProgramSemantics").unwrap_or(0) as Id
    };
    if symbol != 0 {
        if semantic != 0 {
            runtime::send(dictionary, "setObject:forKey:", &[semantic, symbol]);
        } else {
            runtime::send(dictionary, "removeObjectForKey:", &[symbol]);
        }
    }
}

extern "C" fn program_semantic_for_symbol(this: Id, _: Sel, symbol: Id) -> Id {
    let stored = property_get(this, "scnProgramSemantics").unwrap_or(0) as Id;
    if stored != 0 && symbol != 0 {
        runtime::send(stored, "objectForKey:", &[symbol])
    } else {
        0
    }
}

extern "C" fn custom_object_for_key(this: Id, _: Sel, key: Id) -> Id {
    if this == 0 || key == 0 {
        return 0;
    }
    custom_value(this, &string::get(key))
}

extern "C" fn custom_set_object_for_key(this: Id, _: Sel, value: Id, key: Id) {
    custom_set_value_for_key(this, 0, value, key);
}

extern "C" fn custom_set_value_for_key(this: Id, _: Sel, value: Id, key: Id) {
    if this == 0 || key == 0 {
        return;
    }
    let name = string::get(key);
    if name.is_empty() {
        return;
    }
    let previous = {
        let mut guard = custom_values().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let map = guard.entry(this).or_default();
        if value == 0 {
            map.remove(&name)
        } else {
            map.insert(name, counted::retain(value))
        }
    };
    if let Some(old) = previous {
        counted::release(old);
    }
}

extern "C" fn shadable_handle_symbol(_this: Id, _: Sel, _symbol: Id, _block: usize) {}

extern "C" fn technique_with_dictionary(class: Class, _: Sel, dictionary: Id) -> Id {
    let created = technique_alloc(class, 0);
    property_set_object(created, "scnTechDictionary", dictionary);
    counted::autorelease(created)
}

extern "C" fn technique_by_sequencing(class: Class, _: Sel, techniques: Id) -> Id {
    let created = technique_alloc(class, 0);
    property_set_object(created, "scnTechSequence", techniques);
    counted::autorelease(created)
}

extern "C" fn technique_dictionary(this: Id, _: Sel) -> Id {
    property_get(this, "scnTechDictionary").unwrap_or(0) as Id
}

extern "C" fn technique_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let copied = technique_alloc(runtime::class_named("SCNTechnique"), 0);
    let dict = property_get(this, "scnTechDictionary").unwrap_or(0) as Id;
    if dict != 0 {
        property_set_object(copied, "scnTechDictionary", dict);
    }
    let sequence = property_get(this, "scnTechSequence").unwrap_or(0) as Id;
    if sequence != 0 {
        property_set_object(copied, "scnTechSequence", sequence);
    }
    let values = custom_values()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .cloned();
    if let Some(values) = values {
        let mut retained = HashMap::with_capacity(values.len());
        for (key, value) in values {
            retained.insert(key, counted::retain(value));
        }
        custom_values()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(copied, retained);
    }
    copied
}
