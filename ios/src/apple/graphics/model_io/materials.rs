//! ModelIO materials, material properties, scattering functions, and property evaluation graphs.
//!
//! Used by `super::{mesh, formats, asset, register}` to attach shading parameters, textures, and procedural
//! property graphs to `MDLSubmesh` surfaces. Uses `super::{alloc_model, define_model_class, from_float2,
//! from_float3, from_float4, from_float4x4, to_float2, to_float3, to_float4, to_float4x4, Float4x4, PerObject}`,
//! `crate::apple::core_data`, `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: material property type constants and state, `register`, `MDLMaterialProperty`
//! handlers, scattering functions, `MDLMaterial`, and material property graph nodes/connections.

use std::arch::aarch64::{float32x2_t, float32x4_t};

use super::{
    alloc_model, define_model_class, from_float2, from_float3, from_float4, from_float4x4, to_float2, to_float3,
    to_float4, to_float4x4, Float4x4, PerObject,
};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::vector_groups::gives_vectors;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

mod properties;
use properties::*;
mod surfaces;
use surfaces::*;

pub(crate) const PROPERTY_TYPE_NONE: usize = 0;
pub(crate) const PROPERTY_TYPE_STRING: usize = 1;
pub(crate) const PROPERTY_TYPE_URL: usize = 2;
pub(crate) const PROPERTY_TYPE_TEXTURE: usize = 3;
pub(crate) const PROPERTY_TYPE_COLOR: usize = 4;
pub(crate) const PROPERTY_TYPE_FLOAT: usize = 5;
pub(crate) const PROPERTY_TYPE_FLOAT2: usize = 6;
pub(crate) const PROPERTY_TYPE_FLOAT3: usize = 7;
pub(crate) const PROPERTY_TYPE_FLOAT4: usize = 8;
pub(crate) const PROPERTY_TYPE_MATRIX44: usize = 9;

pub(crate) const SEMANTIC_BASE_COLOR: usize = 0;
pub(crate) const SEMANTIC_SUBSURFACE: usize = 1;
pub(crate) const SEMANTIC_METALLIC: usize = 2;
pub(crate) const SEMANTIC_SPECULAR: usize = 3;
pub(crate) const SEMANTIC_SPECULAR_TINT: usize = 5;
pub(crate) const SEMANTIC_ROUGHNESS: usize = 6;
pub(crate) const SEMANTIC_ANISOTROPIC: usize = 7;
pub(crate) const SEMANTIC_ANISOTROPIC_ROTATION: usize = 8;
pub(crate) const SEMANTIC_SHEEN: usize = 9;
pub(crate) const SEMANTIC_SHEEN_TINT: usize = 10;
pub(crate) const SEMANTIC_CLEARCOAT: usize = 11;
pub(crate) const SEMANTIC_CLEARCOAT_GLOSS: usize = 12;
pub(crate) const SEMANTIC_EMISSION: usize = 13;
pub(crate) const SEMANTIC_INTERFACE_IOR: usize = 16;
pub(crate) const SEMANTIC_MATERIAL_IOR: usize = 17;
pub(crate) const SEMANTIC_TANGENT_SPACE_NORMAL: usize = 19;
pub(crate) const SEMANTIC_AMBIENT_OCCLUSION: usize = 21;
pub(crate) const SEMANTIC_AMBIENT_OCCLUSION_SCALE: usize = 22;

#[derive(Clone)]
struct PropertyState {
    semantic: usize,
    value_type: usize,
    floats: [f32; 4],
    matrix: [[f32; 4]; 4],
}

impl Default for PropertyState {
    fn default() -> Self {
        Self {
            semantic: SEMANTIC_BASE_COLOR,
            value_type: PROPERTY_TYPE_NONE,
            floats: [0.0; 4],
            matrix: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }
}

#[derive(Default)]
struct NodeState {
    evaluation_block: usize,
}

static PROPERTIES: PerObject<PropertyState> = PerObject::new();
static NODES: PerObject<NodeState> = PerObject::new();

/// Registers all 7 ModelIO material, scattering, and material-property-graph classes.
pub(super) fn register() {
    let property = define_model_class("MDLMaterialProperty", "NSObject", &["MDLNamed", "NSCopying"]);
    methods(
        property,
        &[
            ("initWithName:semantic:", property_init as usize),
            ("initWithName:semantic:float:", property_init_float as usize),
            ("initWithName:semantic:float2:", property_init_float2 as usize),
            ("initWithName:semantic:float3:", property_init_float3 as usize),
            ("initWithName:semantic:float4:", property_init_float4 as usize),
            ("initWithName:semantic:matrix4x4:", property_init_matrix as usize),
            ("initWithName:semantic:URL:", property_init_url as usize),
            ("initWithName:semantic:string:", property_init_string as usize),
            ("initWithName:semantic:textureSampler:", property_init_sampler as usize),
            ("initWithName:semantic:color:", property_init_color as usize),
            ("setProperties:", property_copy_from as usize),
            ("semantic", property_semantic as usize),
            ("setSemantic:", property_set_semantic as usize),
            ("type", property_type as usize),
            ("setType:", property_set_type as usize),
            ("name", property_name as usize),
            ("setName:", property_set_name as usize),
            ("stringValue", property_string as usize),
            ("setStringValue:", property_set_string as usize),
            ("URLValue", property_url as usize),
            ("setURLValue:", property_set_url as usize),
            ("textureSamplerValue", property_sampler as usize),
            ("setTextureSamplerValue:", property_set_sampler as usize),
            ("color", property_color as usize),
            ("setColor:", property_set_color as usize),
            ("floatValue", property_float as usize),
            ("setFloatValue:", property_set_float as usize),
            ("float2Value", property_float2 as usize),
            ("setFloat2Value:", property_set_float2 as usize),
            ("float3Value", property_float3 as usize),
            ("setFloat3Value:", property_set_float3 as usize),
            ("float4Value", property_float4 as usize),
            ("setFloat4Value:", property_set_float4 as usize),
            ("matrix4x4", gives_vectors!(property_matrix)),
            ("setMatrix4x4:", property_set_matrix as usize),
            ("luminance", property_luminance as usize),
            ("setLuminance:", property_set_luminance as usize),
            ("copyWithZone:", property_copy as usize),
        ],
    );

    let scattering = define_model_class("MDLScatteringFunction", "NSObject", &["MDLNamed"]);
    methods(
        scattering,
        &[
            ("init", scattering_init as usize),
            ("name", scattering_name as usize),
            ("setName:", scattering_set_name as usize),
            ("baseColor", scatter_base_color as usize),
            ("emission", scatter_emission as usize),
            ("specular", scatter_specular as usize),
            ("materialIndexOfRefraction", scatter_material_ior as usize),
            ("interfaceIndexOfRefraction", scatter_interface_ior as usize),
            ("normal", scatter_normal as usize),
            ("ambientOcclusion", scatter_occlusion as usize),
            ("ambientOcclusionScale", scatter_occlusion_scale as usize),
        ],
    );

    let physical = define_model_class("MDLPhysicallyPlausibleScatteringFunction", "MDLScatteringFunction", &[]);
    methods(
        physical,
        &[
            ("init", physical_init as usize),
            ("version", physical_version as usize),
            ("subsurface", physical_subsurface as usize),
            ("metallic", physical_metallic as usize),
            ("specularAmount", physical_specular_amount as usize),
            ("specularTint", physical_specular_tint as usize),
            ("roughness", physical_roughness as usize),
            ("anisotropic", physical_anisotropic as usize),
            ("anisotropicRotation", physical_anisotropic_rotation as usize),
            ("sheen", physical_sheen as usize),
            ("sheenTint", physical_sheen_tint as usize),
            ("clearcoat", physical_clearcoat as usize),
            ("clearcoatGloss", physical_clearcoat_gloss as usize),
        ],
    );

    let material = define_model_class("MDLMaterial", "NSObject", &["MDLNamed", "NSFastEnumeration"]);
    methods(
        material,
        &[
            ("init", material_init as usize),
            ("initWithName:scatteringFunction:", material_init_with as usize),
            ("name", material_name as usize),
            ("setName:", material_set_name as usize),
            ("scatteringFunction", material_scattering as usize),
            ("baseMaterial", material_base as usize),
            ("setBaseMaterial:", material_set_base as usize),
            ("materialFace", material_face as usize),
            ("setMaterialFace:", material_set_face as usize),
            ("count", material_count as usize),
            ("setProperty:", material_set_property as usize),
            ("removeProperty:", material_remove_property as usize),
            ("removeAllProperties", material_remove_all as usize),
            ("propertyNamed:", material_property_named as usize),
            ("propertyWithSemantic:", material_property_semantic as usize),
            ("propertiesWithSemantic:", material_properties_semantic as usize),
            ("objectAtIndexedSubscript:", material_object_at as usize),
            ("objectForKeyedSubscript:", material_property_named as usize),
            ("resolveTexturesWithResolver:", material_resolve_textures as usize),
            ("loadTexturesUsingResolver:", material_resolve_textures as usize),
            (
                "countByEnumeratingWithState:objects:count:",
                material_fast_enum as usize,
            ),
        ],
    );

    let connection = define_model_class("MDLMaterialPropertyConnection", "NSObject", &["MDLNamed"]);
    methods(
        connection,
        &[
            ("initWithOutput:input:", connection_init as usize),
            ("name", connection_name as usize),
            ("setName:", connection_set_name as usize),
            ("output", connection_output as usize),
            ("input", connection_input as usize),
        ],
    );

    let node = define_model_class("MDLMaterialPropertyNode", "NSObject", &["MDLNamed"]);
    methods(
        node,
        &[
            ("initWithInputs:outputs:evaluationFunction:", node_init as usize),
            ("name", node_name as usize),
            ("setName:", node_set_name as usize),
            ("inputs", node_inputs as usize),
            ("outputs", node_outputs as usize),
            ("evaluationFunction", node_evaluation_function as usize),
            ("setEvaluationFunction:", node_set_evaluation_function as usize),
            ("n", node_evaluation_function as usize),
        ],
    );

    let graph = define_model_class("MDLMaterialPropertyGraph", "MDLMaterialPropertyNode", &[]);
    methods(
        graph,
        &[
            ("initWithNodes:connections:", graph_init as usize),
            ("nodes", graph_nodes as usize),
            ("connections", graph_connections as usize),
            ("evaluate", graph_evaluate as usize),
        ],
    );

    runtime::on_object_finished(|dead| {
        PROPERTIES.forget(dead);
        if let Some(state) = NODES.forget(dead) {
            if state.evaluation_block != 0 {
                block_release(state.evaluation_block as *mut BlockHeader);
            }
        }
    });
}

/// Helper to create a `+1` `MDLMaterialProperty` holding a `float3` value.
pub(crate) fn make_float3_property(name: &str, semantic: usize, values: [f32; 3]) -> Id {
    let property = alloc_model("MDLMaterialProperty");
    let text = string::make(name);
    property_init_float3(property, 0, text, semantic, to_float3(values));
    counted::release(text);
    property
}

/// Helper to create a `+1` `MDLMaterialProperty` holding a scalar float.
pub(crate) fn make_float_property(name: &str, semantic: usize, value: f32) -> Id {
    let property = alloc_model("MDLMaterialProperty");
    let text = string::make(name);
    property_init_float(property, 0, text, semantic, value);
    counted::release(text);
    property
}

/// Helper to create a `+1` `MDLMaterial` with a physically plausible scattering function.
pub(crate) fn make_material(name: &str) -> Id {
    let scattering = alloc_model("MDLPhysicallyPlausibleScatteringFunction");
    physical_init(scattering, 0);
    let material = alloc_model("MDLMaterial");
    let text = string::make(name);
    material_init_with(material, 0, text, scattering);
    counted::release(text);
    counted::release(scattering);
    material
}

// ----- MDLMaterialProperty -----

define_property!(property_name, property_set_name, "name", copy, 0);
define_property!(property_string, property_set_string_raw, "stringValue", copy, 0);
define_property!(property_url, property_set_url_raw, "URLValue", copy, 0);
define_property!(property_sampler, property_set_sampler_raw, "textureSamplerValue", id, 0);
define_property!(property_color, property_set_color_raw, "color", id, 0);

define_property!(scattering_name, scattering_set_name, "name", copy, 0);

define_property!(material_name, material_set_name, "name", copy, 0);
define_property!(material_base, material_set_base, "baseMaterial", id, 0);

define_property!(connection_name, connection_set_name, "name", copy, 0);
define_property!(node_name, node_set_name, "name", copy, 0);
