//! Shapes that change while they are shown.
//!
//! Blended ones (`SCNMorpher`), ones moved by bones (`SCNSkinner`), and simpler ones from afar (`SCNLevelOfDetail`).
//!
//! Used by `super::register` and by `super::renderer`, which asks for each node's mesh as it is right now.
//! Uses `super::{geometry, geometry_buffers, math, node}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{described, object, properties}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the classes, `mesh_now`, blending, bones, simpler shapes, and the methods.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::geometry::{decoded_mesh, geometry_ball};
use super::geometry_buffers::{decode_source_vectors, source_snapshot, DecodedMesh};
use super::math::{
    matrix4_multiply, matrix4_transform_direction, matrix4_transform_point, vector3_add, vector3_length,
    vector3_normalize, vector3_scale, vector3_sub, ScnMatrix4, ScnVector3, MATRIX4_IDENTITY, VECTOR3_ZERO,
};
use super::node::node_world_matrix;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Make;
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Whole};
use crate::apple::shared::described::{describe, extend, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `SCNMorpherCalculationModeAdditive`; the other one, 0, blends between whole shapes.
const ADDITIVE: u64 = 1;

/// Until a game makes one of these, no node is asked for them.
static ANY: AtomicBool = AtomicBool::new(false);

/// The weights of each morpher's shapes.
static WEIGHTS: Mutex<Option<HashMap<Id, Vec<f32>>>> = Mutex::new(None);
static SKINS: Mutex<Option<HashMap<Id, Arc<Skin>>>> = Mutex::new(None);

/// What a skinner knows of its shape: which bones move each corner, and how much.
struct Skin {
    /// For each corner of the shape.
    pulls: Vec<Vec<(usize, f32)>>,
    /// From the shape at rest to each bone.
    to_bones: Vec<ScnMatrix4>,
}

const NEW: &[Described] = &[
    Described {
        name: "SCNMorpher",
        properties: &[
            ("targets", Copied),
            ("calculationMode", Whole(0)),
            ("unifiesNormals", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "SCNSkinner",
        properties: &[
            ("baseGeometry", Strong),
            ("bones", Copied),
            ("skeleton", Strong),
            ("boneWeights", Strong),
            ("boneIndices", Strong),
            ("boneInverseBindTransforms", Copied),
        ],
        ..BARE
    },
    Described {
        name: "SCNLevelOfDetail",
        properties: &[
            ("geometry", Strong),
            ("screenSpaceRadius", Real(0.0)),
            ("worldSpaceDistance", Real(0.0)),
        ],
        of_class: &[
            (
                "levelOfDetailWithGeometry:screenSpaceRadius:",
                Make(&["geometry", "screenSpaceRadius"]),
            ),
            (
                "levelOfDetailWithGeometry:worldSpaceDistance:",
                Make(&["geometry", "worldSpaceDistance"]),
            ),
        ],
        ..BARE
    },
];

const ADDED: &[Described] = &[Described {
    name: "SCNGeometry",
    properties: &[
        ("tessellator", Strong),
        ("subdivisionLevel", Whole(0)),
        ("edgeCreasesElement", Strong),
        ("edgeCreasesSource", Strong),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(NEW);
    extend(ADDED);
    methods(
        runtime::class_named("SCNMorpher"),
        &[
            ("weightForTargetAtIndex:", weight as usize),
            ("setWeight:forTargetAtIndex:", set_weight as usize),
            ("weightForTargetNamed:", weight_named as usize),
            ("setWeight:forTargetNamed:", set_weight_named as usize),
            ("weights", weights as usize),
            ("setWeights:", set_weights as usize),
        ],
    );
    let skinner = runtime::class_named("SCNSkinner");
    class_methods(
        skinner,
        &[(
            "skinnerWithBaseGeometry:bones:boneInverseBindTransforms:boneWeights:boneIndices:",
            make_skinner as usize,
        )],
    );
    methods(
        skinner,
        &[
            ("baseGeometryBindTransform", bind_transform as usize),
            ("setBaseGeometryBindTransform:", set_bind_transform as usize),
        ],
    );
    methods(
        runtime::class_named("SCNNode"),
        &[
            ("morpher", node_morpher as usize),
            ("setMorpher:", node_set_morpher as usize),
            ("skinner", node_skinner as usize),
            ("setSkinner:", node_set_skinner as usize),
        ],
    );
    methods(
        runtime::class_named("SCNGeometry"),
        &[
            ("levelsOfDetail", levels as usize),
            ("setLevelsOfDetail:", set_levels as usize),
        ],
    );
    runtime::on_object_finished(forget);
}

fn forget(object: Id) {
    if !ANY.load(Ordering::Relaxed) {
        return;
    }
    if let Some(all) = WEIGHTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        all.remove(&object);
    }
    if let Some(all) = SKINS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        all.remove(&object);
    }
}

fn held(object: Id, key: &'static str) -> Id {
    property_get(object, key).unwrap_or(0) as Id
}

/// The mesh of a node as it is right now, and where that mesh stands when that isn't where the node does.
pub(super) fn mesh_now(
    node: Id,
    geometry: Id,
    world: ScnMatrix4,
    eye: ScnVector3,
) -> (Arc<DecodedMesh>, Option<ScnMatrix4>) {
    if !ANY.load(Ordering::Relaxed) {
        return (decoded_mesh(geometry), None);
    }
    let geometry = simpler(geometry, world, eye);
    let (morpher, skinner) = (held(node, "morpher"), held(node, "skinner"));
    let mut mesh = decoded_mesh(geometry);
    if let Some(blended) = blended(morpher, &mesh) {
        mesh = Arc::new(blended);
    }
    if let Some(bent) = bent(skinner, &mesh) {
        return (Arc::new(bent), Some(MATRIX4_IDENTITY));
    }
    (mesh, None)
}

// ----- Blending -----

fn weights_of(morpher: Id) -> Vec<f32> {
    let all = WEIGHTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    all.as_ref()
        .and_then(|all| all.get(&morpher).cloned())
        .unwrap_or_default()
}

/// The shape between a mesh and the morpher's shapes; `None` while no shape has a weight.
fn blended(morpher: Id, base: &DecodedMesh) -> Option<DecodedMesh> {
    if morpher == 0 {
        return None;
    }
    let targets = collections::array_items(held(morpher, "targets"));
    let pulls: Vec<(Arc<DecodedMesh>, f32)> = targets
        .into_iter()
        .zip(weights_of(morpher))
        .filter(|(_, weight)| *weight != 0.0)
        .map(|(target, weight)| (decoded_mesh(target), weight))
        .collect();
    if pulls.is_empty() {
        return None;
    }
    let additive = property_get(morpher, "calculationMode") == Some(ADDITIVE);
    let mix = |own: &[ScnVector3], of: fn(&DecodedMesh) -> &Vec<ScnVector3>| -> Vec<ScnVector3> {
        let mut mixed = own.to_vec();
        for (target, weight) in &pulls {
            for ((to, from), wanted) in mixed.iter_mut().zip(own).zip(of(target)) {
                let step = if additive { *wanted } else { vector3_sub(*wanted, *from) };
                *to = vector3_add(*to, vector3_scale(step, *weight));
            }
        }
        mixed
    };
    let normals = mix(&base.normals, |mesh| &mesh.normals);
    Some(DecodedMesh {
        positions: mix(&base.positions, |mesh| &mesh.positions),
        normals: normals.into_iter().map(vector3_normalize).collect(),
        ..base.clone()
    })
}

extern "C" fn weight(this: Id, _: Sel, place: usize) -> f64 {
    weights_of(this).get(place).copied().map_or(0.0, f64::from)
}

extern "C" fn set_weight(this: Id, _: Sel, weight: f64, place: usize) {
    if place >= collections::array_items(held(this, "targets")).len() {
        return;
    }
    let mut all = WEIGHTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let own = all.get_or_insert_with(HashMap::new).entry(this).or_default();
    if own.len() <= place {
        own.resize(place + 1, 0.0);
    }
    own[place] = weight as f32;
}

fn place_named(morpher: Id, name: Id) -> Option<usize> {
    let wanted = string::get(name);
    collections::array_items(held(morpher, "targets"))
        .into_iter()
        .position(|target| match runtime::send(target, "name", &[]) {
            0 => false,
            name => string::get(name) == wanted,
        })
}

extern "C" fn weight_named(this: Id, selector: Sel, name: Id) -> f64 {
    place_named(this, name).map_or(0.0, |place| weight(this, selector, place))
}

extern "C" fn set_weight_named(this: Id, selector: Sel, weight: f64, name: Id) {
    if let Some(place) = place_named(this, name) {
        set_weight(this, selector, weight, place);
    }
}

extern "C" fn weights(this: Id, _: Sel) -> Id {
    let mut own = weights_of(this);
    own.resize(collections::array_items(held(this, "targets")).len(), 0.0);
    let own: Vec<Id> = own
        .into_iter()
        .map(|weight| counted::autorelease(collections::number_float(f64::from(weight))))
        .collect();
    counted::autorelease(collections::array_from(&own))
}

extern "C" fn set_weights(this: Id, selector: Sel, list: Id) {
    for (place, value) in collections::array_items(list).into_iter().enumerate() {
        set_weight(this, selector, collections::number_as_f64(value), place);
    }
}

// ----- Bones -----

extern "C" fn make_skinner(class: Class, _: Sel, geometry: Id, bones: Id, rests: Id, weights: Id, places: Id) -> Id {
    let made = runtime::alloc_instance(class);
    for (key, value) in [
        ("baseGeometry", geometry),
        ("bones", bones),
        ("boneInverseBindTransforms", rests),
        ("boneWeights", weights),
        ("boneIndices", places),
    ] {
        property_set_object(made, key, value);
    }
    let vectors = |source: Id| source_snapshot(source).map_or_else(Vec::new, |source| decode_source_vectors(&source));
    let parts = source_snapshot(weights).map_or(4, |source| source.components_per_vector.clamp(1, 4) as usize);
    // Whole numbers are read as parts of the largest one, as colors want it; bones are counted.
    let largest = source_snapshot(places).map_or(1.0, |source| {
        match (source.float_components, source.bytes_per_component) {
            (false, 1) => 255.0,
            (false, 2) => 65535.0,
            _ => 1.0,
        }
    });
    let pulls = vectors(places)
        .into_iter()
        .map(|bones| bones.map(|bone| (bone * largest).round()))
        .zip(vectors(weights))
        .map(|(bones, weights)| {
            let pairs = bones.into_iter().zip(weights).take(parts);
            pairs
                .filter(|(bone, weight)| *weight > 0.0 && *bone >= 0.0)
                .map(|(bone, weight)| (bone as usize, weight))
                .collect()
        })
        .collect();
    let to_bones = collections::array_items(rests).into_iter().map(matrix_of).collect();
    SKINS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(made, Arc::new(Skin { pulls, to_bones }));
    counted::autorelease(made)
}

/// The matrix in an `NSValue`.
fn matrix_of(value: Id) -> ScnMatrix4 {
    let selector = runtime::sel("SCNMatrix4Value");
    match runtime::imp_for(value, selector) {
        Some(implementation) if value != 0 => {
            let read: extern "C" fn(Id, Sel) -> ScnMatrix4 = unsafe { std::mem::transmute(implementation) };
            read(value, selector)
        }
        _ => MATRIX4_IDENTITY,
    }
}

/// The mesh where its bones have it, in the world.
fn bent(skinner: Id, mesh: &DecodedMesh) -> Option<DecodedMesh> {
    if skinner == 0 {
        return None;
    }
    let skin = SKINS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|all| all.get(&skinner).cloned())?;
    let bones = collections::array_items(held(skinner, "bones"));
    let rest = held_matrix(skinner);
    let moves: Vec<ScnMatrix4> = bones
        .into_iter()
        .enumerate()
        .map(|(place, bone)| {
            let to_bone = skin.to_bones.get(place).copied().unwrap_or(MATRIX4_IDENTITY);
            matrix4_multiply(matrix4_multiply(rest, to_bone), node_world_matrix(bone))
        })
        .collect();
    let pulled = |place: usize, at: ScnVector3, moved: fn(ScnMatrix4, ScnVector3) -> ScnVector3| {
        let mut whole = VECTOR3_ZERO;
        for (bone, weight) in skin.pulls.get(place).into_iter().flatten() {
            if let Some(matrix) = moves.get(*bone) {
                whole = vector3_add(whole, vector3_scale(moved(*matrix, at), *weight));
            }
        }
        whole
    };
    let positions = mesh.positions.iter().enumerate();
    let normals = mesh.normals.iter().enumerate();
    Some(DecodedMesh {
        positions: positions
            .map(|(place, at)| pulled(place, *at, matrix4_transform_point))
            .collect(),
        normals: normals
            .map(|(place, way)| vector3_normalize(pulled(place, *way, matrix4_transform_direction)))
            .collect(),
        ..mesh.clone()
    })
}

fn held_matrix(skinner: Id) -> ScnMatrix4 {
    match held(skinner, "baseGeometryBindTransform") {
        0 => MATRIX4_IDENTITY,
        value => matrix_of(value),
    }
}

extern "C" fn bind_transform(this: Id, _: Sel) -> ScnMatrix4 {
    held_matrix(this)
}

extern "C" fn set_bind_transform(this: Id, _: Sel, matrix: ScnMatrix4) {
    let class = runtime::class_named("NSValue");
    let selector = runtime::sel("valueWithSCNMatrix4:");
    if let Some(implementation) = runtime::imp_for(class, selector) {
        let make: extern "C" fn(Class, Sel, ScnMatrix4) -> Id = unsafe { std::mem::transmute(implementation) };
        property_set_object(this, "baseGeometryBindTransform", make(class, selector, matrix));
    }
}

// ----- Simpler shapes from afar -----

/// The shape to show at this distance: the last level whose distance has been passed.
fn simpler(geometry: Id, world: ScnMatrix4, eye: ScnVector3) -> Id {
    let list = held(geometry, "levelsOfDetail");
    if list == 0 {
        return geometry;
    }
    let (middle, _) = geometry_ball(geometry).unwrap_or((VECTOR3_ZERO, 0.0));
    let far = f64::from(vector3_length(vector3_sub(matrix4_transform_point(world, middle), eye)));
    let mut chosen = (0.0, geometry);
    for level in collections::array_items(list) {
        let from = property_get(level, "worldSpaceDistance").map_or(0.0, f64::from_bits);
        let shape = held(level, "geometry");
        if from > chosen.0 && far >= from && shape != 0 {
            chosen = (from, shape);
        }
    }
    chosen.1
}

extern "C" fn levels(this: Id, _: Sel) -> Id {
    held(this, "levelsOfDetail")
}

extern "C" fn set_levels(this: Id, _: Sel, list: Id) {
    ANY.store(true, Ordering::Relaxed);
    property_set_object(this, "levelsOfDetail", list);
}

// ----- Nodes -----

extern "C" fn node_morpher(this: Id, _: Sel) -> Id {
    held(this, "morpher")
}

extern "C" fn node_set_morpher(this: Id, _: Sel, morpher: Id) {
    ANY.store(true, Ordering::Relaxed);
    property_set_object(this, "morpher", morpher);
}

extern "C" fn node_skinner(this: Id, _: Sel) -> Id {
    held(this, "skinner")
}

extern "C" fn node_set_skinner(this: Id, _: Sel, skinner: Id) {
    ANY.store(true, Ordering::Relaxed);
    property_set_object(this, "skinner", skinner);
}
