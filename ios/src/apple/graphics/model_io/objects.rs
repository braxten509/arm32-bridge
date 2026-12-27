//! ModelIO scene graph objects, child containers, asset resolvers, and USDZ conversion utility.
//!
//! Used by `super::{asset, lights_cameras, mesh, materials, textures}` as the base hierarchy for `MDLMesh`,
//! `MDLCamera`, `MDLLight`, and `MDLAsset` path resolution. Uses `super::{alloc_model, define_model_class,
//! empty_bounding_box, from_float3, from_float4x4, make_bounding_box, transform_point, BoundingBox, PerObject}`,
//! `crate::apple::core_data`, `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `MDLObject` and `MDLObjectContainer` state, `register`, scene-graph
//! traversal helpers, asset resolver classes, and `MDLUtility`.

use std::path::Path;

use super::{
    alloc_model, define_model_class, empty_bounding_box, float4x4_to_double, from_float3, from_float4x4,
    make_bounding_box, transform_point, BoundingBox, Float4x4, PerObject,
};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::vector_groups::{ask_vectors, gives_vectors};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

mod resolvers;
pub(crate) use resolvers::bounds_to_pair;
use resolvers::*;

#[derive(Default)]
struct ComponentEntry {
    protocol: usize,
    component: Id,
}

#[derive(Default)]
struct ObjectState {
    components: Vec<ComponentEntry>,
}

static OBJECTS: PerObject<ObjectState> = PerObject::new();

/// Registers `MDLObject`, `MDLObjectContainer`, asset resolvers, and `MDLUtility`.
pub(super) fn register() {
    let container = define_model_class(
        "MDLObjectContainer",
        "NSObject",
        &["MDLComponent", "MDLObjectContainerComponent", "NSFastEnumeration"],
    );
    methods(
        container,
        &[
            ("init", container_init as usize),
            ("addObject:", container_add as usize),
            ("removeObject:", container_remove as usize),
            ("objectAtIndexedSubscript:", container_object_at as usize),
            ("count", container_count as usize),
            ("objects", container_objects as usize),
            (
                "countByEnumeratingWithState:objects:count:",
                container_fast_enum as usize,
            ),
        ],
    );

    let object = define_model_class("MDLObject", "NSObject", &["MDLNamed"]);
    methods(
        object,
        &[
            ("init", object_init as usize),
            ("name", object_name as usize),
            ("setName:", object_set_name as usize),
            ("parent", object_parent as usize),
            ("setParent:", object_set_parent as usize),
            ("instance", object_instance as usize),
            ("setInstance:", object_set_instance as usize),
            ("path", object_path as usize),
            ("transform", object_transform as usize),
            ("setTransform:", object_set_transform as usize),
            ("children", object_children as usize),
            ("setChildren:", object_set_children as usize),
            ("hidden", object_hidden as usize),
            ("setHidden:", object_set_hidden as usize),
            ("components", object_components as usize),
            ("setComponent:forProtocol:", object_set_component as usize),
            ("componentConformingToProtocol:", object_component_for_protocol as usize),
            ("objectForKeyedSubscript:", object_component_for_protocol as usize),
            ("setObject:forKeyedSubscript:", object_set_component as usize),
            ("addChild:", object_add_child as usize),
            ("objectAtPath:", object_at_path as usize),
            ("boundingBoxAtTime:", gives_vectors!(object_bounding_box_at_time)),
            (
                "enumerateChildObjectsOfClass:root:usingBlock:stopPointer:",
                object_enumerate_children as usize,
            ),
        ],
    );

    let relative_resolver = define_model_class("MDLRelativeAssetResolver", "NSObject", &["MDLAssetResolver"]);
    methods(
        relative_resolver,
        &[
            ("initWithAsset:", relative_init as usize),
            ("asset", relative_asset as usize),
            ("setAsset:", relative_set_asset as usize),
            ("canResolveAssetNamed:", relative_can_resolve as usize),
            ("resolveAssetNamed:", relative_resolve as usize),
        ],
    );

    let path_resolver = define_model_class("MDLPathAssetResolver", "NSObject", &["MDLAssetResolver"]);
    methods(
        path_resolver,
        &[
            ("initWithPath:", path_resolver_init as usize),
            ("path", path_resolver_path as usize),
            ("setPath:", path_resolver_set_path as usize),
            ("canResolveAssetNamed:", path_resolver_can_resolve as usize),
            ("resolveAssetNamed:", path_resolver_resolve as usize),
        ],
    );

    let bundle_resolver = define_model_class("MDLBundleAssetResolver", "NSObject", &["MDLAssetResolver"]);
    methods(
        bundle_resolver,
        &[
            ("initWithBundle:", bundle_resolver_init as usize),
            ("path", bundle_resolver_path as usize),
            ("setPath:", bundle_resolver_set_path as usize),
            ("canResolveAssetNamed:", bundle_resolver_can_resolve as usize),
            ("resolveAssetNamed:", bundle_resolver_resolve as usize),
        ],
    );

    let utility = define_model_class("MDLUtility", "NSObject", &[]);
    class_methods(utility, &[("convertToUSDZ:writeToURL:", utility_convert_usdz as usize)]);

    runtime::on_object_finished(|dead| {
        if let Some(state) = OBJECTS.forget(dead) {
            for entry in state.components {
                if entry.component != 0 {
                    counted::release(entry.component);
                }
            }
        }
    });
}

type Corners = ([f32; 3], [f32; 3]);

/// The box around an `MDLObject` and all below it, in the space of the object's parent.
pub(crate) fn compute_object_bounds(object: Id) -> Option<Corners> {
    bounds_below(object, compute_object_bounds)
}

/// What `boundingBoxAtTime:` answers: Apple applies the transform of everything below the object twice there.
fn told_object_bounds(object: Id) -> Option<Corners> {
    bounds_below(object, |child| {
        Some(moved_by_transform(child, told_object_bounds(child)?))
    })
}

/// The box around an object's own mesh and what `of_child` answers for its children, moved by the object's transform.
fn bounds_below(object: Id, of_child: impl Fn(Id) -> Option<Corners>) -> Option<Corners> {
    if object == 0 {
        return None;
    }
    let mut bounds = super::mesh::mesh_local_bounds(object);
    let children = object_children(object, 0);
    if children != 0 {
        for child in collections::array_items(runtime::send(children, "objects", &[])) {
            if let Some(found) = of_child(child) {
                bounds = merge_bounds(bounds, found);
            }
        }
    }
    Some(moved_by_transform(object, bounds?))
}

/// The box around a box that the object's transform has moved.
fn moved_by_transform(object: Id, (minimum, maximum): Corners) -> Corners {
    let transform = object_transform(object, 0);
    // Apple reads the plain matrix here, whatever the time.
    let selector = runtime::sel("matrix");
    let implementation = if transform == 0 {
        None
    } else {
        runtime::imp_for(transform, selector)
    };
    let Some(implementation) = implementation else {
        return (minimum, maximum);
    };
    // SAFETY: `matrix` takes nothing and answers a `matrix_float4x4`.
    let columns = unsafe { ask_vectors(implementation, transform, selector, 0.0) };
    let matrix = float4x4_to_double(from_float4x4(Float4x4 { columns }));
    let mut world_min = [f32::INFINITY; 3];
    let mut world_max = [f32::NEG_INFINITY; 3];
    for corner_x in [minimum[0], maximum[0]] {
        for corner_y in [minimum[1], maximum[1]] {
            for corner_z in [minimum[2], maximum[2]] {
                let moved = transform_point(matrix, [corner_x, corner_y, corner_z]);
                for axis in 0..3 {
                    world_min[axis] = world_min[axis].min(moved[axis]);
                    world_max[axis] = world_max[axis].max(moved[axis]);
                }
            }
        }
    }
    (world_min, world_max)
}

/// Merges an optional bounding box with a new min/max pair.
pub(crate) fn merge_bounds(
    existing: Option<([f32; 3], [f32; 3])>,
    added: ([f32; 3], [f32; 3]),
) -> Option<([f32; 3], [f32; 3])> {
    match existing {
        None => Some(added),
        Some((current_min, current_max)) => Some((
            [
                current_min[0].min(added.0[0]),
                current_min[1].min(added.0[1]),
                current_min[2].min(added.0[2]),
            ],
            [
                current_max[0].max(added.1[0]),
                current_max[1].max(added.1[1]),
                current_max[2].max(added.1[2]),
            ],
        )),
    }
}

/// Walks an object tree looking for a child path such as `/root/child` or `child/grandchild`.
pub(crate) fn find_object_at_path(roots: &[Id], path_text: &str) -> Id {
    let trimmed = path_text.trim_matches('/');
    if trimmed.is_empty() {
        return roots.first().copied().unwrap_or(0);
    }
    let segments: Vec<&str> = trimmed.split('/').filter(|part| !part.is_empty()).collect();
    let mut current_level: Vec<Id> = roots.to_vec();
    let mut matched = 0;
    for segment in segments {
        matched = 0;
        for &candidate in &current_level {
            if string::get(object_name(candidate, 0)) == segment {
                matched = candidate;
                break;
            }
        }
        if matched == 0 {
            return 0;
        }
        let container = object_children(matched, 0);
        current_level = if container != 0 {
            collections::array_items(runtime::send(container, "objects", &[]))
        } else {
            Vec::new()
        };
    }
    matched
}

// ----- MDLObjectContainer -----

fn container_storage(this: Id) -> Id {
    let existing = property_get(this, "storage").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let array = runtime::send(runtime::class_named("NSMutableArray"), "array", &[]);
    property_set_object(this, "storage", array);
    array
}

extern "C" fn container_init(this: Id, _: Sel) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    let _ = container_storage(this);
    this
}

extern "C" fn container_add(this: Id, _: Sel, object: Id) {
    if object != 0 {
        runtime::send(container_storage(this), "addObject:", &[object]);
    }
}

extern "C" fn container_remove(this: Id, _: Sel, object: Id) {
    if object != 0 {
        runtime::send(container_storage(this), "removeObject:", &[object]);
    }
}

extern "C" fn container_object_at(this: Id, _: Sel, index: usize) -> Id {
    runtime::send(container_storage(this), "objectAtIndexedSubscript:", &[index])
}

extern "C" fn container_count(this: Id, _: Sel) -> usize {
    runtime::send(container_storage(this), "count", &[])
}

extern "C" fn container_objects(this: Id, _: Sel) -> Id {
    let items = collections::array_items(container_storage(this));
    collections::array_autoreleased(&items)
}

extern "C" fn container_fast_enum(this: Id, _: Sel, state: usize, stack_objects: usize, length: usize) -> usize {
    runtime::send(
        container_storage(this),
        "countByEnumeratingWithState:objects:count:",
        &[state, stack_objects, length],
    )
}

// ----- MDLObject -----

define_property!(object_name, object_set_name, "name", copy, 0);
define_property!(object_instance, object_set_instance, "instance", id, 0);
define_property!(object_transform, object_set_transform, "transform", id, 0);
define_property!(object_hidden, object_set_hidden, "hidden", bool, false);

extern "C" fn object_init(this: Id, _: Sel) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    if property_get(this, "children").unwrap_or(0) == 0 {
        let container = alloc_model("MDLObjectContainer");
        container_init(container, 0);
        property_set_object(this, "children", container);
        counted::release(container);
    }
    this
}

extern "C" fn object_parent(this: Id, _: Sel) -> Id {
    property_get(this, "parent").unwrap_or(0) as Id
}

extern "C" fn object_set_parent(this: Id, _: Sel, parent: Id) {
    property_set(this, "parent", parent as u64);
}

extern "C" fn object_children(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "children").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let container = alloc_model("MDLObjectContainer");
    container_init(container, 0);
    property_set_object(this, "children", container);
    counted::release(container);
    property_get(this, "children").unwrap_or(0) as Id
}

extern "C" fn object_set_children(this: Id, _: Sel, children: Id) {
    property_set_object(this, "children", children);
}

extern "C" fn object_path(this: Id, _: Sel) -> Id {
    let mut parts = Vec::new();
    let mut cursor = this;
    let mut steps = 0;
    while cursor != 0 && steps < 128 {
        let name = string::get(object_name(cursor, 0));
        if !name.is_empty() {
            parts.push(name);
        }
        cursor = object_parent(cursor, 0);
        steps += 1;
    }
    parts.reverse();
    let joined = format!("/{}", parts.join("/"));
    counted::autorelease(string::make(&joined))
}

extern "C" fn object_components(this: Id, _: Sel) -> Id {
    let items: Vec<Id> = OBJECTS
        .read(this, |state| {
            state.components.iter().map(|entry| entry.component).collect()
        })
        .unwrap_or_default();
    collections::array_autoreleased(&items)
}

extern "C" fn object_set_component(this: Id, _: Sel, component: Id, protocol: usize) {
    OBJECTS.with(this, |state| {
        if let Some(existing) = state.components.iter_mut().find(|entry| entry.protocol == protocol) {
            if existing.component != 0 {
                counted::release(existing.component);
            }
            existing.component = if component != 0 { counted::retain(component) } else { 0 };
        } else if component != 0 {
            state.components.push(ComponentEntry {
                protocol,
                component: counted::retain(component),
            });
        }
    });
    if protocol == crate::apple::shared::object::register_empty_protocol("MDLTransformComponent") {
        object_set_transform(this, 0, component);
    } else if protocol == crate::apple::shared::object::register_empty_protocol("MDLObjectContainerComponent") {
        object_set_children(this, 0, component);
    }
}

extern "C" fn object_component_for_protocol(this: Id, _: Sel, protocol: usize) -> Id {
    if let Some(found) = OBJECTS.read(this, |state| {
        state
            .components
            .iter()
            .find(|entry| entry.protocol == protocol)
            .map(|entry| entry.component)
            .unwrap_or(0)
    }) {
        if found != 0 {
            return found;
        }
    }
    if protocol == crate::apple::shared::object::register_empty_protocol("MDLTransformComponent") {
        return object_transform(this, 0);
    }
    if protocol == crate::apple::shared::object::register_empty_protocol("MDLObjectContainerComponent") {
        return object_children(this, 0);
    }
    0
}

extern "C" fn object_add_child(this: Id, _: Sel, child: Id) {
    if child == 0 {
        return;
    }
    object_set_parent(child, 0, this);
    let container = object_children(this, 0);
    runtime::send(container, "addObject:", &[child]);
}

extern "C" fn object_at_path(this: Id, _: Sel, path: Id) -> Id {
    let text = string::get(path);
    let container = object_children(this, 0);
    let children = if container != 0 {
        collections::array_items(runtime::send(container, "objects", &[]))
    } else {
        Vec::new()
    };
    find_object_at_path(&children, &text)
}

extern "C" fn object_bounding_box_at_time(this: Id, _: Sel, _time: f64) -> BoundingBox {
    told_object_bounds(this)
        .map(|(minimum, maximum)| make_bounding_box(minimum, maximum))
        .unwrap_or_else(empty_bounding_box)
}

extern "C" fn object_enumerate_children(
    this: Id,
    _: Sel,
    object_class: Class,
    root: Id,
    block: usize,
    stop_pointer: *mut u8,
) {
    if block == 0 {
        return;
    }
    let start = if root != 0 { root } else { this };
    let mut local_stop = 0u8;
    let stop = if stop_pointer.is_null() {
        &mut local_stop as *mut u8
    } else {
        stop_pointer
    };
    enumerate_recursive(start, object_class, block, stop);
}

fn enumerate_recursive(node: Id, object_class: Class, block: usize, stop: *mut u8) {
    if node == 0 || unsafe { *stop } != 0 {
        return;
    }
    let container = object_children(node, 0);
    if container == 0 {
        return;
    }
    let children = collections::array_items(runtime::send(container, "objects", &[]));
    let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
    let call: extern "C" fn(usize, Id, *mut u8) = unsafe { std::mem::transmute(invoke) };
    for child in children {
        if unsafe { *stop } != 0 {
            return;
        }
        if object_class == 0 || runtime::is_kind_of(child, object_class) {
            call(block, child, stop);
        }
        if unsafe { *stop } == 0 {
            enumerate_recursive(child, object_class, block, stop);
        }
    }
}

// ----- Asset resolvers -----

define_property!(path_resolver_path, path_resolver_set_path, "path", copy, 0);

define_property!(bundle_resolver_path, bundle_resolver_set_path, "path", copy, 0);
