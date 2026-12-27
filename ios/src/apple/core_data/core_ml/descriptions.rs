//! CoreML model descriptions, feature/shape constraints, and neural network structure builder.
//!
//! Used by `super::{model, extras}`. Uses `super::engine`, `core_data::{collections, string}`,
//! `shared::{counted, described, object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `IndexRange` ABI struct, `CLASSES` table, `register`,
//! `build_description`, and `structure_for_url`.

use super::engine::{self, CompiledModel};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct IndexRange {
    location: usize,
    length: usize,
}

const CLASSES: &[Described] = &[
    Described {
        name: "MLOptimizationHints",
        properties: &[
            ("reshapeFrequency", Kind::Whole(0)),
            ("specializationStrategy", Kind::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MLModelConfiguration",
        properties: &[
            ("computeUnits", Kind::Whole(2)),
            ("allowLowPrecisionAccumulationOnGPU", Kind::Flag(false)),
            ("preferredMetalDevice", Kind::Strong),
            ("modelDisplayName", Kind::Copied),
            ("functionName", Kind::Copied),
            ("parameters", Kind::Copied),
            ("optimizationHints", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "MLPredictionOptions",
        properties: &[("usesCPUOnly", Kind::Flag(false)), ("outputBackings", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "MLImageSize",
        properties: &[("pixelsWide", Kind::Whole(0)), ("pixelsHigh", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "MLImageSizeConstraint",
        properties: &[("type", Kind::Whole(0)), ("enumeratedImageSizes", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "MLImageConstraint",
        properties: &[
            ("pixelsHigh", Kind::Whole(0)),
            ("pixelsWide", Kind::Whole(0)),
            ("pixelFormatType", Kind::Whole(0x42475241)),
            ("sizeConstraint", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "MLMultiArrayShapeConstraint",
        properties: &[
            ("type", Kind::Whole(1)),
            ("enumeratedShapes", Kind::Strong),
            ("sizeRangeForDimension", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "MLMultiArrayConstraint",
        properties: &[
            ("shape", Kind::Strong),
            ("dataType", Kind::Whole(0x10020)),
            ("shapeConstraint", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "MLDictionaryConstraint",
        properties: &[("keyType", Kind::Whole(3))],
        ..BARE
    },
    Described {
        name: "MLSequenceConstraint",
        properties: &[("valueDescription", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "MLStateConstraint",
        properties: &[("bufferShape", Kind::Strong), ("dataType", Kind::Whole(0x10020))],
        ..BARE
    },
    Described {
        name: "MLNumericConstraint",
        properties: &[
            ("minNumber", Kind::Strong),
            ("maxNumber", Kind::Strong),
            ("enumeratedNumbers", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "MLFeatureDescription",
        properties: &[
            ("name", Kind::Text("")),
            ("type", Kind::Whole(0)),
            ("isOptional", Kind::Flag(false)),
            ("multiArrayConstraint", Kind::Strong),
            ("imageConstraint", Kind::Strong),
            ("dictionaryConstraint", Kind::Strong),
            ("sequenceConstraint", Kind::Strong),
            ("stateConstraint", Kind::Strong),
        ],
        of_object: &[("isAllowedValue:", Answer::Whole(1))],
        ..BARE
    },
    Described {
        name: "MLModelDescription",
        properties: &[
            ("inputDescriptionsByName", Kind::Strong),
            ("outputDescriptionsByName", Kind::Strong),
            ("predictedFeatureName", Kind::Copied),
            ("predictedProbabilitiesName", Kind::Copied),
            ("metadata", Kind::Strong),
            ("classLabels", Kind::Strong),
            ("isUpdatable", Kind::Flag(false)),
            ("trainingInputDescriptionsByName", Kind::Strong),
            ("parameterDescriptionsByKey", Kind::Strong),
            ("stateDescriptionsByName", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "MLModelAsset",
        properties: &[("url", Kind::Copied), ("specData", Kind::Strong)],
        ..BARE
    },
];

/// Registers CoreML model description, configuration, and constraint classes.
pub(super) fn register() {
    describe(CLASSES);
    let image_size = runtime::class_named("MLImageSizeConstraint");
    methods(
        image_size,
        &[
            ("pixelsWideRange", zero_range as usize),
            ("pixelsHighRange", zero_range as usize),
        ],
    );
    let sequence = runtime::class_named("MLSequenceConstraint");
    methods(sequence, &[("countRange", zero_range as usize)]);
}

extern "C" fn zero_range(_: Id, _: Sel) -> IndexRange {
    IndexRange { location: 0, length: 0 }
}

pub(super) fn build_description(compiled: &CompiledModel) -> Id {
    let description = counted::autorelease(runtime::alloc_instance(runtime::class_named("MLModelDescription")));
    let build_map = |schemas: &[engine::FeatureSchema]| -> Id {
        let entries: Vec<(Id, Id)> = schemas
            .iter()
            .map(|schema| {
                let feature =
                    counted::autorelease(runtime::alloc_instance(runtime::class_named("MLFeatureDescription")));
                let name = counted::autorelease(string::make(&schema.name));
                property_set_object(feature, "name", name);
                property_set(feature, "type", schema.kind as u64);
                (name, feature)
            })
            .collect();
        counted::autorelease(collections::dictionary_from(&entries))
    };
    property_set_object(description, "inputDescriptionsByName", build_map(&compiled.inputs));
    property_set_object(description, "outputDescriptionsByName", build_map(&compiled.outputs));
    if !compiled.predicted_feature_name.is_empty() {
        property_set_object(
            description,
            "predictedFeatureName",
            counted::autorelease(string::make(&compiled.predicted_feature_name)),
        );
    }
    if !compiled.predicted_probabilities_name.is_empty() {
        property_set_object(
            description,
            "predictedProbabilitiesName",
            counted::autorelease(string::make(&compiled.predicted_probabilities_name)),
        );
    }
    let meta_pairs: Vec<(Id, Id)> = compiled
        .metadata
        .iter()
        .map(|(key, value)| {
            (
                counted::autorelease(string::make(key)),
                counted::autorelease(string::make(value)),
            )
        })
        .collect();
    property_set_object(
        description,
        "metadata",
        counted::autorelease(collections::dictionary_from(&meta_pairs)),
    );
    let label_objects: Vec<Id> = compiled
        .class_labels
        .iter()
        .map(|label| counted::autorelease(string::make(label)))
        .collect();
    property_set_object(
        description,
        "classLabels",
        counted::autorelease(collections::array_from(&label_objects)),
    );
    property_set_object(
        description,
        "trainingInputDescriptionsByName",
        counted::autorelease(collections::dictionary_from(&[])),
    );
    property_set_object(
        description,
        "parameterDescriptionsByKey",
        counted::autorelease(collections::dictionary_from(&[])),
    );
    property_set_object(
        description,
        "stateDescriptionsByName",
        counted::autorelease(collections::dictionary_from(&[])),
    );
    description
}

pub(super) fn structure_for_url(url: Id) -> Result<Id, String> {
    let Some(path) = super::model::url_to_path(url) else {
        return Err("Model URL is nil".to_string());
    };
    let compiled = engine::load_model(&path)?;
    let structure = counted::autorelease(runtime::alloc_instance(runtime::class_named("MLModelStructure")));
    if let engine::ModelBackend::NeuralNetwork(layers) = compiled.backend {
        let layer_objects: Vec<Id> = layers
            .iter()
            .map(|layer| {
                let item = counted::autorelease(runtime::alloc_instance(runtime::class_named(
                    "MLModelStructureNeuralNetworkLayer",
                )));
                property_set_object(item, "name", counted::autorelease(string::make(&layer.name)));
                property_set_object(item, "type", counted::autorelease(string::make(&layer.layer_type)));
                let in_names: Vec<Id> = layer
                    .inputs
                    .iter()
                    .map(|name| counted::autorelease(string::make(name)))
                    .collect();
                let out_names: Vec<Id> = layer
                    .outputs
                    .iter()
                    .map(|name| counted::autorelease(string::make(name)))
                    .collect();
                property_set_object(
                    item,
                    "inputNames",
                    counted::autorelease(collections::array_from(&in_names)),
                );
                property_set_object(
                    item,
                    "outputNames",
                    counted::autorelease(collections::array_from(&out_names)),
                );
                item
            })
            .collect();
        let network = counted::autorelease(runtime::alloc_instance(runtime::class_named(
            "MLModelStructureNeuralNetwork",
        )));
        property_set_object(
            network,
            "layers",
            counted::autorelease(collections::array_from(&layer_objects)),
        );
        property_set_object(structure, "neuralNetwork", network);
    }
    Ok(structure)
}
