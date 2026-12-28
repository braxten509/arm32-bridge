//! `SCNGeometry` mesh container, material list management, and bounding-volume queries.
//!
//! Used by `super::register`, `super::shape_pieces`, `super::node`, `super::physics`,
//! `super::line_hits`, `super::scene_queries`, and `super::renderer`. Delegates raw buffer storage
//! and decoding to `super::geometry_buffers`.
//!
//! Uses `super::geometry_buffers`, `super::math`, `super::node`, `super::primitive_meshes`,
//! `super::shape_pieces`, `crate::apple::core_data`, `crate::apple::shared::{counted, object,
//! properties}`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: geometry table and `GeometryState`, public `register`,
//! `set_procedural_mesh`, `set_procedural_shape`, `decoded_mesh`, `geometry_material_list`,
//! `geometry_effective_material_count`, `geometry_bounds`, and `geometry_ball`, the independent
//! on-demand buffer makers, and Objective-C `SCNGeometry` methods.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::geometry_buffers::{
    self, build_element, build_source, decode_sources_and_elements, source_snapshot, PRIMITIVE_TRIANGLES,
    SEMANTIC_NORMAL, SEMANTIC_TEXCOORD, SEMANTIC_VERTEX,
};
use super::math::{vector3_length, vector3_sub, ScnBoundingBox, ScnBoundingSphere, ScnVector3, VECTOR3_ZERO};
use super::node::{bounds_center, expand_bounds};
use super::primitive_meshes::{box_part_count, merge_box_parts};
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

/// Stored sources, elements, materials, bounds, and procedural mesh cache for an `SCNGeometry`.
#[derive(Clone, Default)]
struct GeometryState {
    /// Cached `SCNGeometrySource` list; for built-in shapes, built once on first query and kept.
    sources: Option<Vec<Id>>,
    /// Cached `SCNGeometryElement` list; for built-in shapes, built once on first query and kept.
    elements: Option<Vec<Id>>,
    materials: Vec<Id>,
    /// Whether materials were explicitly set or defaulted, distinguishing untouched from empty.
    materials_explicit: bool,
    /// The live renderable vertices and triangles.
    mesh: Option<Arc<DecodedMesh>>,
    /// Separate mesh exposed by `geometrySources` and `geometryElements` when it differs from rendering.
    exposed_mesh: Option<Arc<DecodedMesh>>,
    /// Analytic local bounding box for built-in shapes, updated whenever shape dimensions change.
    analytic_bounds: Option<ScnBoundingBox>,
    /// Whether this geometry supplies analytic bounds (false for extruded text/shapes).
    has_analytic_bounds: bool,
    /// Whether this geometry is a built-in procedural shape whose sources/elements build on demand.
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

/// Replaces `geometry`'s procedural mesh while preserving any already-frozen sources or elements.
pub fn set_procedural_mesh(geometry: Id, mesh: DecodedMesh) {
    with_geometry_mut(geometry, |state| {
        state.mesh = Some(Arc::new(mesh));
        state.exposed_mesh = None;
        state.analytic_bounds = None;
        state.has_analytic_bounds = false;
        state.procedural = true;
    });
}

/// Replaces `geometry`'s live mesh, optional separate exposed mesh, and analytic bounding box.
///
/// Built-in shapes keep any `geometrySources` or `geometryElements` already queried and frozen.
pub fn set_procedural_shape(
    geometry: Id,
    rendered: DecodedMesh,
    exposed: Option<DecodedMesh>,
    analytic_bounds: Option<ScnBoundingBox>,
) {
    with_geometry_mut(geometry, |state| {
        state.mesh = Some(Arc::new(rendered));
        state.exposed_mesh = exposed.map(Arc::new);
        state.analytic_bounds = analytic_bounds;
        state.has_analytic_bounds = true;
        state.procedural = true;
    });
}

/// Returns the decoded renderable mesh for `geometry`.
pub fn decoded_mesh(geometry: Id) -> Arc<DecodedMesh> {
    if geometry == 0 {
        return Arc::default();
    }
    let (cached, sources, elements) = with_geometry(geometry, |state| {
        (
            state.mesh.clone(),
            state.sources.clone().unwrap_or_default(),
            state.elements.clone().unwrap_or_default(),
        )
    });
    if let Some(mesh) = cached {
        return mesh;
    }
    let mesh = Arc::new(decode_sources_and_elements(&sources, &elements));
    with_geometry_mut(geometry, |state| state.mesh = Some(mesh.clone()));
    mesh
}

/// Returns the materials list assigned to `geometry`.
pub fn geometry_material_list(geometry: Id) -> Vec<Id> {
    if geometry == 0 {
        return Vec::new();
    }
    with_geometry(geometry, |state| state.materials.clone())
}

/// Returns how many material slots `geometry` currently has (1 for an untouched built-in shape).
pub fn geometry_effective_material_count(geometry: Id) -> usize {
    if geometry == 0 {
        return 0;
    }
    with_geometry(geometry, effective_material_count)
}

/// Computes the finite, ordered local bounding box of `geometry` for physics, hits, and culling.
pub fn geometry_bounds(geometry: Id) -> Option<ScnBoundingBox> {
    raw_geometry_bounds(geometry).filter(|bounds| is_finite_ordered(*bounds))
}

/// The ball around the middle of `geometry`'s box that all its points are in.
pub fn geometry_ball(geometry: Id) -> Option<(ScnVector3, f32)> {
    let center = bounds_center(geometry_bounds(geometry)?);
    let mesh = decoded_mesh(geometry);
    let far = mesh
        .positions
        .iter()
        .filter(|point| vector_is_finite(**point))
        .map(|&point| vector3_length(vector3_sub(point, center)));
    Some((center, far.fold(0.0, f32::max)))
}

// ----- On-demand buffer builders -----

/// Returns `geometry`'s source objects, building and freezing a built-in shape's on first query.
fn ensure_sources(geometry: Id) -> Vec<Id> {
    ensure_cached_buffers(
        geometry,
        |state| &mut state.sources,
        |_| 0,
        |mesh, _| sources_of_mesh(mesh),
    )
}

/// Returns `geometry`'s element objects, building and freezing a built-in shape's on first query.
fn ensure_elements(geometry: Id) -> Vec<Id> {
    let is_box = runtime::is_kind_of(geometry, runtime::class_named("SCNBox"));
    ensure_cached_buffers(
        geometry,
        |state| &mut state.elements,
        |state| {
            if is_box {
                box_part_count(effective_material_count(state))
            } else {
                0
            }
        },
        |mesh, parts| elements_of_mesh(mesh, (parts > 0).then_some(parts)),
    )
}

fn ensure_cached_buffers(
    geometry: Id,
    slot: impl Fn(&mut GeometryState) -> &mut Option<Vec<Id>>,
    version: impl Fn(&GeometryState) -> usize,
    build: impl Fn(&DecodedMesh, usize) -> Vec<Id>,
) -> Vec<Id> {
    loop {
        let (cached, mesh, tag) = with_geometry_mut(geometry, |state| {
            if let Some(existing) = slot(state) {
                return (Some(existing.clone()), None, 0);
            }
            if !state.procedural {
                return (Some(Vec::new()), None, 0);
            }
            (
                None,
                state.exposed_mesh.clone().or_else(|| state.mesh.clone()),
                version(state),
            )
        });
        if let Some(items) = cached {
            return items;
        }
        let Some(mesh) = mesh else {
            return Vec::new();
        };
        let built = build(&mesh, tag);
        let outcome = with_geometry_mut(geometry, |state| {
            if let Some(existing) = slot(state) {
                return Ok(Some(existing.clone()));
            }
            let current = state.exposed_mesh.as_ref().or(state.mesh.as_ref());
            if current.is_some_and(|now| Arc::ptr_eq(now, &mesh)) && version(state) == tag {
                *slot(state) = Some(built.clone());
                Ok(None)
            } else {
                Err(())
            }
        });
        match outcome {
            Ok(Some(existing)) => {
                release_objects(&built);
                return existing;
            }
            Ok(None) => return built,
            Err(()) => release_objects(&built),
        }
    }
}

fn sources_of_mesh(mesh: &DecodedMesh) -> Vec<Id> {
    if mesh.positions.is_empty() {
        return Vec::new();
    }
    let pack_vectors = |list: &[ScnVector3]| -> Vec<u8> {
        list.iter()
            .flat_map(|item| [item.x, item.y, item.z])
            .flat_map(f32::to_le_bytes)
            .collect()
    };
    let spot_bytes: Vec<u8> = mesh
        .texcoords
        .iter()
        .flatten()
        .copied()
        .flat_map(f32::to_le_bytes)
        .collect();
    let count = mesh.positions.len() as isize;
    vec![
        build_source(pack_vectors(&mesh.positions), SEMANTIC_VERTEX, count, true, 3, 4, 0, 12),
        build_source(pack_vectors(&mesh.normals), SEMANTIC_NORMAL, count, true, 3, 4, 0, 12),
        build_source(spot_bytes, SEMANTIC_TEXCOORD, count, true, 2, 4, 0, 8),
    ]
}

fn elements_of_mesh(mesh: &DecodedMesh, box_parts: Option<usize>) -> Vec<Id> {
    if mesh.element_triangles.is_empty() {
        return Vec::new();
    }
    let short_indices = mesh.positions.len() <= usize::from(u16::MAX) + 1;
    let bytes_per_index = if short_indices { 2 } else { 4 };
    let build = |triangles: &[[usize; 3]]| {
        let index_bytes: Vec<u8> = if short_indices {
            triangles
                .iter()
                .flatten()
                .flat_map(|&index| (index as u16).to_le_bytes())
                .collect()
        } else {
            triangles
                .iter()
                .flatten()
                .flat_map(|&index| (index as u32).to_le_bytes())
                .collect()
        };
        build_element(
            index_bytes,
            PRIMITIVE_TRIANGLES,
            triangles.len() as isize,
            bytes_per_index,
        )
    };
    match box_parts {
        Some(parts) => merge_box_parts(&mesh.element_triangles, parts)
            .iter()
            .map(|triangles| build(triangles))
            .collect(),
        None => mesh
            .element_triangles
            .iter()
            .map(|triangles| build(triangles))
            .collect(),
    }
}

fn effective_material_count(state: &GeometryState) -> usize {
    if state.materials.is_empty() && state.procedural && !state.materials_explicit {
        1
    } else {
        state.materials.len()
    }
}

fn ensure_default_material(geometry: Id) {
    let needs_default = with_geometry(geometry, |state| {
        state.procedural && !state.materials_explicit && state.materials.is_empty()
    });
    if !needs_default {
        return;
    }
    let material = runtime::send(runtime::class_named("SCNMaterial"), "material", &[]);
    if material == 0 {
        return;
    }
    counted::keep(material);
    let stored = with_geometry_mut(geometry, |state| {
        if state.procedural && !state.materials_explicit && state.materials.is_empty() {
            state.materials.push(material);
            state.materials_explicit = true;
            true
        } else {
            false
        }
    });
    if !stored {
        counted::release(material);
    }
}

fn raw_geometry_bounds(geometry: Id) -> Option<ScnBoundingBox> {
    if geometry == 0 {
        return None;
    }
    let (custom, analytic, has_analytic) = with_geometry(geometry, |state| {
        (state.custom_bounds, state.analytic_bounds, state.has_analytic_bounds)
    });
    if let Some(bounds) = custom {
        return (!bounds_has_nan(bounds)).then_some(bounds);
    }
    if has_analytic {
        return analytic.filter(|bounds| !bounds_has_nan(*bounds));
    }
    let mesh = decoded_mesh(geometry);
    let mut bounds = None;
    for &position in &mesh.positions {
        if vector_is_finite(position) {
            bounds = Some(expand_bounds(bounds, position));
        }
    }
    bounds
}

fn vector_is_finite(vector: ScnVector3) -> bool {
    vector.x.is_finite() && vector.y.is_finite() && vector.z.is_finite()
}

fn bounds_has_nan(bounds: ScnBoundingBox) -> bool {
    let (low, high) = (bounds.minimum, bounds.maximum);
    [low.x, low.y, low.z, high.x, high.y, high.z]
        .iter()
        .any(|value| value.is_nan())
}

fn is_finite_ordered(bounds: ScnBoundingBox) -> bool {
    let (low, high) = (bounds.minimum, bounds.maximum);
    vector_is_finite(low) && vector_is_finite(high) && low.x <= high.x && low.y <= high.y && low.z <= high.z
}

fn release_objects(items: &[Id]) {
    items.iter().copied().for_each(counted::release);
}

fn with_geometry<ResultType>(geometry: Id, operation: impl FnOnce(&GeometryState) -> ResultType) -> ResultType {
    with_geometry_mut(geometry, |state| operation(state))
}

fn with_geometry_mut<ResultType>(geometry: Id, operation: impl FnOnce(&mut GeometryState) -> ResultType) -> ResultType {
    let mut guard = GEOMETRY_TABLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = guard.get_or_insert_with(HashMap::new).entry(geometry).or_default();
    operation(state)
}

// ----- Objective-C SCNGeometry methods -----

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
        state.sources = Some(source_items);
        state.elements = Some(element_items);
    });
    counted::autorelease(created)
}

extern "C" fn geometry_sources(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&ensure_sources(this))
}

extern "C" fn geometry_sources_for_semantic(this: Id, _: Sel, semantic: Id) -> Id {
    let wanted = if semantic == 0 {
        String::new()
    } else {
        string::get(semantic)
    };
    let matching: Vec<Id> = ensure_sources(this)
        .into_iter()
        .filter(|&source_id| source_snapshot(source_id).is_some_and(|state| state.semantic == wanted))
        .collect();
    collections::array_autoreleased(&matching)
}

extern "C" fn geometry_elements(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&ensure_elements(this))
}

extern "C" fn geometry_element_count(this: Id, _: Sel) -> isize {
    ensure_elements(this).len() as isize
}

extern "C" fn geometry_element_at_index(this: Id, _: Sel, index: usize) -> Id {
    ensure_elements(this).get(index).copied().unwrap_or(0)
}

extern "C" fn geometry_materials(this: Id, _: Sel) -> Id {
    ensure_default_material(this);
    collections::array_autoreleased(&with_geometry(this, |state| state.materials.clone()))
}

extern "C" fn geometry_set_materials(this: Id, _: Sel, array: Id) {
    let items = collections::array_items(array);
    for &item in &items {
        counted::keep(item);
    }
    let old = with_geometry_mut(this, |state| {
        state.materials_explicit = true;
        std::mem::replace(&mut state.materials, items)
    });
    release_objects(&old);
}

extern "C" fn geometry_first_material(this: Id, _: Sel) -> Id {
    ensure_default_material(this);
    let existing = with_geometry(this, |state| state.materials.first().copied().unwrap_or(0));
    if existing != 0 {
        return existing;
    }
    let material = runtime::send(runtime::class_named("SCNMaterial"), "material", &[]);
    if material != 0 {
        counted::keep(material);
        let stored = with_geometry_mut(this, |state| {
            state.materials_explicit = true;
            if state.materials.is_empty() {
                state.materials.push(material);
                true
            } else {
                false
            }
        });
        if !stored {
            counted::release(material);
            return with_geometry(this, |state| state.materials.first().copied().unwrap_or(0));
        }
    }
    material
}

extern "C" fn geometry_set_first_material(this: Id, _: Sel, material: Id) {
    ensure_default_material(this);
    if material != 0 {
        counted::keep(material);
    }
    let removed = with_geometry_mut(this, |state| {
        state.materials_explicit = true;
        if material == 0 {
            (!state.materials.is_empty()).then(|| state.materials.remove(0))
        } else if state.materials.is_empty() {
            state.materials.push(material);
            None
        } else {
            Some(std::mem::replace(&mut state.materials[0], material))
        }
    });
    if let Some(old) = removed {
        counted::release(old);
    }
}

extern "C" fn geometry_insert_material(this: Id, _: Sel, material: Id, index: usize) {
    if material == 0 {
        return;
    }
    ensure_default_material(this);
    counted::keep(material);
    with_geometry_mut(this, |state| {
        state.materials_explicit = true;
        let clamped = index.min(state.materials.len());
        state.materials.insert(clamped, material);
    });
}

extern "C" fn geometry_remove_material(this: Id, _: Sel, index: usize) {
    ensure_default_material(this);
    let removed = with_geometry_mut(this, |state| {
        state.materials_explicit = true;
        (index < state.materials.len()).then(|| state.materials.remove(index))
    });
    if let Some(old) = removed {
        counted::release(old);
    }
}

extern "C" fn geometry_replace_material(this: Id, _: Sel, index: usize, material: Id) {
    if material == 0 {
        return;
    }
    ensure_default_material(this);
    counted::keep(material);
    let replaced = with_geometry_mut(this, |state| {
        state.materials_explicit = true;
        (index < state.materials.len()).then(|| std::mem::replace(&mut state.materials[index], material))
    });
    match replaced {
        Some(old) => counted::release(old),
        None => counted::release(material),
    }
}

extern "C" fn geometry_material_with_name(this: Id, _: Sel, name: Id) -> Id {
    if name == 0 {
        return 0;
    }
    ensure_default_material(this);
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
    let found = raw_geometry_bounds(this);
    let (low, high) = found.map_or((VECTOR3_ZERO, VECTOR3_ZERO), |bounds| (bounds.minimum, bounds.maximum));
    if !minimum.is_null() {
        unsafe { *minimum = low };
    }
    if !maximum.is_null() {
        unsafe { *maximum = high };
    }
    found.is_some()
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
    raw_geometry_bounds(this).unwrap_or_default()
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
    let mut snapshot = with_geometry(this, Clone::clone);
    for &material in &snapshot.materials {
        counted::keep(material);
    }
    if snapshot.procedural {
        snapshot.sources = None;
        snapshot.elements = None;
    } else {
        for &item in snapshot
            .sources
            .iter()
            .flatten()
            .chain(snapshot.elements.iter().flatten())
        {
            counted::keep(item);
        }
    }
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
