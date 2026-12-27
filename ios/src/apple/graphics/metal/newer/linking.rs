//! Linked shader functions, stitched graphs, dynamic libraries, and binary archives.
//!
//! Used by `super::register`, `super::super::{device, pipelines}` and `super::fourth`. Uses
//! `super::stitching`, `super::super::libraries`, `metal_shaders`, `shared`, `core_data` and `runtime`.
//!
//! Main parts, in order: `register`, sources, linked translation, dynamic libraries and archives.

use std::sync::{Arc, OnceLock};

use super::super::descriptor_parts::{ensure_child_object, set_copy};
use super::super::libraries::{self, function_translated};
use super::super::{alloc_tracked, define_metal_class, write_error};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::metal_shaders::{self, ConstantValues, TranslatedFunction};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{self, define_property};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};

const ERROR_DOMAIN: &str = "MTLLibraryErrorDomain";
const ARCHIVE_DOMAIN: &str = "MTLBinaryArchiveDomain";
/// `MTLLibraryErrorCompileFailure` and `MTLLibraryErrorFileNotFound`.
const ERROR_COMPILE: isize = 3;
const ERROR_NOT_FOUND: isize = 6;
/// The first line of the files a dynamic library or an archive is written to.
const DYNAMIC_HEADER: &str = "// GameBridge Metal dynamic library\n";
const ARCHIVE_HEADER: &str = "GameBridge Metal binary archive\n";

define_property!(insert_libraries, set_insert_libraries, "insertLibraries", copy, 0);
define_property!(options_libraries, set_options_libraries, "libraries", copy, 0);
define_property!(options_install_name, set_options_install_name, "installName", copy, 0);

extern "C" fn linked_functions(this: Id, _: Sel) -> Id {
    ensure_child_object(this, "linkedFunctions", "MTLLinkedFunctions")
}

extern "C" fn set_linked_functions(this: Id, _: Sel, value: Id) {
    set_copy(this, "linkedFunctions", value);
}

extern "C" fn vertex_linked_functions(this: Id, _: Sel) -> Id {
    ensure_child_object(this, "vertexLinkedFunctions", "MTLLinkedFunctions")
}

extern "C" fn set_vertex_linked_functions(this: Id, _: Sel, value: Id) {
    set_copy(this, "vertexLinkedFunctions", value);
}

extern "C" fn fragment_linked_functions(this: Id, _: Sel) -> Id {
    ensure_child_object(this, "fragmentLinkedFunctions", "MTLLinkedFunctions")
}

extern "C" fn set_fragment_linked_functions(this: Id, _: Sel, value: Id) {
    set_copy(this, "fragmentLinkedFunctions", value);
}

fn empty_array() -> Id {
    static EMPTY: OnceLock<Id> = OnceLock::new();
    *EMPTY.get_or_init(|| collections::array_from(&[]))
}

extern "C" fn vertex_preloaded_libraries(this: Id, _: Sel) -> Id {
    let existing = properties::property_get(this, "vertexPreloadedLibraries").unwrap_or(0) as Id;
    if existing != 0 {
        existing
    } else {
        empty_array()
    }
}

extern "C" fn set_vertex_preloaded_libraries(this: Id, _: Sel, value: Id) {
    properties::property_set_object(this, "vertexPreloadedLibraries", value);
}

extern "C" fn fragment_preloaded_libraries(this: Id, _: Sel) -> Id {
    let existing = properties::property_get(this, "fragmentPreloadedLibraries").unwrap_or(0) as Id;
    if existing != 0 {
        existing
    } else {
        empty_array()
    }
}

extern "C" fn set_fragment_preloaded_libraries(this: Id, _: Sel, value: Id) {
    properties::property_set_object(this, "fragmentPreloadedLibraries", value);
}

pub(super) fn register() {
    let library = define_metal_class("MTLDynamicLibrary", "NSObject", &["MTLDynamicLibrary"]);
    methods(
        library,
        &[
            ("device", device_of as usize),
            ("label", label_of as usize),
            ("setLabel:", set_label as usize),
            ("installName", install_name as usize),
            ("serializeToURL:error:", serialize_dynamic as usize),
        ],
    );
    let archive = define_metal_class("MTLBinaryArchive", "NSObject", &["MTLBinaryArchive"]);
    methods(
        archive,
        &[
            ("device", device_of as usize),
            ("label", label_of as usize),
            ("setLabel:", set_label as usize),
            ("addComputePipelineFunctionsWithDescriptor:error:", archive_add as usize),
            ("addRenderPipelineFunctionsWithDescriptor:error:", archive_add as usize),
            (
                "addTileRenderPipelineFunctionsWithDescriptor:error:",
                archive_add as usize,
            ),
            (
                "addMeshRenderPipelineFunctionsWithDescriptor:error:",
                archive_add as usize,
            ),
            ("addLibraryWithDescriptor:error:", archive_add as usize),
            (
                "addFunctionWithDescriptor:library:error:",
                archive_add_function as usize,
            ),
            ("serializeToURL:error:", serialize_archive as usize),
        ],
    );
    let device = runtime::class_named("MTLDevice");
    methods(
        device,
        &[
            ("supportsDynamicLibraries", yes as usize),
            ("supportsRenderDynamicLibraries", yes as usize),
            ("supportsFunctionPointers", yes as usize),
            ("supportsFunctionPointersFromRender", yes as usize),
            ("newDynamicLibrary:error:", new_dynamic as usize),
            ("newDynamicLibraryWithURL:error:", dynamic_from_url as usize),
            ("newBinaryArchiveWithDescriptor:error:", new_archive as usize),
            (
                "newLibraryWithStitchedDescriptor:error:",
                super::stitching::new_library as usize,
            ),
            (
                "newLibraryWithStitchedDescriptor:completionHandler:",
                new_stitched_async as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("MTLComputePipelineDescriptor"),
        &[
            ("linkedFunctions", linked_functions as usize),
            ("setLinkedFunctions:", set_linked_functions as usize),
            ("insertLibraries", insert_libraries as usize),
            ("setInsertLibraries:", set_insert_libraries as usize),
            ("preloadedLibraries", insert_libraries as usize),
            ("setPreloadedLibraries:", set_insert_libraries as usize),
        ],
    );
    methods(
        runtime::class_named("MTLRenderPipelineDescriptor"),
        &[
            ("linkedFunctions", linked_functions as usize),
            ("setLinkedFunctions:", set_linked_functions as usize),
            ("vertexLinkedFunctions", vertex_linked_functions as usize),
            ("setVertexLinkedFunctions:", set_vertex_linked_functions as usize),
            ("fragmentLinkedFunctions", fragment_linked_functions as usize),
            ("setFragmentLinkedFunctions:", set_fragment_linked_functions as usize),
            ("vertexPreloadedLibraries", vertex_preloaded_libraries as usize),
            ("setVertexPreloadedLibraries:", set_vertex_preloaded_libraries as usize),
            ("fragmentPreloadedLibraries", fragment_preloaded_libraries as usize),
            (
                "setFragmentPreloadedLibraries:",
                set_fragment_preloaded_libraries as usize,
            ),
            ("insertLibraries", insert_libraries as usize),
            ("setInsertLibraries:", set_insert_libraries as usize),
            ("preloadedLibraries", insert_libraries as usize),
            ("setPreloadedLibraries:", set_insert_libraries as usize),
        ],
    );
    methods(
        runtime::class_named("MTLCompileOptions"),
        &[
            ("libraries", options_libraries as usize),
            ("setLibraries:", set_options_libraries as usize),
            ("installName", options_install_name as usize),
            ("setInstallName:", set_options_install_name as usize),
        ],
    );
}

extern "C" fn yes(_: Id, _: Sel) -> bool {
    true
}

/// The sources of an array of dynamic libraries, then `source`.
pub(in crate::apple::graphics::metal) fn with_libraries(options: Id, source: &str) -> String {
    let list = properties::property_get(options, "libraries").unwrap_or(0) as Id;
    let mut all = sources_of(list);
    all.push(Arc::from(source));
    all.iter().map(|part| part.as_ref()).collect::<Vec<_>>().join("\n")
}

fn sources_of(list: Id) -> Vec<Arc<str>> {
    if list == 0 {
        return Vec::new();
    }
    collections::array_items(list)
        .into_iter()
        .filter_map(|library| {
            let text = properties::property_get(library, "source")? as Id;
            (text != 0).then(|| Arc::from(string::get(text)))
        })
        .collect()
}

/// The source of the library a function came from.
fn source_of(function: Id) -> Option<Arc<str>> {
    let library = properties::property_get(function, "libraryObject")? as Id;
    libraries::library_source(library)
}

/// The functions and binary functions named by a descriptor's linked functions.
fn linked_list(descriptor: Id) -> Vec<Id> {
    ["linkedFunctions", "vertexLinkedFunctions", "fragmentLinkedFunctions"]
        .iter()
        .flat_map(|slot| {
            let linked = properties::property_get(descriptor, slot).unwrap_or(0) as Id;
            if linked == 0 {
                return Vec::new();
            }
            ["functions", "binaryFunctions", "privateFunctions"]
                .iter()
                .flat_map(|key| {
                    let list = properties::property_get(linked, key).unwrap_or(0) as Id;
                    if list == 0 {
                        Vec::new()
                    } else {
                        collections::array_items(list)
                    }
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The kernel behind `function`, translated again with what a pipeline descriptor links to it.
pub(in crate::apple::graphics::metal) fn linked_translation(
    function: Id,
    descriptor: Id,
) -> Option<Result<TranslatedFunction, String>> {
    let translated = function_translated(function)?;
    let own = source_of(function);
    let mut sources: Vec<Arc<str>> =
        sources_of(properties::property_get(descriptor, "insertLibraries").unwrap_or(0) as Id);
    for linked in linked_list(descriptor) {
        if let Some(source) = source_of(linked) {
            let known = sources.contains(&source) || own.as_ref() == Some(&source);
            if !known {
                sources.push(source);
            }
        }
    }
    let Some(own) = own.filter(|_| !sources.is_empty()) else {
        return Some(Ok(translated));
    };
    sources.push(own);
    let joined = sources.iter().map(|part| part.as_ref()).collect::<Vec<_>>().join("\n");
    let constants = properties::property_get(function, "constantValues").unwrap_or(0) as Id;
    let values = if constants == 0 {
        ConstantValues::default()
    } else {
        super::super::function_constants::given_values(constants)
    };
    let linked = metal_shaders::compile_msl(&joined, &[]).and_then(|library| {
        let found = library.specialized(&translated.name, &values);
        found.ok_or_else(|| "the function is gone after linking".to_string())?
    });
    Some(linked)
}

extern "C" fn new_stitched_async(this: Id, _: Sel, descriptor: Id, completion: usize) {
    let mut error = 0;
    let library = super::stitching::new_library(this, 0, descriptor, &mut error);
    done_blocks::tell(completion, &[library, error]);
    if library != 0 {
        counted::release(library);
    }
}

// ----- Dynamic libraries -----

fn make_dynamic(device: Id, source: &str, name: Id) -> Id {
    let library = alloc_tracked("MTLDynamicLibrary");
    let text = string::make(source);
    properties::property_set_object(library, "source", text);
    counted::release(text);
    properties::property_set_object(library, "device", device);
    properties::property_set_object(library, "installName", name);
    library
}

extern "C" fn new_dynamic(this: Id, _: Sel, library: Id, out_error: *mut Id) -> Id {
    let Some(source) = libraries::library_source(library) else {
        let reason = "Only a library made from source can be a dynamic library";
        write_error(out_error, ERROR_DOMAIN, ERROR_COMPILE, reason);
        return 0;
    };
    let name = properties::property_get(library, "installName").unwrap_or(0) as Id;
    make_dynamic(this, &source, name)
}

fn path_of(url: Id) -> Option<String> {
    let path = if url == 0 { 0 } else { runtime::send(url, "path", &[]) };
    (path != 0).then(|| string::get(path))
}

extern "C" fn dynamic_from_url(this: Id, _: Sel, url: Id, out_error: *mut Id) -> Id {
    let text = path_of(url).and_then(|path| std::fs::read_to_string(path).ok());
    let parts = text.as_deref().and_then(|text| text.strip_prefix(DYNAMIC_HEADER));
    let Some((name, source)) = parts.and_then(|rest| rest.split_once('\n')) else {
        let reason = "No dynamic library written here is at this place";
        write_error(out_error, ERROR_DOMAIN, ERROR_NOT_FOUND, reason);
        return 0;
    };
    let name = string::make(name);
    let library = make_dynamic(this, source, name);
    counted::release(name);
    library
}

extern "C" fn serialize_dynamic(this: Id, _: Sel, url: Id, out_error: *mut Id) -> bool {
    let source = properties::property_get(this, "source").unwrap_or(0) as Id;
    let name = install_name(this, 0);
    let name = if name == 0 { String::new() } else { string::get(name) };
    let text = format!("{DYNAMIC_HEADER}{name}\n{}", string::get(source));
    let written = path_of(url).is_some_and(|path| std::fs::write(path, text).is_ok());
    if !written {
        write_error(
            out_error,
            ERROR_DOMAIN,
            ERROR_NOT_FOUND,
            "The library could not be written",
        );
    }
    written
}

extern "C" fn install_name(this: Id, _: Sel) -> Id {
    properties::property_get(this, "installName").unwrap_or(0) as Id
}

extern "C" fn device_of(this: Id, _: Sel) -> Id {
    properties::property_get(this, "device").unwrap_or(0) as Id
}

extern "C" fn label_of(this: Id, _: Sel) -> Id {
    properties::property_get(this, "label").unwrap_or(0) as Id
}

extern "C" fn set_label(this: Id, _: Sel, label: Id) {
    properties::property_set_object(this, "label", label);
}

// ----- Binary archives -----

// Shaders are translated when a library is loaded, so an archive remembers only what was put in.
extern "C" fn new_archive(this: Id, _: Sel, descriptor: Id, out_error: *mut Id) -> Id {
    let url = properties::property_get(descriptor, "url").unwrap_or(0) as Id;
    if url != 0 {
        let text = path_of(url).and_then(|path| std::fs::read_to_string(path).ok());
        if !text.is_some_and(|text| text.starts_with(ARCHIVE_HEADER)) {
            let reason = "No binary archive written here is at this place";
            write_error(out_error, ARCHIVE_DOMAIN, 1, reason);
            return 0;
        }
    }
    let archive = alloc_tracked("MTLBinaryArchive");
    properties::property_set_object(archive, "device", this);
    archive
}

fn remember(archive: Id) {
    let count = properties::property_get(archive, "count").unwrap_or(0);
    properties::property_set(archive, "count", count + 1);
}

extern "C" fn archive_add(this: Id, _: Sel, descriptor: Id, out_error: *mut Id) -> bool {
    if descriptor == 0 {
        write_error(out_error, ARCHIVE_DOMAIN, 1, "No descriptor");
        return false;
    }
    remember(this);
    true
}

extern "C" fn archive_add_function(this: Id, _: Sel, descriptor: Id, _library: Id, out_error: *mut Id) -> bool {
    archive_add(this, 0, descriptor, out_error)
}

extern "C" fn serialize_archive(this: Id, _: Sel, url: Id, out_error: *mut Id) -> bool {
    let count = properties::property_get(this, "count").unwrap_or(0);
    let text = format!("{ARCHIVE_HEADER}{count}\n");
    let written = path_of(url).is_some_and(|path| std::fs::write(path, text).is_ok());
    if !written {
        write_error(out_error, ARCHIVE_DOMAIN, 1, "The archive could not be written");
    }
    written
}
