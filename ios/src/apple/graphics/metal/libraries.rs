//! `MTLLibrary`, `MTLFunction`, `MTLCompileOptions`, and attributes.
//!
//! Used by `super::{device, pipeline_descriptors, pipelines}` to compile `.metallib` archives and
//! MSL source strings via `crate::apple::graphics::metal_shaders` and look up translated functions.
//!
//! Uses `super::{constants, descriptor_parts, function_constants, alloc_tracked, define_metal_class,
//! define_usize_property, write_error}`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::graphics::metal_shaders`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: library/function state tables, `register`, sibling compilation and
//! lookup helpers, and Objective-C method handlers.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use super::argument_encoders::make_encoder;
use super::constants::{FUNCTION_TYPE_FRAGMENT, FUNCTION_TYPE_KERNEL, FUNCTION_TYPE_VERTEX, LIBRARY_ERROR_DOMAIN};
use super::descriptor_parts::allow_copies;
use super::function_constants::{constants_dictionary, given_values};
use super::{alloc_tracked, define_metal_class, define_usize_property, vulkan_origins, write_error};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::metal_shaders::{self, ConstantValues, ShaderLibrary, ShaderStage, TranslatedFunction};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stubs::return_nil;
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};

const LIBRARY_ERROR_COMPILE_FAILURE: isize = 3;
/// `MTLFunctionTypeVisible`.
const FUNCTION_TYPE_VISIBLE: usize = 5;
const LIBRARY_ERROR_FUNCTION_NOT_FOUND: isize = 5;

struct LibraryState {
    device: Id,
    library: Arc<ShaderLibrary>,
    label: String,
}

struct FunctionState {
    device: Id,
    translated: TranslatedFunction,
    label: String,
}

static LIBRARIES: OnceLock<Mutex<HashMap<Id, LibraryState>>> = OnceLock::new();
static FUNCTIONS: OnceLock<Mutex<HashMap<Id, FunctionState>>> = OnceLock::new();

fn libraries() -> &'static Mutex<HashMap<Id, LibraryState>> {
    LIBRARIES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn functions() -> &'static Mutex<HashMap<Id, FunctionState>> {
    FUNCTIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `MTLLibrary`, `MTLFunction`, attribute reflection, and compile-option classes.
pub(super) fn register() {
    let library = define_metal_class("MTLLibrary", "NSObject", &["MTLLibrary"]);
    methods(
        library,
        &[
            ("functionNames", library_function_names as usize),
            ("newFunctionWithName:", library_new_function as usize),
            (
                "newFunctionWithName:constantValues:error:",
                library_new_function_constants as usize,
            ),
            (
                "newFunctionWithName:constantValues:completionHandler:",
                library_new_function_constants_async as usize,
            ),
            ("device", library_device as usize),
            ("label", library_label as usize),
            ("setLabel:", library_set_label as usize),
        ],
    );

    let function = define_metal_class("MTLFunction", "NSObject", &["MTLFunction"]);
    methods(
        function,
        &[
            ("name", function_name as usize),
            ("functionType", function_type as usize),
            ("vertexAttributes", function_vertex_attributes as usize),
            ("stageInputAttributes", function_vertex_attributes as usize),
            ("patchType", return_nil as usize),
            ("patchControlPointCount", no_patch as usize),
            ("functionConstantsDictionary", function_constants_dictionary as usize),
            (
                "newArgumentEncoderWithBufferIndex:",
                function_new_argument_encoder as usize,
            ),
            ("device", function_device as usize),
            ("label", function_label as usize),
            ("setLabel:", function_set_label as usize),
        ],
    );

    let vertex_attribute = define_metal_class("MTLVertexAttribute", "NSObject", &[]);
    methods(
        vertex_attribute,
        &[
            ("name", attribute_name as usize),
            ("attributeIndex", attribute_index as usize),
            ("attributeType", attribute_type as usize),
            ("isActive", attribute_always_active as usize),
        ],
    );
    let _ = define_metal_class("MTLAttribute", "MTLVertexAttribute", &[]);

    let options = define_metal_class("MTLCompileOptions", "NSObject", &[]);
    methods(
        options,
        &[
            ("preprocessorMacros", options_macros as usize),
            ("setPreprocessorMacros:", options_set_macros as usize),
            ("fastMathEnabled", options_fast_math as usize),
            ("setFastMathEnabled:", options_set_fast_math as usize),
            ("languageVersion", options_language_version as usize),
            ("setLanguageVersion:", options_set_language_version as usize),
            ("preserveInvariance", options_invariance as usize),
            ("setPreserveInvariance:", options_set_invariance as usize),
            ("libraryType", options_library_type as usize),
            ("setLibraryType:", options_set_library_type as usize),
            ("optimizationLevel", options_optimization as usize),
            ("setOptimizationLevel:", options_set_optimization as usize),
            ("mathMode", options_math_mode as usize),
            ("setMathMode:", options_set_math_mode as usize),
            ("mathFloatingPointFunctions", options_math_functions as usize),
            ("setMathFloatingPointFunctions:", options_set_math_functions as usize),
        ],
    );
    allow_copies(&["MTLCompileOptions"]);
}

/// Extracts `(name, value)` preprocessor macro defines from an `MTLCompileOptions` object.
pub(super) fn compile_options_defines(options: Id) -> Vec<(String, String)> {
    if options == 0 {
        return Vec::new();
    }
    let macros = property_get(options, "preprocessorMacros").unwrap_or(0) as Id;
    if macros == 0 || !collections::is_dictionary(macros) {
        return Vec::new();
    }
    collections::dictionary_pairs(macros)
        .into_iter()
        .map(|(key, value)| {
            let text = if collections::is_number(value) {
                collections::number_as_i64(value).to_string()
            } else {
                string::get(value)
            };
            (string::get(key), text)
        })
        .collect()
}

/// Compiles a `.metallib` byte slice via `metal_shaders::compile_metallib` into a `+1` `MTLLibrary`.
pub(super) fn compile_library_from_bytes(device: Id, bytes: &[u8], out_error: *mut Id) -> Id {
    vulkan_origins::before_loading();
    match metal_shaders::compile_metallib(bytes) {
        Ok(library) => store_library(device, library),
        Err(reason) => {
            crate::log!("Metal: metallib compile failed: {reason}");
            write_error(out_error, LIBRARY_ERROR_DOMAIN, LIBRARY_ERROR_COMPILE_FAILURE, &reason);
            0
        }
    }
}

/// Compiles MSL source via `metal_shaders::compile_msl` into a `+1` `MTLLibrary`.
pub(super) fn compile_library_from_source(
    device: Id,
    source: &str,
    defines: &[(String, String)],
    out_error: *mut Id,
) -> Id {
    match metal_shaders::compile_msl(source, defines) {
        Ok(library) => store_library(device, library),
        Err(reason) => {
            crate::log!("Metal: MSL compile failed: {reason}");
            write_error(out_error, LIBRARY_ERROR_DOMAIN, LIBRARY_ERROR_COMPILE_FAILURE, &reason);
            0
        }
    }
}

/// The preprocessed source of a library made from source.
pub(super) fn library_source(object: Id) -> Option<std::sync::Arc<str>> {
    libraries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&object)
        .and_then(|state| state.library.source.clone())
}

/// The library an `MTLFunction` came from.
pub(super) fn library_of(function: Id) -> Option<std::sync::Arc<ShaderLibrary>> {
    let library = property_get(function, "libraryObject").unwrap_or(0) as Id;
    libraries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&library)
        .map(|state| std::sync::Arc::clone(&state.library))
}

/// Returns the translated shader function behind an `MTLFunction` object.
pub(super) fn function_translated(object: Id) -> Option<TranslatedFunction> {
    functions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&object)
        .map(|state| state.translated.clone())
}

/// Looks up a named translated Metal function in `library` (or the default device library if 0).
pub(crate) fn function_from_library(library: Id, name: &str) -> Option<TranslatedFunction> {
    if name.is_empty() {
        return None;
    }
    let (target_library, release_after) = if library != 0 {
        (library, false)
    } else {
        let default_lib = runtime::send(super::device::system_default_device(), "newDefaultLibrary", &[]);
        if default_lib == 0 {
            return None;
        }
        (default_lib, true)
    };
    let found = libraries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&target_library)
        .and_then(|state| {
            state
                .library
                .functions
                .iter()
                .find(|function| function.name == name)
                .cloned()
        });
    if release_after {
        counted::release(target_library);
    }
    found
}

fn store_library(device: Id, library: ShaderLibrary) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MTLLibrary"));
    libraries().lock().unwrap().insert(
        object,
        LibraryState {
            device,
            library: Arc::new(library),
            label: String::new(),
        },
    );
    counted::track(object, |dead| {
        libraries().lock().unwrap().remove(&dead);
    });
    object
}

extern "C" fn library_function_names(this: Id, _: Sel) -> Id {
    let names: Vec<Id> = libraries()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| {
            let entries = state.library.functions.iter().map(|function| &function.name);
            entries
                .chain(&state.library.visible)
                .chain(vulkan_origins::also_named(&state.library))
                .map(|name| string::hand_out(name))
                .collect()
        })
        .unwrap_or_default();
    collections::array_autoreleased(&names)
}

extern "C" fn library_new_function(this: Id, _: Sel, name: Id) -> Id {
    library_new_function_constants(this, 0, name, 0, std::ptr::null_mut())
}

fn make_function_with_values(
    library_id: Id,
    wanted: &str,
    constant_values: Id,
    constants: &ConstantValues,
    out_error: *mut Id,
) -> Id {
    if let Some(function) = visible_function(library_id, wanted) {
        return function;
    }
    let found = libraries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&library_id)
        .map(|state| (state.device, Arc::clone(&state.library)));
    let Some((device, library)) = found else {
        write_error(
            out_error,
            LIBRARY_ERROR_DOMAIN,
            LIBRARY_ERROR_FUNCTION_NOT_FOUND,
            &format!("Function '{wanted}' not found in library"),
        );
        return 0;
    };
    let found = library
        .specialized(wanted, constants)
        .or_else(|| vulkan_origins::only_spirv(&library, wanted, constants));
    let Some(translated) = found else {
        write_error(
            out_error,
            LIBRARY_ERROR_DOMAIN,
            LIBRARY_ERROR_FUNCTION_NOT_FOUND,
            &format!("Function '{wanted}' not found in library"),
        );
        return 0;
    };
    let translated = match translated {
        Ok(translated) => translated,
        Err(reason) => {
            crate::log!("Metal shader {wanted}: not translated with these constants: {reason}");
            write_error(out_error, LIBRARY_ERROR_DOMAIN, LIBRARY_ERROR_COMPILE_FAILURE, &reason);
            return 0;
        }
    };
    vulkan_origins::remember(&translated, &library, constants);
    let object = runtime::alloc_instance(runtime::class_named("MTLFunction"));
    functions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object,
            FunctionState {
                device,
                translated,
                label: String::new(),
            },
        );
    counted::track(object, |dead| {
        functions()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&dead);
    });
    property_set_object(object, "libraryObject", library_id);
    property_set_object(object, "constantValues", constant_values);
    object
}

extern "C" fn library_new_function_constants(
    this: Id,
    _: Sel,
    name: Id,
    constant_values: Id,
    out_error: *mut Id,
) -> Id {
    if name == 0 {
        write_error(
            out_error,
            LIBRARY_ERROR_DOMAIN,
            LIBRARY_ERROR_FUNCTION_NOT_FOUND,
            "Function name is nil",
        );
        return 0;
    }
    let wanted = string::get(name);
    let constants = given_values(constant_values);
    let copied_values = if constant_values != 0 {
        runtime::send(constant_values, "copy", &[])
    } else {
        0
    };
    let function = make_function_with_values(this, &wanted, copied_values, &constants, out_error);
    if copied_values != 0 {
        counted::release(copied_values);
    }
    function
}

extern "C" fn library_new_function_constants_async(this: Id, _: Sel, name: Id, constant_values: Id, completion: usize) {
    let Some(done) = done_blocks::DoneBlock::new(completion, &[]) else {
        return;
    };
    let wanted = (name != 0).then(|| string::get(name));
    let constants = given_values(constant_values);
    let retained_library = counted::retain(this);
    let copied_values = if constant_values != 0 {
        runtime::send(constant_values, "copy", &[])
    } else {
        0
    };
    done_blocks::run(0, move || {
        let mut error = 0;
        let function = match wanted.as_deref() {
            Some(wanted) => make_function_with_values(retained_library, wanted, copied_values, &constants, &mut error),
            None => {
                write_error(
                    &mut error,
                    LIBRARY_ERROR_DOMAIN,
                    LIBRARY_ERROR_FUNCTION_NOT_FOUND,
                    "Function name is nil",
                );
                0
            }
        };
        done.give(&[function, error]);
        if function != 0 {
            counted::release(function);
        }
        if copied_values != 0 {
            counted::release(copied_values);
        }
        counted::release(retained_library);
    });
}

/// A `[[visible]]` or `[[stitchable]]` function, which only tables and other functions call.
fn visible_function(library: Id, wanted: &str) -> Option<Id> {
    let device = {
        let guard = libraries().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = guard.get(&library)?;
        state.library.visible.iter().find(|name| *name == wanted)?;
        state.device
    };
    let object = alloc_tracked("MTLFunction");
    let name = string::make(wanted);
    property_set_object(object, "visibleName", name);
    counted::release(name);
    property_set_object(object, "libraryObject", library);
    property_set_object(object, "deviceObject", device);
    Some(object)
}

extern "C" fn library_device(this: Id, _: Sel) -> Id {
    libraries()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.device)
        .unwrap_or(0)
}
extern "C" fn library_label(this: Id, _: Sel) -> Id {
    libraries()
        .lock()
        .unwrap()
        .get(&this)
        .filter(|state| !state.label.is_empty())
        .map(|state| string::make(&state.label))
        .unwrap_or(0)
}
extern "C" fn library_set_label(this: Id, _: Sel, label: Id) {
    let text = if label != 0 { string::get(label) } else { String::new() };
    if let Some(state) = libraries().lock().unwrap().get_mut(&this) {
        state.label = text;
    }
}

/// Makes an encoder for one of the function's argument buffers, or answers `nil` for another index.
extern "C" fn function_new_argument_encoder(this: Id, _: Sel, index: usize) -> Id {
    let found = functions().lock().unwrap().get(&this).and_then(|state| {
        let layouts = &state.translated.argument_layouts;
        let (_, layout) = layouts.iter().find(|(buffer, _)| *buffer as usize == index)?;
        Some((state.device, layout.clone()))
    });
    found.map_or(0, |(device, layout)| make_encoder(device, layout))
}

extern "C" fn function_name(this: Id, _: Sel) -> Id {
    functions()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| string::make(&state.translated.name))
        .unwrap_or_else(|| property_get(this, "visibleName").unwrap_or(0) as Id)
}

/// The number of control points of a function that is not for tessellation.
extern "C" fn no_patch(_this: Id, _: Sel) -> isize {
    -1
}

extern "C" fn function_type(this: Id, _: Sel) -> usize {
    functions()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| match state.translated.stage {
            ShaderStage::Vertex => FUNCTION_TYPE_VERTEX,
            ShaderStage::Fragment => FUNCTION_TYPE_FRAGMENT,
            ShaderStage::Compute => FUNCTION_TYPE_KERNEL,
        })
        .unwrap_or_else(|| property_get(this, "visibleName").map_or(0, |_| FUNCTION_TYPE_VISIBLE))
}

extern "C" fn function_vertex_attributes(this: Id, _: Sel) -> Id {
    let items: Vec<Id> = functions()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| {
            state
                .translated
                .vertex_attributes
                .iter()
                .map(|attribute| {
                    let item = alloc_tracked("MTLVertexAttribute");
                    property_set_object(item, "name", string::hand_out(&attribute.name));
                    property_set(item, "attributeIndex", attribute.location as u64);
                    let data_type = match (attribute.is_integer, attribute.components) {
                        (false, 1) => 3,
                        (false, 2) => 4,
                        (false, 3) => 5,
                        (false, _) => 6,
                        (true, 1) => 29,
                        (true, 2) => 30,
                        (true, 3) => 31,
                        (true, _) => 32,
                    };
                    property_set(item, "attributeType", data_type);
                    counted::autorelease(item)
                })
                .collect()
        })
        .unwrap_or_default();
    collections::array_autoreleased(&items)
}

extern "C" fn function_constants_dictionary(this: Id, _: Sel) -> Id {
    let constants = functions()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.translated.constants.clone())
        .unwrap_or_default();
    constants_dictionary(&constants)
}
extern "C" fn function_device(this: Id, _: Sel) -> Id {
    functions()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.device)
        .unwrap_or(0)
}
extern "C" fn function_label(this: Id, _: Sel) -> Id {
    functions()
        .lock()
        .unwrap()
        .get(&this)
        .filter(|state| !state.label.is_empty())
        .map(|state| string::make(&state.label))
        .unwrap_or(0)
}
extern "C" fn function_set_label(this: Id, _: Sel, label: Id) {
    let text = if label != 0 { string::get(label) } else { String::new() };
    if let Some(state) = functions().lock().unwrap().get_mut(&this) {
        state.label = text;
    }
}

extern "C" fn attribute_name(this: Id, _: Sel) -> Id {
    property_get(this, "name").unwrap_or(0) as Id
}
extern "C" fn attribute_index(this: Id, _: Sel) -> usize {
    property_get(this, "attributeIndex").unwrap_or(0) as usize
}
extern "C" fn attribute_type(this: Id, _: Sel) -> usize {
    property_get(this, "attributeType").unwrap_or(0) as usize
}
extern "C" fn attribute_always_active(_this: Id, _: Sel) -> bool {
    true
}

define_property!(options_macros, options_set_macros, "preprocessorMacros", copy, 0);
define_property!(options_fast_math, options_set_fast_math, "fastMathEnabled", bool, true);
define_property!(
    options_invariance,
    options_set_invariance,
    "preserveInvariance",
    bool,
    false
);
define_usize_property!(options_library_type, options_set_library_type, "libraryType", 0);
define_usize_property!(options_optimization, options_set_optimization, "optimizationLevel", 0);
define_usize_property!(options_math_mode, options_set_math_mode, "mathMode", 0);
define_usize_property!(
    options_math_functions,
    options_set_math_functions,
    "mathFloatingPointFunctions",
    0
);
define_usize_property!(
    options_language_version,
    options_set_language_version,
    "languageVersion",
    newest_language_version()
);

/// The newest shader language the iOS a game is told of knows, which is what Metal starts with.
fn newest_language_version() -> usize {
    let version = crate::apple::core_data::system_version::reported_system_version();
    let major = version.split('.').next().and_then(|text| text.parse::<u32>().ok());
    let (major, minor) = match major.unwrap_or(0) {
        ..=8 => (1, 0),
        9 => (1, 1),
        10 => (1, 2),
        system @ 11..=15 => (2, system as usize - 11),
        system @ 16..=18 => (3, system as usize - 16),
        _ => (4, 0),
    };
    major << 16 | minor
}
