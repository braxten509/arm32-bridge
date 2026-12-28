//! Linked shader functions, stitched graphs, dynamic libraries, and binary archives.
//!
//! Used by `super::register`, `super::super::{device, pipelines}` and `super::fourth`. Uses
//! `super::stitching`, `super::super::libraries`, `metal_shaders`, `shared`, `core_data` and `runtime`.
//!
//! Main parts, in order: `register`, sources, linked translation, dynamic libraries and archives.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::super::backend::vulkan;
use super::super::descriptor_parts::{ensure_child_object, set_copy};
use super::super::libraries::{self, function_translated};
use super::super::{alloc_tracked, define_metal_class, stage_input, vulkan_origins, write_error};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::metal_shaders::{
    self, ConstantValues, LinkedFunction, ShaderLibrary, StageInLayout, TranslatedFunction,
};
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
            (
                "addComputePipelineFunctionsWithDescriptor:error:",
                archive_add_compute as usize,
            ),
            (
                "addRenderPipelineFunctionsWithDescriptor:error:",
                archive_add_render as usize,
            ),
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

/// The bitcode of the functions a pipeline descriptor links, which Vulkan's function tables call.
pub(in crate::apple::graphics::metal) fn linked_bitcode(descriptor: Id) -> Vec<LinkedFunction> {
    if descriptor == 0 || vulkan().is_none() {
        return Vec::new();
    }
    linked_list(descriptor)
        .into_iter()
        .filter_map(|function| {
            let name = runtime::send(function, "name", &[]);
            if name == 0 {
                return None;
            }
            let name = string::get(name);
            let bitcode = libraries::library_of(function)?.function_bitcode(&name)?;
            Some(LinkedFunction { name, bitcode })
        })
        .collect()
}

/// Snapshotted inputs needed to translate a compute function with linked libraries off-thread.
pub(in crate::apple::graphics::metal) struct LinkedComputeInput {
    translated: TranslatedFunction,
    linked_source: Option<String>,
    constants: ConstantValues,
    linked: Vec<LinkedFunction>,
    library: Option<Arc<ShaderLibrary>>,
    /// The descriptor's stage input, as it was when the pipeline was asked for.
    layout: Option<Arc<StageInLayout>>,
}

impl LinkedComputeInput {
    /// The functions the descriptor links, for Vulkan's function tables.
    pub(in crate::apple::graphics::metal) fn linked_functions(&self) -> Vec<LinkedFunction> {
        self.linked.clone()
    }

    /// Returns the name of the compute entry point captured in this snapshot.
    pub(in crate::apple::graphics::metal) fn function_name(&self) -> &str {
        &self.translated.name
    }
}

/// Captures a compute function and any descriptor-linked library sources on the calling thread.
pub(in crate::apple::graphics::metal) fn snapshot_linked_compute(
    function: Id,
    descriptor: Id,
) -> Option<LinkedComputeInput> {
    let translated = function_translated(function)?;
    let own = source_of(function);
    let mut sources: Vec<Arc<str>> = if descriptor != 0 {
        sources_of(properties::property_get(descriptor, "insertLibraries").unwrap_or(0) as Id)
    } else {
        Vec::new()
    };
    if descriptor != 0 {
        for linked in linked_list(descriptor) {
            if let Some(source) = source_of(linked) {
                let known = sources.contains(&source) || own.as_ref() == Some(&source);
                if !known {
                    sources.push(source);
                }
            }
        }
    }
    let linked_source = own.filter(|_| !sources.is_empty()).map(|own_source| {
        sources.push(own_source);
        sources.iter().map(|part| part.as_ref()).collect::<Vec<_>>().join("\n")
    });
    // An ordinary kernel's descriptor is not looked through.
    let takes_input = translated
        .stage_in
        .as_ref()
        .is_some_and(|used| !used.attributes.is_empty());
    let layout = takes_input.then(|| stage_input::layout_of(descriptor)).flatten();
    let constants = if linked_source.is_some() || layout.is_some() {
        let constant_object = properties::property_get(function, "constantValues").unwrap_or(0) as Id;
        if constant_object == 0 {
            ConstantValues::default()
        } else {
            super::super::function_constants::given_values(constant_object)
        }
    } else {
        ConstantValues::default()
    };
    Some(LinkedComputeInput {
        translated,
        linked_source,
        constants,
        linked: linked_bitcode(descriptor),
        library: libraries::library_of(function),
        layout,
    })
}

/// Completes linked MSL translation for a previously snapshotted compute input.
pub(in crate::apple::graphics::metal) fn resolve_linked_compute(
    input: LinkedComputeInput,
) -> Result<TranslatedFunction, String> {
    let (translated, library) = match input.linked_source {
        None => (input.translated, input.library),
        Some(joined) => {
            let library = Arc::new(metal_shaders::compile_msl(&joined, &[])?);
            let found = library.specialized(&input.translated.name, &input.constants);
            let linked = found.ok_or_else(|| "the function is gone after linking".to_string())??;
            vulkan_origins::remember(&linked, &library, &input.constants);
            (linked, Some(library))
        }
    };
    stage_input::with_layout(translated, library.as_ref(), &input.constants, input.layout.as_ref())
}

extern "C" fn new_stitched_async(this: Id, _: Sel, descriptor: Id, completion: usize) {
    let Some(done) = done_blocks::DoneBlock::new(completion, &[]) else {
        return;
    };
    let retained_device = counted::retain(this);
    let snapshot = super::stitching::snapshot_descriptor(descriptor);
    done_blocks::run(0, move || {
        let mut error = 0;
        let library = super::stitching::compile_snapshot(retained_device, snapshot, &mut error);
        done.give(&[library, error]);
        if library != 0 {
            counted::release(library);
        }
        counted::release(retained_device);
    });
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

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ArchiveEntry {
    Render {
        vertex_name: String,
        fragment_name: Option<String>,
    },
    Compute {
        name: String,
    },
}

fn archive_entries() -> &'static Mutex<HashMap<Id, HashSet<ArchiveEntry>>> {
    static ARCHIVES: OnceLock<Mutex<HashMap<Id, HashSet<ArchiveEntry>>>> = OnceLock::new();
    ARCHIVES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn parse_archive_entries(body: &str) -> HashSet<ArchiveEntry> {
    let mut entries = HashSet::new();
    for line in body.lines() {
        let mut parts = line.split('\t');
        match parts.next() {
            Some("render") => {
                if let Some(vertex_name) = parts.next().filter(|name| !name.is_empty()) {
                    let fragment_name = parts.next().filter(|name| !name.is_empty()).map(str::to_string);
                    entries.insert(ArchiveEntry::Render {
                        vertex_name: vertex_name.to_string(),
                        fragment_name,
                    });
                }
            }
            Some("compute") => {
                if let Some(name) = parts.next().filter(|name| !name.is_empty()) {
                    entries.insert(ArchiveEntry::Compute { name: name.to_string() });
                }
            }
            _ => {}
        }
    }
    entries
}

fn archives_contain(descriptor: Id, entry: &ArchiveEntry) -> bool {
    if descriptor == 0 {
        return false;
    }
    let list = properties::property_get(descriptor, "binaryArchives").unwrap_or(0) as Id;
    if list == 0 {
        return false;
    }
    let table = archive_entries().lock().unwrap_or_else(PoisonError::into_inner);
    collections::array_items(list)
        .into_iter()
        .any(|archive| table.get(&archive).is_some_and(|known| known.contains(entry)))
}

/// Returns whether any `MTLBinaryArchive` attached to `descriptor` recorded this render pipeline.
pub(in crate::apple::graphics::metal) fn render_in_binary_archives(
    descriptor: Id,
    vertex_name: &str,
    fragment_name: Option<&str>,
) -> bool {
    archives_contain(
        descriptor,
        &ArchiveEntry::Render {
            vertex_name: vertex_name.to_string(),
            fragment_name: fragment_name.map(str::to_string),
        },
    )
}

/// Returns whether any `MTLBinaryArchive` attached to `descriptor` recorded this compute pipeline.
pub(in crate::apple::graphics::metal) fn compute_in_binary_archives(descriptor: Id, compute_name: &str) -> bool {
    archives_contain(
        descriptor,
        &ArchiveEntry::Compute {
            name: compute_name.to_string(),
        },
    )
}

// Shaders are translated when a library is loaded, so an archive records the pipelines put into it.
extern "C" fn new_archive(this: Id, _: Sel, descriptor: Id, out_error: *mut Id) -> Id {
    let url = properties::property_get(descriptor, "url").unwrap_or(0) as Id;
    let mut loaded = HashSet::new();
    if url != 0 {
        let text = path_of(url).and_then(|path| std::fs::read_to_string(path).ok());
        let Some(body) = text.as_deref().and_then(|text| text.strip_prefix(ARCHIVE_HEADER)) else {
            let reason = "No binary archive written here is at this place";
            write_error(out_error, ARCHIVE_DOMAIN, 1, reason);
            return 0;
        };
        loaded = parse_archive_entries(body);
    }
    let archive = runtime::alloc_instance(runtime::class_named("MTLBinaryArchive"));
    archive_entries()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(archive, loaded);
    counted::track(archive, |dead| {
        archive_entries()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&dead);
    });
    properties::property_set_object(archive, "device", this);
    archive
}

fn remember(archive: Id, entry: Option<ArchiveEntry>) {
    let count = properties::property_get(archive, "count").unwrap_or(0);
    properties::property_set(archive, "count", count + 1);
    if let Some(entry) = entry {
        archive_entries()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(archive)
            .or_default()
            .insert(entry);
    }
}

extern "C" fn archive_add_render(this: Id, _: Sel, descriptor: Id, out_error: *mut Id) -> bool {
    if descriptor == 0 {
        write_error(out_error, ARCHIVE_DOMAIN, 1, "No descriptor");
        return false;
    }
    let vertex_id = properties::property_get(descriptor, "vertexFunction").unwrap_or(0) as Id;
    let Some(vertex) = function_translated(vertex_id) else {
        write_error(
            out_error,
            ARCHIVE_DOMAIN,
            3,
            "Render pipeline missing valid vertexFunction",
        );
        return false;
    };
    let fragment_id = properties::property_get(descriptor, "fragmentFunction").unwrap_or(0) as Id;
    let fragment_name = (fragment_id != 0)
        .then(|| function_translated(fragment_id).map(|function| function.name))
        .flatten();
    remember(
        this,
        Some(ArchiveEntry::Render {
            vertex_name: vertex.name,
            fragment_name,
        }),
    );
    true
}

extern "C" fn archive_add_compute(this: Id, _: Sel, descriptor: Id, out_error: *mut Id) -> bool {
    if descriptor == 0 {
        write_error(out_error, ARCHIVE_DOMAIN, 1, "No descriptor");
        return false;
    }
    let function_id = runtime::send(descriptor, "computeFunction", &[]);
    let Some(function) = function_translated(function_id) else {
        write_error(out_error, ARCHIVE_DOMAIN, 3, "Compute function is nil or invalid");
        return false;
    };
    remember(this, Some(ArchiveEntry::Compute { name: function.name }));
    true
}

extern "C" fn archive_add(this: Id, _: Sel, descriptor: Id, out_error: *mut Id) -> bool {
    if descriptor == 0 {
        write_error(out_error, ARCHIVE_DOMAIN, 1, "No descriptor");
        return false;
    }
    remember(this, None);
    true
}

extern "C" fn archive_add_function(this: Id, _: Sel, descriptor: Id, _library: Id, out_error: *mut Id) -> bool {
    archive_add(this, 0, descriptor, out_error)
}

extern "C" fn serialize_archive(this: Id, _: Sel, url: Id, out_error: *mut Id) -> bool {
    let mut text = String::from(ARCHIVE_HEADER);
    let table = archive_entries().lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(entries) = table.get(&this) {
        for entry in entries {
            match entry {
                ArchiveEntry::Render {
                    vertex_name,
                    fragment_name,
                } => {
                    let fragment = fragment_name.as_deref().unwrap_or("");
                    text.push_str(&format!("render\t{vertex_name}\t{fragment}\n"));
                }
                ArchiveEntry::Compute { name } => {
                    text.push_str(&format!("compute\t{name}\n"));
                }
            }
        }
    }
    drop(table);
    let written = path_of(url).is_some_and(|path| std::fs::write(path, text).is_ok());
    if !written {
        write_error(out_error, ARCHIVE_DOMAIN, 1, "The archive could not be written");
    }
    written
}
