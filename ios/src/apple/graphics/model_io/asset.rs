//! `MDLAsset`: top-level scene container, file importer/exporter, traversal, and light-probe placement.
//!
//! Used by `super::{register, voxels, objects}`, MetalKit `MTKMesh newMeshesFromAsset:...`, and GLKit `GLKMesh
//! newMeshesFromAsset:...`. Uses `super::{alloc_model, define_model_class, empty_bounding_box, formats,
//! from_float3, make_bounding_box, objects, to_float3, write_error, BoundingBox, PerObject}`,
//! `crate::apple::core_data`, `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `AssetState`, `register`, recursive child lookup helpers, and Objective-C
//! method handlers for loading, exporting, indexing, enumeration, and bounding boxes.

use std::arch::aarch64::float32x4_t;
use std::path::Path;

use super::formats::{can_export_extension, can_import_extension, export_asset_to_file, load_meshes_from_file};
use super::objects::{compute_object_bounds, find_object_at_path, merge_bounds};
use super::{
    alloc_model, define_model_class, empty_bounding_box, from_float3, make_bounding_box, to_float3, write_error,
    BoundingBox, PerObject,
};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple::shared::vector_groups::gives_vectors;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

#[derive(Clone)]
struct AssetState {
    frame_interval: f64,
    start_time: f64,
    end_time: f64,
    up_axis: [f32; 3],
}

impl Default for AssetState {
    fn default() -> Self {
        Self {
            frame_interval: 0.0,
            start_time: 0.0,
            end_time: 0.0,
            up_axis: [0.0, 1.0, 0.0],
        }
    }
}

static ASSETS: PerObject<AssetState> = PerObject::new();

/// Registers the `MDLAsset` Objective-C class and its factory/import/export methods.
pub(super) fn register() {
    let asset = define_model_class("MDLAsset", "NSObject", &["NSCopying", "NSFastEnumeration"]);
    class_methods(
        asset,
        &[
            ("canImportFileExtension:", asset_can_import as usize),
            ("canExportFileExtension:", asset_can_export as usize),
            (
                "placeLightProbesWithDensity:heuristic:usingIrradianceDataSource:",
                asset_place_probes as usize,
            ),
        ],
    );
    methods(
        asset,
        &[
            ("init", asset_init as usize),
            ("initWithBufferAllocator:", asset_init_allocator as usize),
            ("initWithURL:", asset_init_url as usize),
            (
                "initWithURL:vertexDescriptor:bufferAllocator:",
                asset_init_url_descriptor as usize,
            ),
            (
                "initWithURL:vertexDescriptor:bufferAllocator:preserveTopology:error:",
                asset_init_url_full as usize,
            ),
            ("URL", asset_url as usize),
            ("resolver", asset_resolver as usize),
            ("setResolver:", asset_set_resolver as usize),
            ("bufferAllocator", asset_allocator as usize),
            ("vertexDescriptor", asset_vertex_descriptor as usize),
            ("count", asset_count as usize),
            ("addObject:", asset_add_object as usize),
            ("removeObject:", asset_remove_object as usize),
            ("objectAtIndex:", asset_object_at as usize),
            ("objectAtIndexedSubscript:", asset_object_at as usize),
            ("objectAtPath:", asset_object_at_path as usize),
            ("childObjectsOfClass:", asset_child_objects_of_class as usize),
            ("boundingBox", gives_vectors!(asset_bounding_box)),
            ("boundingBoxAtTime:", gives_vectors!(asset_bounding_box_at_time)),
            ("frameInterval", asset_frame_interval as usize),
            ("setFrameInterval:", asset_set_frame_interval as usize),
            ("startTime", asset_start_time as usize),
            ("setStartTime:", asset_set_start_time as usize),
            ("endTime", asset_end_time as usize),
            ("setEndTime:", asset_set_end_time as usize),
            ("upAxis", asset_up_axis as usize),
            ("setUpAxis:", asset_set_up_axis as usize),
            ("masters", asset_masters as usize),
            ("setMasters:", asset_set_masters as usize),
            ("originals", asset_originals as usize),
            ("setOriginals:", asset_set_originals as usize),
            ("animations", asset_animations as usize),
            ("setAnimations:", asset_set_animations as usize),
            ("loadTextures", asset_load_textures as usize),
            ("exportAssetToURL:", asset_export_url as usize),
            ("exportAssetToURL:error:", asset_export_url_error as usize),
            ("countByEnumeratingWithState:objects:count:", asset_fast_enum as usize),
            ("copyWithZone:", asset_copy as usize),
        ],
    );
    runtime::on_object_finished(|dead| {
        ASSETS.forget(dead);
    });
}

fn asset_storage(this: Id) -> Id {
    let existing = property_get(this, "objects").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let array = runtime::send(runtime::class_named("NSMutableArray"), "array", &[]);
    property_set_object(this, "objects", array);
    array
}

fn ensure_container(this: Id, key: &'static str) -> Id {
    let existing = property_get(this, key).unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let container = alloc_model("MDLObjectContainer");
    runtime::send(container, "init", &[]);
    property_set_object(this, key, container);
    counted::release(container);
    property_get(this, key).unwrap_or(0) as Id
}

fn collect_matching_descendants(node: Id, target_class: Class, output: &mut Vec<Id>) {
    if node == 0 {
        return;
    }
    if target_class == 0 || runtime::is_kind_of(node, target_class) {
        output.push(node);
    }
    let children = runtime::send(node, "children", &[]);
    if children != 0 {
        for child in collections::array_items(runtime::send(children, "objects", &[])) {
            collect_matching_descendants(child, target_class, output);
        }
    }
}

// ----- Objective-C handlers -----

extern "C" fn asset_can_import(_class: Class, _: Sel, extension: Id) -> bool {
    can_import_extension(&string::get(extension))
}

extern "C" fn asset_can_export(_class: Class, _: Sel, extension: Id) -> bool {
    can_export_extension(&string::get(extension))
}

extern "C" fn asset_place_probes(_class: Class, _: Sel, _density: f32, _heuristic: isize, _source: Id) -> Id {
    let probe = alloc_model("MDLLightProbe");
    let array = collections::array_autoreleased(&[probe]);
    counted::release(probe);
    array
}

extern "C" fn asset_init(this: Id, _: Sel) -> Id {
    asset_init_allocator(this, 0, 0)
}

extern "C" fn asset_init_allocator(this: Id, _: Sel, allocator: Id) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    ASSETS.set(this, AssetState::default());
    let _ = asset_storage(this);
    let chosen = if allocator != 0 {
        counted::retain(allocator)
    } else {
        alloc_model("MDLMeshBufferDataAllocator")
    };
    property_set_object(this, "bufferAllocator", chosen);
    counted::release(chosen);
    this
}

extern "C" fn asset_init_url(this: Id, _: Sel, url: Id) -> Id {
    asset_init_url_full(this, 0, url, 0, 0, false, std::ptr::null_mut())
}

extern "C" fn asset_init_url_descriptor(this: Id, _: Sel, url: Id, descriptor: Id, allocator: Id) -> Id {
    asset_init_url_full(this, 0, url, descriptor, allocator, false, std::ptr::null_mut())
}

#[allow(clippy::too_many_arguments)]
extern "C" fn asset_init_url_full(
    this: Id,
    _: Sel,
    url: Id,
    descriptor: Id,
    allocator: Id,
    _preserve_topology: bool,
    out_error: *mut Id,
) -> Id {
    asset_init_allocator(this, 0, allocator);
    if url != 0 {
        property_set_object(this, "URL", url);
        let resolver = runtime::send(
            runtime::send(runtime::class_named("MDLRelativeAssetResolver"), "alloc", &[]),
            "initWithAsset:",
            &[this],
        );
        property_set_object(this, "resolver", resolver);
        counted::release(resolver);
    }
    if descriptor != 0 {
        let copied = runtime::send(descriptor, "copy", &[]);
        property_set_object(this, "vertexDescriptor", copied);
        counted::release(copied);
    }
    if url != 0 {
        let path_text = string::get(runtime::send(url, "path", &[]));
        let effective_allocator = asset_allocator(this, 0);
        match load_meshes_from_file(Path::new(&path_text), descriptor, effective_allocator) {
            Ok(meshes) => {
                for mesh in meshes {
                    asset_add_object(this, 0, mesh);
                    counted::release(mesh);
                }
            }
            Err(message) => {
                write_error(out_error, "MDLAssetErrorDomain", 1, &message);
            }
        }
    }
    this
}

define_property!(asset_resolver, asset_set_resolver, "resolver", id, 0);

extern "C" fn asset_url(this: Id, _: Sel) -> Id {
    property_get(this, "URL").unwrap_or(0) as Id
}

extern "C" fn asset_allocator(this: Id, _: Sel) -> Id {
    property_get(this, "bufferAllocator").unwrap_or(0) as Id
}

extern "C" fn asset_vertex_descriptor(this: Id, _: Sel) -> Id {
    property_get(this, "vertexDescriptor").unwrap_or(0) as Id
}

extern "C" fn asset_count(this: Id, _: Sel) -> usize {
    runtime::send(asset_storage(this), "count", &[])
}

extern "C" fn asset_add_object(this: Id, _: Sel, object: Id) {
    if object != 0 {
        runtime::send(asset_storage(this), "addObject:", &[object]);
    }
}

extern "C" fn asset_remove_object(this: Id, _: Sel, object: Id) {
    if object != 0 {
        runtime::send(asset_storage(this), "removeObject:", &[object]);
    }
}

extern "C" fn asset_object_at(this: Id, _: Sel, index: usize) -> Id {
    runtime::send(asset_storage(this), "objectAtIndexedSubscript:", &[index])
}

extern "C" fn asset_object_at_path(this: Id, _: Sel, path: Id) -> Id {
    let roots = collections::array_items(asset_storage(this));
    find_object_at_path(&roots, &string::get(path))
}

extern "C" fn asset_child_objects_of_class(this: Id, _: Sel, object_class: Class) -> Id {
    let mut found = Vec::new();
    for root in collections::array_items(asset_storage(this)) {
        collect_matching_descendants(root, object_class, &mut found);
    }
    collections::array_autoreleased(&found)
}

extern "C" fn asset_bounding_box(this: Id, _: Sel) -> BoundingBox {
    asset_bounding_box_at_time(this, 0, 0.0)
}

extern "C" fn asset_bounding_box_at_time(this: Id, _: Sel, _time: f64) -> BoundingBox {
    let mut combined = None;
    for root in collections::array_items(asset_storage(this)) {
        if let Some(bounds) = compute_object_bounds(root) {
            combined = merge_bounds(combined, bounds);
        }
    }
    combined
        .map(|(minimum, maximum)| make_bounding_box(minimum, maximum))
        .unwrap_or_else(empty_bounding_box)
}

extern "C" fn asset_frame_interval(this: Id, _: Sel) -> f64 {
    ASSETS.read(this, |state| state.frame_interval).unwrap_or(0.0)
}
extern "C" fn asset_set_frame_interval(this: Id, _: Sel, value: f64) {
    ASSETS.with(this, |state| state.frame_interval = value);
}
extern "C" fn asset_start_time(this: Id, _: Sel) -> f64 {
    ASSETS.read(this, |state| state.start_time).unwrap_or(0.0)
}
extern "C" fn asset_set_start_time(this: Id, _: Sel, value: f64) {
    ASSETS.with(this, |state| state.start_time = value);
}
extern "C" fn asset_end_time(this: Id, _: Sel) -> f64 {
    ASSETS.read(this, |state| state.end_time).unwrap_or(0.0)
}
extern "C" fn asset_set_end_time(this: Id, _: Sel, value: f64) {
    ASSETS.with(this, |state| state.end_time = value);
}
extern "C" fn asset_up_axis(this: Id, _: Sel) -> float32x4_t {
    to_float3(ASSETS.read(this, |state| state.up_axis).unwrap_or([0.0, 1.0, 0.0]))
}
extern "C" fn asset_set_up_axis(this: Id, _: Sel, value: float32x4_t) {
    ASSETS.with(this, |state| state.up_axis = from_float3(value));
}

extern "C" fn asset_masters(this: Id, _: Sel) -> Id {
    ensure_container(this, "masters")
}
extern "C" fn asset_set_masters(this: Id, _: Sel, value: Id) {
    property_set_object(this, "masters", value);
}
extern "C" fn asset_originals(this: Id, _: Sel) -> Id {
    ensure_container(this, "originals")
}
extern "C" fn asset_set_originals(this: Id, _: Sel, value: Id) {
    property_set_object(this, "originals", value);
}
extern "C" fn asset_animations(this: Id, _: Sel) -> Id {
    ensure_container(this, "animations")
}
extern "C" fn asset_set_animations(this: Id, _: Sel, value: Id) {
    property_set_object(this, "animations", value);
}

extern "C" fn asset_load_textures(this: Id, _: Sel) {
    let resolver = asset_resolver(this, 0);
    let mesh_class = runtime::class_named("MDLMesh");
    for mesh in collections::array_items(asset_child_objects_of_class(this, 0, mesh_class)) {
        for submesh in collections::array_items(runtime::send(mesh, "submeshes", &[])) {
            let material = runtime::send(submesh, "material", &[]);
            if material != 0 {
                runtime::send(material, "loadTexturesUsingResolver:", &[resolver]);
            }
        }
    }
}

extern "C" fn asset_export_url(this: Id, _: Sel, url: Id) -> bool {
    asset_export_url_error(this, 0, url, std::ptr::null_mut())
}

extern "C" fn asset_export_url_error(this: Id, _: Sel, url: Id, out_error: *mut Id) -> bool {
    if url == 0 {
        write_error(out_error, "MDLAssetErrorDomain", 2, "Nil export URL");
        return false;
    }
    let path_text = string::get(runtime::send(url, "path", &[]));
    match export_asset_to_file(this, Path::new(&path_text)) {
        Ok(()) => true,
        Err(message) => {
            write_error(out_error, "MDLAssetErrorDomain", 2, &message);
            false
        }
    }
}

extern "C" fn asset_fast_enum(this: Id, _: Sel, state: usize, stack_objects: usize, length: usize) -> usize {
    runtime::send(
        asset_storage(this),
        "countByEnumeratingWithState:objects:count:",
        &[state, stack_objects, length],
    )
}

extern "C" fn asset_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let cloned = alloc_model("MDLAsset");
    asset_init_allocator(cloned, 0, asset_allocator(this, 0));
    if let Some(state) = ASSETS.read(this, Clone::clone) {
        ASSETS.set(cloned, state);
    }
    for item in collections::array_items(asset_storage(this)) {
        asset_add_object(cloned, 0, item);
    }
    cloned
}
