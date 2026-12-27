//! Remaining SceneKit properties, ModelIO bridges, SIMD hit-test getters, and JS export.
//!
//! Used by `super::register`. Adds missing properties and methods across `SCNCamera`, `SCNFloor`,
//! `SCNGeometry*`, `SCNHitTestResult`, `SCNLight`, `SCNMaterial*`, `SCNParticleSystem`,
//! `SCNProgram`, `SCNRenderer`, `MDL*` bridge factories, and `SCNExportJavaScriptModule`.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted,
//! described, object, properties}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: `EXTENSIONS` table, `register`, custom bridge/SIMD/program methods, and
//! `SCNExportJavaScriptModule`.

use crate::apple::core_data::string::Range;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{EmptyList, Make, Nothing, Real as RealAnswer, Shared};
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Single, Strong, Whole};
use crate::apple::shared::described::{extend, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VectorThree {
    x: f32,
    y: f32,
    z: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MatrixFour {
    columns: [[f32; 4]; 4],
}

const EXTENSIONS: &[Described] = &[
    Described {
        name: "SCNAnimation",
        of_class: &[
            ("animationNamed:", Shared),
            ("animationWithContentsOfURL:", Shared),
        ],
        ..BARE
    },
    Described {
        name: "SCNCamera",
        properties: &[
            ("bloomIterationCount", Whole(1)),
            ("bloomIterationSpread", Real(0.0)),
            ("exposureAdaptationBrighteningSpeedFactor", Real(0.4)),
            ("exposureAdaptationDarkeningSpeedFactor", Real(0.6)),
            ("focalBlurRadius", Real(0.0)),
            ("focalBlurSampleCount", Whole(0)),
            ("focalDistance", Real(2.5)),
            ("focalSize", Real(0.0)),
            ("grainIntensity", Real(0.0)),
            ("grainIsColored", Flag(false)),
            ("grainScale", Real(1.0)),
            ("whiteBalanceTemperature", Real(6500.0)),
            ("whiteBalanceTint", Real(0.0)),
        ],
        of_class: &[("cameraWithMDLCamera:", Make(&[]))],
        ..BARE
    },
    Described {
        name: "SCNFloor",
        properties: &[
            ("reflectionCategoryBitMask", Whole(-1)),
            ("reflectionFalloffEnd", Real(0.0)),
            ("reflectionFalloffStart", Real(0.0)),
            ("reflectionResolutionScaleFactor", Real(1.0)),
        ],
        ..BARE
    },
    Described {
        name: "SCNGeometry",
        properties: &[
            ("geometrySourceChannels", Copied),
            ("wantsAdaptiveSubdivision", Flag(true)),
        ],
        of_class: &[
            ("geometryWithMDLMesh:", Make(&[])),
            ("geometryWithSources:elements:sourceChannels:", Make(&[])),
        ],
        ..BARE
    },
    Described {
        name: "SCNGeometryElement",
        properties: &[
            ("interleavedIndicesChannels", Flag(false)),
            ("maximumPointScreenSpaceRadius", Real(1.0)),
            ("minimumPointScreenSpaceRadius", Real(1.0)),
        ],
        of_class: &[
            ("geometryElementWithMDLSubmesh:", Make(&[])),
            (
                "geometryElementWithBuffer:primitiveType:primitiveCount:bytesPerIndex:",
                Make(&[]),
            ),
            (
                "geometryElementWithBuffer:primitiveType:primitiveCount:indicesChannelCount:interleavedIndicesChannels:bytesPerIndex:",
                Make(&[]),
            ),
            (
                "geometryElementWithData:primitiveType:primitiveCount:indicesChannelCount:interleavedIndicesChannels:bytesPerIndex:",
                Make(&[]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "SCNGeometrySource",
        of_class: &[(
            "geometrySourceWithBuffer:vertexFormat:semantic:vertexCount:dataOffset:dataStride:",
            Make(&[]),
        )],
        ..BARE
    },
    Described {
        name: "SCNGeometryTessellator",
        properties: &[("screenSpace", Flag(false))],
        ..BARE
    },
    Described {
        name: "SCNLight",
        properties: &[
            ("areaType", Whole(1)),
            ("areaPolygonVertices", Copied),
            ("drawsArea", Flag(true)),
            ("parallaxCorrectionEnabled", Flag(false)),
            ("probeEnvironment", Strong),
            ("probeType", Whole(0)),
            ("probeUpdateType", Whole(0)),
            ("sphericalHarmonicsCoefficients", Copied),
        ],
        of_class: &[("lightWithMDLLight:", Make(&[]))],
        ..BARE
    },
    Described {
        name: "SCNMaterial",
        of_class: &[("materialWithMDLMaterial:", Make(&[]))],
        ..BARE
    },
    Described {
        name: "SCNMaterialProperty",
        of_class: &[
            ("precomputedLightingEnvironmentContentsWithData:error:", Nothing),
            ("precomputedLightingEnvironmentContentsWithURL:error:", Nothing),
            ("precomputedLightingEnvironmentDataForContents:device:error:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "SCNNode",
        of_class: &[("nodeWithMDLObject:", Make(&[]))],
        ..BARE
    },
    Described {
        name: "SCNParticleSystem",
        properties: &[
            ("blackPassEnabled", Flag(false)),
            ("lightingEnabled", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "SCNPhysicsField",
        of_class: &[("customFieldWithEvaluationBlock:", Make(&[]))],
        ..BARE
    },
    Described {
        name: "SCNRenderer",
        of_object: &[
            ("nextFrameTime", RealAnswer(f64::INFINITY)),
            ("updateProbes:atTime:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "SCNScene",
        of_class: &[("sceneWithMDLAsset:", Make(&[]))],
        ..BARE
    },
    Described {
        name: "SCNSceneSource",
        of_object: &[("entriesPassingTest:", EmptyList)],
        ..BARE
    },
];

/// Registers missing SceneKit methods, ModelIO bridges, and `SCNExportJavaScriptModule`.
pub(super) fn register(registry: &mut Registry) {
    extend(EXTENSIONS);
    register_simd_and_program_methods();
    register_model_io_bridges();
    registry.function("SCNExportJavaScriptModule", export_javascript_module as usize);
}

fn register_simd_and_program_methods() {
    let element = runtime::class_named("SCNGeometryElement");
    if element != 0 {
        methods(
            element,
            &[
                ("hasInterleavedIndicesChannels", element_has_interleaved as usize),
                ("primitiveRange", element_primitive_range as usize),
                ("setPrimitiveRange:", element_set_primitive_range as usize),
            ],
        );
    }

    let hit = runtime::class_named("SCNHitTestResult");
    if hit != 0 {
        methods(
            hit,
            &[
                ("boneNode", hit_bone_node as usize),
                ("simdLocalCoordinates", hit_zero_vector as usize),
                ("simdWorldCoordinates", hit_zero_vector as usize),
                ("simdLocalNormal", hit_zero_vector as usize),
                ("simdWorldNormal", hit_zero_vector as usize),
                ("simdModelTransform", hit_identity_matrix as usize),
            ],
        );
    }

    let light = runtime::class_named("SCNLight");
    if light != 0 {
        methods(
            light,
            &[
                ("areaExtents", light_vector_zero as usize),
                ("setAreaExtents:", light_set_vector as usize),
                ("probeExtents", light_vector_zero as usize),
                ("setProbeExtents:", light_set_vector as usize),
                ("probeOffset", light_vector_zero as usize),
                ("setProbeOffset:", light_set_vector as usize),
                ("parallaxCenterOffset", light_vector_zero as usize),
                ("setParallaxCenterOffset:", light_set_vector as usize),
                ("parallaxExtentsFactor", light_vector_zero as usize),
                ("setParallaxExtentsFactor:", light_set_vector as usize),
            ],
        );
    }

    let particle = runtime::class_named("SCNParticleSystem");
    if particle != 0 {
        methods(
            particle,
            &[
                ("orientationDirection", light_vector_zero as usize),
                ("setOrientationDirection:", light_set_vector as usize),
            ],
        );
    }

    let program = runtime::class_named("SCNProgram");
    if program != 0 {
        methods(
            program,
            &[
                (
                    "handleBindingOfBufferNamed:frequency:usingBlock:",
                    program_handle_binding as usize,
                ),
                ("setSemantic:forSymbol:options:", program_set_semantic as usize),
                ("semanticForSymbol:", program_semantic_for_symbol as usize),
            ],
        );
    }
}

fn register_model_io_bridges() {
    for &(class_name, selectors) in &[
        (
            "MDLAsset",
            &["assetWithSCNScene:", "assetWithSCNScene:bufferAllocator:"][..],
        ),
        ("MDLCamera", &["cameraWithSCNCamera:"][..]),
        ("MDLLight", &["lightWithSCNLight:"][..]),
        ("MDLMaterial", &["materialWithSCNMaterial:"][..]),
        (
            "MDLMesh",
            &["meshWithSCNGeometry:", "meshWithSCNGeometry:bufferAllocator:"][..],
        ),
        (
            "MDLObject",
            &["objectWithSCNNode:", "objectWithSCNNode:bufferAllocator:"][..],
        ),
        (
            "MDLSubmesh",
            &[
                "submeshWithSCNGeometryElement:",
                "submeshWithSCNGeometryElement:bufferAllocator:",
            ][..],
        ),
    ] {
        let class = runtime::class_named(class_name);
        if class != 0 {
            let pairs: Vec<(&str, usize)> = selectors
                .iter()
                .map(|&selector| (selector, make_empty_instance as usize))
                .collect();
            class_methods(class, &pairs);
        }
    }
}

extern "C" fn make_empty_instance(class: Class, _: Sel) -> Id {
    let _ = (Single(0.0), collections::array_from);
    counted::autorelease(runtime::send(runtime::alloc_instance(class), "init", &[]))
}

extern "C" fn element_has_interleaved(this: Id, _: Sel) -> bool {
    property_get(this, "interleavedIndicesChannels").unwrap_or(0) != 0
}

extern "C" fn element_primitive_range(this: Id, _: Sel) -> Range {
    let location = property_get(this, "scnPrimRangeLoc").unwrap_or(0) as usize;
    let length = property_get(this, "scnPrimRangeLen").unwrap_or(0) as usize;
    Range { location, length }
}

extern "C" fn element_set_primitive_range(this: Id, _: Sel, range: Range) {
    property_set(this, "scnPrimRangeLoc", range.location as u64);
    property_set(this, "scnPrimRangeLen", range.length as u64);
}

extern "C" fn hit_bone_node(this: Id, _: Sel) -> Id {
    property_get(this, "scnHitBoneNode").unwrap_or(0) as Id
}

extern "C" fn hit_zero_vector(_this: Id, _: Sel) -> VectorThree {
    VectorThree::default()
}

extern "C" fn hit_identity_matrix(_this: Id, _: Sel) -> MatrixFour {
    MatrixFour {
        columns: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    }
}

extern "C" fn light_vector_zero(_this: Id, _: Sel) -> VectorThree {
    VectorThree::default()
}

extern "C" fn light_set_vector(_this: Id, _: Sel, _vector: VectorThree) {}

extern "C" fn program_handle_binding(_this: Id, _: Sel, _name: Id, _frequency: isize, _block: usize) {}

extern "C" fn program_set_semantic(this: Id, _: Sel, semantic: Id, symbol: Id, _options: Id) {
    let stored = property_get(this, "scnProgramSemantics").unwrap_or(0) as Id;
    let dictionary = if stored != 0 {
        stored
    } else {
        let mutable = runtime::send(collections::dictionary_from(&[]), "mutableCopy", &[]);
        property_set_object(this, "scnProgramSemantics", mutable);
        counted::release(mutable);
        property_get(this, "scnProgramSemantics").unwrap_or(0) as Id
    };
    if symbol != 0 {
        if semantic != 0 {
            runtime::send(dictionary, "setObject:forKey:", &[semantic, symbol]);
        } else {
            runtime::send(dictionary, "removeObjectForKey:", &[symbol]);
        }
    }
}

extern "C" fn program_semantic_for_symbol(this: Id, _: Sel, symbol: Id) -> Id {
    let stored = property_get(this, "scnProgramSemantics").unwrap_or(0) as Id;
    if stored != 0 && symbol != 0 {
        runtime::send(stored, "objectForKey:", &[symbol])
    } else {
        0
    }
}

extern "C" fn export_javascript_module(context: Id) {
    if context != 0 && runtime::responds(context, "setObject:forKeyedSubscript:") {
        let empty = collections::dictionary_from(&[]);
        runtime::send(
            context,
            "setObject:forKeyedSubscript:",
            &[empty, string::hand_out("SCN")],
        );
    }
}
