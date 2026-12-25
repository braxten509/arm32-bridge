//! `SCNGeometry` mesh container, material list management, and bounding-volume queries.
//!
//! Used by `super::register`, `super::primitives`, `super::node`, `super::physics`,
//! `super::scene_queries`, and `super::renderer`. Delegates raw buffer storage and decoding to
//! `super::geometry_buffers`.
//!
//! Uses `super::geometry_buffers`, `super::math`, `super::node`, `crate::apple::core_data`,
//! `crate::apple::shared::{counted, object, properties}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: geometry table and `GeometryState`, public `register`,
//! `set_procedural_mesh`, `decoded_mesh`, `geometry_material_list`, and `geometry_bounds`, the
//! on-demand buffer makers, and Objective-C `SCNGeometry` methods.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::geometry_buffers::{
    self, build_element, build_source, decode_sources_and_elements, source_snapshot, PRIMITIVE_TRIANGLES,
    SEMANTIC_NORMAL, SEMANTIC_TEXCOORD, SEMANTIC_VERTEX,
};
use super::math::{vector3_length, vector3_sub, ScnBoundingBox, ScnBoundingSphere, ScnVector3, VECTOR3_ZERO};
use super::node::{bounds_center, expand_bounds};
use super::shape_pieces::copy_shape_properties;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

pub use super::geometry_buffers::DecodedMesh;

const OBJECT_INSTANCE_SIZE: usize = 8;

static GEOMETRY_TABLE: Mutex<Option<HashMap<Id, GeometryState>>> = Mutex::new(None);

/// Stored sources, elements, materials, and optional procedural mesh cache for an `SCNGeometry`.
#[derive(Clone, Default)]
struct GeometryState {
    sources: Vec<Id>,
    elements: Vec<Id>,
    materials: Vec<Id>,
    /// The decoded vertices and triangles; sources never change, so this is kept once read.
    mesh: Option<Arc<DecodedMesh>>,
    /// Whether `mesh` came from a built-in shape, whose sources are only made when asked for.
    procedural: bool,
    custom_bounds: Option<ScnBoundingBox>,
}

/// Registers `SCNGeometrySource`, `SCNGeometryElement`, `SCNGeometry`, and semantic constants.
pub(super) fn register(registry: &mut Registry) {
    geometry_buffers::register(registry);

    let geometry_class = define_class("SCNGeometry", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        geometry_class,
        &[
            ("geometry", geometry_empty as usize),
            ("geometryWithSources:elements:", geometry_with_sources_elements as usize),
        ],
    );
    methods(
        geometry_class,
        &[
            ("geometrySources", geometry_sources as usize),
            ("geometrySourcesForSemantic:", geometry_sources_for_semantic as usize),
            ("geometryElements", geometry_elements as usize),
            ("geometryElementCount", geometry_element_count as usize),
            ("geometryElementAtIndex:", geometry_element_at_index as usize),
            ("materials", geometry_materials as usize),
            ("setMaterials:", geometry_set_materials as usize),
            ("firstMaterial", geometry_first_material as usize),
            ("setFirstMaterial:", geometry_set_first_material as usize),
            ("insertMaterial:atIndex:", geometry_insert_material as usize),
            ("removeMaterialAtIndex:", geometry_remove_material as usize),
            (
                "replaceMaterialAtIndex:withMaterial:",
                geometry_replace_material as usize,
            ),
            ("materialWithName:", geometry_material_with_name as usize),
            ("name", geometry_name as usize),
            ("setName:", geometry_set_name as usize),
            ("getBoundingBoxMin:max:", geometry_get_bounding_box as usize),
            ("setBoundingBoxMin:max:", geometry_set_bounding_box as usize),
            ("getBoundingSphereCenter:radius:", geometry_get_bounding_sphere as usize),
            ("boundingBox", geometry_bounding_box as usize),
            ("boundingSphere", geometry_bounding_sphere as usize),
            ("shaderModifiers", geometry_shader_modifiers as usize),
            ("setShaderModifiers:", geometry_set_shader_modifiers as usize),
            ("program", geometry_program as usize),
            ("setProgram:", geometry_set_program as usize),
            ("copyWithZone:", geometry_copy_with_zone as usize),
        ],
    );
}

/// Replaces `geometry`'s built-in shape mesh; matching sources and elements are made on demand.
pub fn set_procedural_mesh(geometry: Id, mesh: DecodedMesh) {
    with_geometry_mut(geometry, |state| {
        state.sources.clear();
        state.elements.clear();
        state.mesh = Some(Arc::new(mesh));
        state.procedural = true;
    });
}

/// Returns the decoded renderable mesh for `geometry`.
pub fn decoded_mesh(geometry: Id) -> Arc<DecodedMesh> {
    if geometry == 0 {
        return Arc::default();
    }
    let (cached, sources, elements) = with_geometry(geometry, |state| {
        (state.mesh.clone(), state.sources.clone(), state.elements.clone())
    });
    if let Some(mesh) = cached {
        return mesh;
    }
    let mesh = Arc::new(decode_sources_and_elements(&sources, &elements));
    with_geometry_mut(geometry, |state| state.mesh = Some(mesh.clone()));
    mesh
}

/// Gives `geometry`'s source and element objects, making a built-in shape's the first time.
fn sources_and_elements(geometry: Id) -> (Vec<Id>, Vec<Id>) {
    let (sources, elements, mesh) = with_geometry(geometry, |state| {
        let unmade = state.procedural && state.sources.is_empty();
        let mesh = if unmade { state.mesh.clone() } else { None };
        (state.sources.clone(), state.elements.clone(), mesh)
    });
    let Some(mesh) = mesh else {
        return (sources, elements);
    };
    let (sources, elements) = buffers_of_mesh(&mesh);
    with_geometry_mut(geometry, |state| {
        state.sources = sources.clone();
        state.elements = elements.clone();
    });
    (sources, elements)
}

fn buffers_of_mesh(mesh: &DecodedMesh) -> (Vec<Id>, Vec<Id>) {
    let vertex_bytes: Vec<u8> = mesh
        .positions
        .iter()
        .flat_map(|vertex| [vertex.x.to_le_bytes(), vertex.y.to_le_bytes(), vertex.z.to_le_bytes()].concat())
        .collect();
    let normal_bytes: Vec<u8> = mesh
        .normals
        .iter()
        .flat_map(|normal| [normal.x.to_le_bytes(), normal.y.to_le_bytes(), normal.z.to_le_bytes()].concat())
        .collect();
    let uv_bytes: Vec<u8> = mesh
        .texcoords
        .iter()
        .flat_map(|pair| [pair[0].to_le_bytes(), pair[1].to_le_bytes()].concat())
        .collect();
    let vertex_count = mesh.positions.len() as isize;
    let sources = vec![
        build_source(vertex_bytes, SEMANTIC_VERTEX, vertex_count, true, 3, 4, 0, 12),
        build_source(normal_bytes, SEMANTIC_NORMAL, vertex_count, true, 3, 4, 0, 12),
        build_source(uv_bytes, SEMANTIC_TEXCOORD, vertex_count, true, 2, 4, 0, 8),
    ];
    let elements = mesh
        .element_triangles
        .iter()
        .map(|triangles| {
            let index_bytes = triangles
                .iter()
                .flatten()
                .flat_map(|&vertex_index| (vertex_index as u32).to_le_bytes())
                .collect();
            build_element(index_bytes, PRIMITIVE_TRIANGLES, triangles.len() as isize, 4)
        })
        .collect();
    (sources, elements)
}

/// Returns the materials list assigned to `geometry`.
pub fn geometry_material_list(geometry: Id) -> Vec<Id> {
    if geometry == 0 {
        return Vec::new();
    }
    with_geometry(geometry, |state| state.materials.clone())
}

/// Computes the axis-aligned bounding box of `geometry` in local space.
pub fn geometry_bounds(geometry: Id) -> Option<ScnBoundingBox> {
    if geometry == 0 {
        return None;
    }
    let custom = with_geometry(geometry, |state| state.custom_bounds);
    if custom.is_some() {
        return custom;
    }
    let mesh = decoded_mesh(geometry);
    let mut bounds = None;
    for &position in &mesh.positions {
        bounds = Some(expand_bounds(bounds, position));
    }
    bounds
}

/// The ball around the middle of `geometry`'s box that all its points are in.
pub fn geometry_ball(geometry: Id) -> Option<(ScnVector3, f32)> {
    let center = bounds_center(geometry_bounds(geometry)?);
    let mesh = decoded_mesh(geometry);
    let far = mesh
        .positions
        .iter()
        .map(|&point| vector3_length(vector3_sub(point, center)));
    Some((center, far.fold(0.0, f32::max)))
}

fn with_geometry<ResultType>(geometry: Id, operation: impl FnOnce(&GeometryState) -> ResultType) -> ResultType {
    let mut guard = GEOMETRY_TABLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = guard.get_or_insert_with(HashMap::new);
    let state = table.entry(geometry).or_default();
    operation(state)
}

fn with_geometry_mut<ResultType>(geometry: Id, operation: impl FnOnce(&mut GeometryState) -> ResultType) -> ResultType {
    let mut guard = GEOMETRY_TABLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = guard.get_or_insert_with(HashMap::new);
    let state = table.entry(geometry).or_default();
    operation(state)
}

define_property!(geometry_name, geometry_set_name, "scnGeometryName", copy, 0);
define_property!(
    geometry_shader_modifiers,
    geometry_set_shader_modifiers,
    "scnGeometryShaderModifiers",
    copy,
    0
);
define_property!(geometry_program, geometry_set_program, "scnGeometryProgram", id, 0);

extern "C" fn geometry_empty(class: Class, _: Sel) -> Id {
    let created = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    counted::autorelease(created)
}

extern "C" fn geometry_with_sources_elements(class: Class, _: Sel, sources: Id, elements: Id) -> Id {
    let created = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let source_items = collections::array_items(sources);
    let element_items = collections::array_items(elements);
    for &item in source_items.iter().chain(element_items.iter()) {
        counted::keep(item);
    }
    with_geometry_mut(created, |state| {
        state.sources = source_items;
        state.elements = element_items;
    });
    counted::autorelease(created)
}

extern "C" fn geometry_sources(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&sources_and_elements(this).0)
}

extern "C" fn geometry_sources_for_semantic(this: Id, _: Sel, semantic: Id) -> Id {
    let wanted = if semantic == 0 {
        String::new()
    } else {
        string::get(semantic)
    };
    let sources = sources_and_elements(this).0;
    let matching: Vec<Id> = sources
        .into_iter()
        .filter(|&source_id| source_snapshot(source_id).is_some_and(|state| state.semantic == wanted))
        .collect();
    collections::array_autoreleased(&matching)
}

extern "C" fn geometry_elements(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&sources_and_elements(this).1)
}

extern "C" fn geometry_element_count(this: Id, _: Sel) -> isize {
    with_geometry(this, |state| match &state.mesh {
        Some(mesh) if state.procedural => mesh.element_triangles.len() as isize,
        _ => state.elements.len() as isize,
    })
}

extern "C" fn geometry_element_at_index(this: Id, _: Sel, index: usize) -> Id {
    sources_and_elements(this).1.get(index).copied().unwrap_or(0)
}

extern "C" fn geometry_materials(this: Id, _: Sel) -> Id {
    // Apple's own shapes begin with one plain material.
    if with_geometry(this, |state| state.materials.is_empty() && state.procedural) {
        geometry_first_material(this, 0);
    }
    collections::array_autoreleased(&with_geometry(this, |state| state.materials.clone()))
}

extern "C" fn geometry_set_materials(this: Id, _: Sel, array: Id) {
    let items = collections::array_items(array);
    for &item in &items {
        counted::keep(item);
    }
    with_geometry_mut(this, |state| {
        state.materials = items;
    });
}

extern "C" fn geometry_first_material(this: Id, _: Sel) -> Id {
    let existing = with_geometry(this, |state| state.materials.first().copied().unwrap_or(0));
    if existing != 0 {
        return existing;
    }
    let material = runtime::send(runtime::class_named("SCNMaterial"), "material", &[]);
    if material != 0 {
        counted::keep(material);
        with_geometry_mut(this, |state| {
            state.materials.push(material);
        });
    }
    material
}

extern "C" fn geometry_set_first_material(this: Id, _: Sel, material: Id) {
    if material != 0 {
        counted::keep(material);
    }
    with_geometry_mut(this, |state| {
        if material == 0 {
            if !state.materials.is_empty() {
                state.materials.remove(0);
            }
        } else if state.materials.is_empty() {
            state.materials.push(material);
        } else {
            state.materials[0] = material;
        }
    });
}

extern "C" fn geometry_insert_material(this: Id, _: Sel, material: Id, index: usize) {
    if material == 0 {
        return;
    }
    counted::keep(material);
    with_geometry_mut(this, |state| {
        let clamped = index.min(state.materials.len());
        state.materials.insert(clamped, material);
    });
}

extern "C" fn geometry_remove_material(this: Id, _: Sel, index: usize) {
    with_geometry_mut(this, |state| {
        if index < state.materials.len() {
            state.materials.remove(index);
        }
    });
}

extern "C" fn geometry_replace_material(this: Id, _: Sel, index: usize, material: Id) {
    if material == 0 {
        return;
    }
    counted::keep(material);
    with_geometry_mut(this, |state| {
        if index < state.materials.len() {
            state.materials[index] = material;
        }
    });
}

extern "C" fn geometry_material_with_name(this: Id, _: Sel, name: Id) -> Id {
    if name == 0 {
        return 0;
    }
    let wanted = string::get(name);
    let materials = with_geometry(this, |state| state.materials.clone());
    for material in materials {
        let material_name = runtime::send(material, "name", &[]);
        if material_name != 0 && string::get(material_name) == wanted {
            return material;
        }
    }
    0
}

extern "C" fn geometry_get_bounding_box(this: Id, _: Sel, minimum: *mut ScnVector3, maximum: *mut ScnVector3) -> bool {
    let Some(bounds) = geometry_bounds(this) else {
        if !minimum.is_null() {
            unsafe { *minimum = VECTOR3_ZERO };
        }
        if !maximum.is_null() {
            unsafe { *maximum = VECTOR3_ZERO };
        }
        return false;
    };
    if !minimum.is_null() {
        unsafe { *minimum = bounds.minimum };
    }
    if !maximum.is_null() {
        unsafe { *maximum = bounds.maximum };
    }
    true
}

extern "C" fn geometry_set_bounding_box(this: Id, _: Sel, minimum: *const ScnVector3, maximum: *const ScnVector3) {
    with_geometry_mut(this, |state| {
        if minimum.is_null() || maximum.is_null() {
            state.custom_bounds = None;
        } else {
            state.custom_bounds = Some(ScnBoundingBox {
                minimum: unsafe { *minimum },
                maximum: unsafe { *maximum },
            });
        }
    });
}

extern "C" fn geometry_get_bounding_sphere(this: Id, _: Sel, center: *mut ScnVector3, radius: *mut f64) -> bool {
    let ball = geometry_ball(this);
    let (middle, size) = ball.unwrap_or((VECTOR3_ZERO, 0.0));
    if !center.is_null() {
        unsafe { *center = middle };
    }
    if !radius.is_null() {
        unsafe { *radius = f64::from(size) };
    }
    ball.is_some()
}

extern "C" fn geometry_bounding_box(this: Id, _: Sel) -> ScnBoundingBox {
    geometry_bounds(this).unwrap_or_default()
}

extern "C" fn geometry_bounding_sphere(this: Id, _: Sel) -> ScnBoundingSphere {
    let mut center = VECTOR3_ZERO;
    let mut radius = 0.0f64;
    geometry_get_bounding_sphere(this, 0, &mut center, &mut radius);
    ScnBoundingSphere {
        center,
        radius: radius as f32,
    }
}

extern "C" fn geometry_copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::lock().class_of(this);
    let cloned = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let snapshot = with_geometry(this, Clone::clone);
    with_geometry_mut(cloned, |state| {
        *state = snapshot;
    });
    for key in ["scnGeometryName", "scnGeometryShaderModifiers", "scnGeometryProgram"] {
        let value = property_get(this, key).unwrap_or(0) as Id;
        if value != 0 {
            property_set_object(cloned, key, value);
        }
    }
    copy_shape_properties(this, cloned);
    cloned
}
