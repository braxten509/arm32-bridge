//! Archiving (`encodeWithCoder:`) for SceneKit shapes, meshes, sources, elements, and materials.
//!
//! Used by `super::saved_shapes::register`. Writes the exact key format decoded by `saved_shapes`
//! (`make_ready_shape`, `make_mesh`, and `make_material`).
//!
//! Uses `super::saved_shapes::{COUNTS, KINDS, PARTS, SIZES}`, `crate::apple::core_data::{collections,
//! string}`, `crate::apple::shared::{counted, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register_encoders`, typed coder helpers, and the five `encodeWithCoder:`
//! implementations.

use super::saved_shapes::{COUNTS, KINDS, PARTS, SIZES};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::{counted, object};
use crate::apple_objects::runtime::{self, Id};

/// Registers `encodeWithCoder:` on `SCNGeometry`, its source/element buffers, and material classes.
pub(super) fn register_encoders() {
    for (class_name, imp) in [
        ("SCNGeometry", encode_geometry as usize),
        ("SCNGeometrySource", encode_geometry_source as usize),
        ("SCNGeometryElement", encode_geometry_element as usize),
        ("SCNMaterial", encode_material as usize),
        ("SCNMaterialProperty", encode_property as usize),
    ] {
        object::methods(runtime::class_named(class_name), &[("encodeWithCoder:", imp)]);
    }
}

fn encode_flag(coder: Id, key: &str, value: bool) {
    runtime::send(
        coder,
        "encodeBool:forKey:",
        &[usize::from(value), counted::autorelease(string::make(key))],
    );
}

fn encode_real(coder: Id, key: &str, value: f64) {
    let key_id = counted::autorelease(string::make(key));
    let selector = runtime::sel("encodeDouble:forKey:");
    if let Some(implementation) = runtime::imp_for(coder, selector) {
        let send_real: extern "C" fn(Id, runtime::Sel, f64, Id) = unsafe { std::mem::transmute(implementation) };
        send_real(coder, selector, value, key_id);
    }
}

fn encode_whole(coder: Id, key: &str, value: isize) {
    runtime::send(
        coder,
        "encodeInteger:forKey:",
        &[value as usize, counted::autorelease(string::make(key))],
    );
}

fn encode_object(coder: Id, key: &str, value: Id) {
    if value != 0 {
        runtime::send(
            coder,
            "encodeObject:forKey:",
            &[value, counted::autorelease(string::make(key))],
        );
    }
}

fn encode_array(coder: Id, key: &str, items: &[Id]) {
    if !items.is_empty() {
        let list = collections::array_from(items);
        encode_object(coder, key, list);
        counted::release(list);
    }
}

extern "C" fn encode_geometry(this: Id, _: runtime::Sel, coder: Id) {
    let class_name = string::describe_class_of(this);
    let prefix = class_name.trim_start_matches("SCN").to_lowercase();
    encode_object(coder, "name", runtime::send(this, "name", &[]));
    encode_object(coder, "materials", runtime::send(this, "materials", &[]));
    if class_name == "SCNGeometry" {
        let sources = collections::array_items(runtime::send(this, "geometrySources", &[]));
        let elements = collections::array_items(runtime::send(this, "geometryElements", &[]));
        let mut channels = Vec::new();
        for kind in KINDS {
            let group: Vec<Id> = sources
                .iter()
                .copied()
                .filter(|&source| {
                    let semantic = runtime::send(source, "semantic", &[]);
                    semantic != 0 && string::get(semantic) == kind
                })
                .collect();
            channels.extend((0..group.len()).map(|_| collections::number_int(0)));
            encode_array(coder, kind, &group);
        }
        encode_array(coder, "sourceChannels", &channels);
        channels.into_iter().for_each(counted::release);
        encode_array(coder, "elements", &elements);
        return;
    }
    for (name, _) in SIZES {
        if let Some(implementation) = runtime::responds(this, name)
            .then(|| runtime::imp_for(this, runtime::sel(name)))
            .flatten()
        {
            let read_real: extern "C" fn(Id, runtime::Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
            encode_real(coder, &format!("{prefix}{name}"), read_real(this, runtime::sel(name)));
        }
    }
    for (name, _) in COUNTS {
        if name == "geodesic" {
            if runtime::responds(this, "isGeodesic") {
                encode_flag(coder, "geodesic", runtime::send(this, "isGeodesic", &[]) & 1 != 0);
            }
            continue;
        }
        if runtime::responds(this, name) {
            encode_whole(
                coder,
                &format!("{prefix}{name}"),
                runtime::send(this, name, &[]) as isize,
            );
        }
    }
}

extern "C" fn encode_geometry_source(this: Id, _: runtime::Sel, coder: Id) {
    encode_object(coder, "data", runtime::send(this, "data", &[]));
    encode_flag(
        coder,
        "floatComponents",
        runtime::send(this, "usesFloatComponents", &[]) & 1 != 0,
    );
    for key in [
        "vectorCount",
        "componentsPerVector",
        "bytesPerComponent",
        "dataOffset",
        "dataStride",
    ] {
        encode_whole(coder, key, runtime::send(this, key, &[]) as isize);
    }
}

extern "C" fn encode_geometry_element(this: Id, _: runtime::Sel, coder: Id) {
    encode_object(coder, "elementData", runtime::send(this, "data", &[]));
    for key in ["primitiveType", "primitiveCount", "bytesPerIndex"] {
        encode_whole(coder, key, runtime::send(this, key, &[]) as isize);
    }
    encode_whole(coder, "indicesChannelCount", 1);
}

extern "C" fn encode_material(this: Id, _: runtime::Sel, coder: Id) {
    encode_object(coder, "name", runtime::send(this, "name", &[]));
    encode_object(
        coder,
        "lightingModelName",
        runtime::send(this, "lightingModelName", &[]),
    );
    for name in PARTS {
        encode_object(coder, name, runtime::send(this, name, &[]));
    }
    for name in ["shininess", "transparency"] {
        let selector = runtime::sel(name);
        if let Some(implementation) = runtime::imp_for(this, selector) {
            let read_real: extern "C" fn(Id, runtime::Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
            encode_real(coder, name, read_real(this, selector));
        }
    }
    for (getter, key) in [
        ("isLitPerPixel", "litPerPixel"),
        ("isDoubleSided", "doubleSided"),
        ("cullMode", "cullMode"),
        ("blendMode", "blendMode"),
        ("transparencyMode", "transparencyMode"),
        ("locksAmbientWithDiffuse", "locksAmbientWithDiffuse"),
        ("writesToDepthBuffer", "writesToDepthBuffer"),
        ("readsFromDepthBuffer", "readsFromDepthBuffer"),
        ("colorBufferWriteMask", "colorBufferWriteMask"),
    ] {
        encode_whole(coder, key, runtime::send(this, getter, &[]) as isize);
    }
}

extern "C" fn encode_property(this: Id, _: runtime::Sel, coder: Id) {
    let contents = runtime::send(this, "contents", &[]);
    if collections::is_number(contents) {
        encode_real(coder, "float", collections::number_as_f64(contents));
    } else if contents != 0 {
        encode_object(coder, "color", contents);
    }
    let selector = runtime::sel("intensity");
    if let Some(implementation) = runtime::imp_for(this, selector) {
        let read_real: extern "C" fn(Id, runtime::Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
        encode_real(coder, "intensity", read_real(this, selector));
    }
    for name in [
        "wrapS",
        "wrapT",
        "minificationFilter",
        "magnificationFilter",
        "mipFilter",
        "mappingChannel",
    ] {
        encode_whole(coder, name, runtime::send(this, name, &[]) as isize);
    }
}
