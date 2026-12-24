//! `SCNProgram` custom shader containers and `SCNTechnique` multipass pipeline descriptors.
//!
//! Used by `super::material` (`register`) so games configuring custom shader source strings,
//! Metal function names, or post-processing technique dictionaries store and retrieve them cleanly.
//!
//! Uses `crate::apple::shared::{counted, object, properties}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: instance-size constant, `register`, `SCNProgram` properties/constructors,
//! and `SCNTechnique` constructors and dictionary accessor.

use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;

/// Registers `SCNProgram` and `SCNTechnique` Objective-C classes.
pub(super) fn register() {
    let program_class = define_class("SCNProgram", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(program_class, &[("program", program_create as usize)]);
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
            ("isOpaque", program_opaque as usize),
            ("setOpaque:", program_set_opaque as usize),
            ("delegate", program_delegate as usize),
            ("setDelegate:", program_set_delegate as usize),
        ],
    );

    let technique_class = define_class("SCNTechnique", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        technique_class,
        &[
            ("techniqueWithDictionary:", technique_with_dictionary as usize),
            ("techniqueBySequencingTechniques:", technique_by_sequencing as usize),
        ],
    );
    methods(
        technique_class,
        &[("dictionaryRepresentation", technique_dictionary as usize)],
    );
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
define_property!(program_opaque, program_set_opaque, "scnProgOpaque", bool, true);
define_property!(program_delegate, program_set_delegate, "scnProgDelegate", assign, 0);

extern "C" fn program_create(class: Class, _: Sel) -> Id {
    counted::autorelease(runtime::alloc_instance(class))
}

extern "C" fn technique_with_dictionary(class: Class, _: Sel, dictionary: Id) -> Id {
    let created = runtime::alloc_instance(class);
    property_set_object(created, "scnTechDictionary", dictionary);
    counted::autorelease(created)
}

extern "C" fn technique_by_sequencing(class: Class, _: Sel, techniques: Id) -> Id {
    let created = runtime::alloc_instance(class);
    property_set_object(created, "scnTechSequence", techniques);
    counted::autorelease(created)
}

extern "C" fn technique_dictionary(this: Id, _: Sel) -> Id {
    property_get(this, "scnTechDictionary").unwrap_or(0) as Id
}
