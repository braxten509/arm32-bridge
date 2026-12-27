//! The methods of scattering functions, materials and property graphs.
//!
//! Used by `super` (`materials`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) fn ensure_scatter_property(this: Id, key: &'static str, semantic: usize, default_value: f32) -> Id {
    let existing = property_get(this, key).unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let created = make_float_property(key, semantic, default_value);
    property_set_object(this, key, created);
    counted::release(created);
    property_get(this, key).unwrap_or(0) as Id
}

pub(super) extern "C" fn scattering_init(this: Id, _: Sel) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    this
}

pub(super) extern "C" fn physical_init(this: Id, _: Sel) -> Id {
    scattering_init(this, 0)
}

pub(super) extern "C" fn physical_version(_: Id, _: Sel) -> isize {
    1
}

pub(super) extern "C" fn scatter_base_color(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "baseColor", SEMANTIC_BASE_COLOR, 0.5)
}
pub(super) extern "C" fn scatter_emission(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "emission", SEMANTIC_EMISSION, 0.0)
}
pub(super) extern "C" fn scatter_specular(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "specular", SEMANTIC_SPECULAR, 0.0)
}
pub(super) extern "C" fn scatter_material_ior(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "materialIndexOfRefraction", SEMANTIC_MATERIAL_IOR, 1.0)
}
pub(super) extern "C" fn scatter_interface_ior(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "interfaceIndexOfRefraction", SEMANTIC_INTERFACE_IOR, 1.0)
}
pub(super) extern "C" fn scatter_normal(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "normal", SEMANTIC_TANGENT_SPACE_NORMAL, 0.0)
}
pub(super) extern "C" fn scatter_occlusion(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "ambientOcclusion", SEMANTIC_AMBIENT_OCCLUSION, 1.0)
}
pub(super) extern "C" fn scatter_occlusion_scale(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "ambientOcclusionScale", SEMANTIC_AMBIENT_OCCLUSION_SCALE, 1.0)
}
pub(super) extern "C" fn physical_subsurface(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "subsurface", SEMANTIC_SUBSURFACE, 0.0)
}
pub(super) extern "C" fn physical_metallic(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "metallic", SEMANTIC_METALLIC, 0.0)
}
pub(super) extern "C" fn physical_specular_amount(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "specularAmount", SEMANTIC_SPECULAR, 0.5)
}
pub(super) extern "C" fn physical_specular_tint(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "specularTint", SEMANTIC_SPECULAR_TINT, 0.0)
}
pub(super) extern "C" fn physical_roughness(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "roughness", SEMANTIC_ROUGHNESS, 0.5)
}
pub(super) extern "C" fn physical_anisotropic(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "anisotropic", SEMANTIC_ANISOTROPIC, 0.0)
}
pub(super) extern "C" fn physical_anisotropic_rotation(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "anisotropicRotation", SEMANTIC_ANISOTROPIC_ROTATION, 0.0)
}
pub(super) extern "C" fn physical_sheen(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "sheen", SEMANTIC_SHEEN, 0.0)
}
pub(super) extern "C" fn physical_sheen_tint(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "sheenTint", SEMANTIC_SHEEN_TINT, 0.0)
}
pub(super) extern "C" fn physical_clearcoat(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "clearcoat", SEMANTIC_CLEARCOAT, 0.0)
}
pub(super) extern "C" fn physical_clearcoat_gloss(this: Id, _: Sel) -> Id {
    ensure_scatter_property(this, "clearcoatGloss", SEMANTIC_CLEARCOAT_GLOSS, 0.0)
}

// ----- MDLMaterial -----

pub(super) fn material_storage(this: Id) -> Id {
    let existing = property_get(this, "properties").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let array = runtime::send(runtime::class_named("NSMutableArray"), "array", &[]);
    property_set_object(this, "properties", array);
    array
}

pub(super) extern "C" fn material_init(this: Id, _: Sel) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    let _ = material_storage(this);
    this
}

pub(super) extern "C" fn material_init_with(this: Id, _: Sel, name: Id, scattering: Id) -> Id {
    material_init(this, 0);
    material_set_name(this, 0, name);
    if scattering != 0 {
        property_set_object(this, "scatteringFunction", scattering);
    }
    this
}

pub(super) extern "C" fn material_scattering(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "scatteringFunction").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let created = alloc_model("MDLScatteringFunction");
    property_set_object(this, "scatteringFunction", created);
    counted::release(created);
    property_get(this, "scatteringFunction").unwrap_or(0) as Id
}

pub(super) extern "C" fn material_face(this: Id, _: Sel) -> usize {
    property_get(this, "materialFace").unwrap_or(0) as usize
}

pub(super) extern "C" fn material_set_face(this: Id, _: Sel, face: usize) {
    property_set(this, "materialFace", face as u64);
}

pub(super) extern "C" fn material_count(this: Id, _: Sel) -> usize {
    runtime::send(material_storage(this), "count", &[])
}

pub(super) extern "C" fn material_set_property(this: Id, _: Sel, property: Id) {
    if property == 0 {
        return;
    }
    let storage = material_storage(this);
    let wanted = string::get(property_name(property, 0));
    let items = collections::array_items(storage);
    for (index, item) in items.into_iter().enumerate() {
        if string::get(property_name(item, 0)) == wanted {
            runtime::send(storage, "replaceObjectAtIndex:withObject:", &[index, property]);
            return;
        }
    }
    runtime::send(storage, "addObject:", &[property]);
}

pub(super) extern "C" fn material_remove_property(this: Id, _: Sel, property: Id) {
    if property != 0 {
        runtime::send(material_storage(this), "removeObject:", &[property]);
    }
}

pub(super) extern "C" fn material_remove_all(this: Id, _: Sel) {
    runtime::send(material_storage(this), "removeAllObjects", &[]);
}

pub(super) extern "C" fn material_property_named(this: Id, _: Sel, name: Id) -> Id {
    let wanted = string::get(name);
    for item in collections::array_items(material_storage(this)) {
        if string::get(property_name(item, 0)) == wanted {
            return item;
        }
    }
    let base = material_base(this, 0);
    if base != 0 {
        material_property_named(base, 0, name)
    } else {
        0
    }
}

pub(super) extern "C" fn material_property_semantic(this: Id, _: Sel, semantic: usize) -> Id {
    for item in collections::array_items(material_storage(this)) {
        if property_semantic(item, 0) == semantic {
            return item;
        }
    }
    let base = material_base(this, 0);
    if base != 0 {
        material_property_semantic(base, 0, semantic)
    } else {
        0
    }
}

pub(super) extern "C" fn material_properties_semantic(this: Id, _: Sel, semantic: usize) -> Id {
    let mut matched: Vec<Id> = collections::array_items(material_storage(this))
        .into_iter()
        .filter(|&item| property_semantic(item, 0) == semantic)
        .collect();
    let base = material_base(this, 0);
    if base != 0 {
        let base_items = collections::array_items(material_properties_semantic(base, 0, semantic));
        matched.extend(base_items);
    }
    collections::array_autoreleased(&matched)
}

pub(super) extern "C" fn material_object_at(this: Id, _: Sel, index: usize) -> Id {
    runtime::send(material_storage(this), "objectAtIndexedSubscript:", &[index])
}

pub(super) extern "C" fn material_resolve_textures(this: Id, _: Sel, resolver: Id) {
    for item in collections::array_items(material_storage(this)) {
        let value_type = property_type(item, 0);
        if value_type == PROPERTY_TYPE_STRING {
            let name = property_string(item, 0);
            if name != 0 {
                let texture = runtime::send(
                    runtime::class_named("MDLTexture"),
                    "textureNamed:assetResolver:",
                    &[name, resolver],
                );
                if texture != 0 {
                    let sampler = alloc_model("MDLTextureSampler");
                    runtime::send(sampler, "setTexture:", &[texture]);
                    property_set_sampler(item, 0, sampler);
                    counted::release(sampler);
                }
            }
        } else if value_type == PROPERTY_TYPE_URL {
            let url = property_url(item, 0);
            if url != 0 {
                let texture = runtime::send(
                    runtime::send(runtime::class_named("MDLURLTexture"), "alloc", &[]),
                    "initWithURL:name:",
                    &[url, property_name(item, 0)],
                );
                let sampler = alloc_model("MDLTextureSampler");
                runtime::send(sampler, "setTexture:", &[texture]);
                property_set_sampler(item, 0, sampler);
                counted::release(sampler);
                counted::release(texture);
            }
        }
    }
}

pub(super) extern "C" fn material_fast_enum(
    this: Id,
    _: Sel,
    state: usize,
    stack_objects: usize,
    length: usize,
) -> usize {
    runtime::send(
        material_storage(this),
        "countByEnumeratingWithState:objects:count:",
        &[state, stack_objects, length],
    )
}

// ----- Material property graph -----

pub(super) extern "C" fn connection_init(this: Id, _: Sel, output: Id, input: Id) -> Id {
    property_set_object(this, "output", output);
    property_set_object(this, "input", input);
    this
}

pub(super) extern "C" fn connection_output(this: Id, _: Sel) -> Id {
    property_get(this, "output").unwrap_or(0) as Id
}

pub(super) extern "C" fn connection_input(this: Id, _: Sel) -> Id {
    property_get(this, "input").unwrap_or(0) as Id
}

pub(super) extern "C" fn node_init(this: Id, _: Sel, inputs: Id, outputs: Id, evaluation: usize) -> Id {
    property_set_object(this, "inputs", inputs);
    property_set_object(this, "outputs", outputs);
    node_set_evaluation_function(this, 0, evaluation);
    this
}

pub(super) extern "C" fn node_inputs(this: Id, _: Sel) -> Id {
    property_get(this, "inputs").unwrap_or(0) as Id
}

pub(super) extern "C" fn node_outputs(this: Id, _: Sel) -> Id {
    property_get(this, "outputs").unwrap_or(0) as Id
}

pub(super) extern "C" fn node_evaluation_function(this: Id, _: Sel) -> usize {
    NODES.read(this, |state| state.evaluation_block).unwrap_or(0)
}

pub(super) extern "C" fn node_set_evaluation_function(this: Id, _: Sel, block: usize) {
    let copied = if block != 0 {
        block_copy(block as *mut BlockHeader) as usize
    } else {
        0
    };
    NODES.with(this, |state| {
        if state.evaluation_block != 0 {
            block_release(state.evaluation_block as *mut BlockHeader);
        }
        state.evaluation_block = copied;
    });
}

pub(super) extern "C" fn graph_init(this: Id, _: Sel, nodes: Id, connections: Id) -> Id {
    property_set_object(this, "nodes", nodes);
    property_set_object(this, "connections", connections);
    this
}

pub(super) extern "C" fn graph_nodes(this: Id, _: Sel) -> Id {
    property_get(this, "nodes").unwrap_or(0) as Id
}

pub(super) extern "C" fn graph_connections(this: Id, _: Sel) -> Id {
    property_get(this, "connections").unwrap_or(0) as Id
}

pub(super) extern "C" fn graph_evaluate(this: Id, _: Sel) {
    let node_list = collections::array_items(graph_nodes(this, 0));
    let connection_list = collections::array_items(graph_connections(this, 0));
    for node in node_list {
        for &connection in &connection_list {
            let input_property = connection_input(connection, 0);
            let output_property = connection_output(connection, 0);
            if collections::array_items(node_inputs(node, 0)).contains(&input_property) {
                property_copy_from(input_property, 0, output_property);
            }
        }
        let block = node_evaluation_function(node, 0);
        if block != 0 {
            let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
            let call: extern "C" fn(usize, Id) = unsafe { std::mem::transmute(invoke) };
            call(block, node);
        }
        for &connection in &connection_list {
            let input_property = connection_input(connection, 0);
            let output_property = connection_output(connection, 0);
            if collections::array_items(node_outputs(node, 0)).contains(&output_property) {
                property_copy_from(input_property, 0, output_property);
            }
        }
    }
}
