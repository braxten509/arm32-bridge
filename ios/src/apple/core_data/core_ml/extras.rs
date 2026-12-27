//! CoreML compute devices, plans, model structures, keys, update tasks, and collections.
//!
//! Used by `super::{mod, model}`. Uses `super::{model, ML_ERROR_DOMAIN}`,
//! `core_data::{collections, string}`, `services::extras`, `shared::{counted, described,
//! object, properties}`, `apple_objects::runtime`, and `apple_system::mach`.
//!
//! Main parts, in order: `CLASSES` table (devices, plans, structures, keys, tasks,
//! collections), `register`, `available_compute_devices`, key factories, and compute plan
//! loading.

use super::descriptions;
use super::ML_ERROR_DOMAIN;
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::described::Told::Failure;
use crate::apple::shared::described::{describe, Answer, Described, Kind, Told, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const COLLECTION_UNAVAILABLE: Told = Failure(
    ML_ERROR_DOMAIN,
    10,
    "CoreML CloudKit model collections are unavailable offline",
);

const CLASSES: &[Described] = &[
    Described {
        name: "MLCPUComputeDevice",
        ..BARE
    },
    Described {
        name: "MLGPUComputeDevice",
        properties: &[("metalDevice", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "MLNeuralEngineComputeDevice",
        properties: &[("totalCoreCount", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "MLComputePlanCost",
        properties: &[("weight", Kind::Real(1.0))],
        ..BARE
    },
    Described {
        name: "MLComputePlanDeviceUsage",
        properties: &[
            ("supportedComputeDevices", Kind::Strong),
            ("preferredComputeDevice", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "MLComputePlan",
        properties: &[("modelStructure", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "MLModelStructure",
        properties: &[
            ("neuralNetwork", Kind::Strong),
            ("program", Kind::Strong),
            ("pipeline", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "MLModelStructureNeuralNetwork",
        properties: &[("layers", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "MLModelStructureNeuralNetworkLayer",
        properties: &[
            ("name", Kind::Text("")),
            ("type", Kind::Text("")),
            ("inputNames", Kind::Strong),
            ("outputNames", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "MLModelStructurePipeline",
        properties: &[("subModelNames", Kind::Strong), ("subModels", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "MLModelStructureProgram",
        properties: &[("functions", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "MLModelStructureProgramFunction",
        properties: &[("inputs", Kind::Strong), ("block", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "MLModelStructureProgramBlock",
        properties: &[
            ("inputs", Kind::Strong),
            ("outputNames", Kind::Strong),
            ("operations", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "MLModelStructureProgramOperation",
        properties: &[
            ("operatorName", Kind::Text("")),
            ("inputs", Kind::Strong),
            ("outputs", Kind::Strong),
            ("blocks", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "MLModelStructureProgramArgument",
        properties: &[("bindings", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "MLModelStructureProgramBinding",
        properties: &[("name", Kind::Text("")), ("value", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "MLModelStructureProgramNamedValueType",
        properties: &[("name", Kind::Text("")), ("type", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "MLModelStructureProgramValue",
        ..BARE
    },
    Described {
        name: "MLModelStructureProgramValueType",
        ..BARE
    },
    Described {
        name: "MLKey",
        properties: &[("name", Kind::Text("")), ("scope", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "MLParameterKey",
        parent: "MLKey",
        ..BARE
    },
    Described {
        name: "MLMetricKey",
        parent: "MLKey",
        ..BARE
    },
    Described {
        name: "MLParameterDescription",
        properties: &[
            ("key", Kind::Strong),
            ("defaultValue", Kind::Strong),
            ("numericConstraint", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "MLTask",
        properties: &[
            ("taskIdentifier", Kind::Text("")),
            ("state", Kind::Whole(4)),
            ("error", Kind::Strong),
        ],
        of_object: &[("resume", Answer::Set("state", 2)), ("cancel", Answer::Set("state", 3))],
        ..BARE
    },
    Described {
        name: "MLUpdateContext",
        properties: &[
            ("task", Kind::Strong),
            ("model", Kind::Strong),
            ("event", Kind::Whole(0)),
            ("metrics", Kind::Strong),
            ("parameters", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "MLUpdateProgressHandlers",
        properties: &[("events", Kind::Whole(0))],
        of_object: &[(
            "initForEvents:progressHandler:completionHandler:",
            Answer::Fill(&["events"]),
        )],
        ..BARE
    },
    Described {
        name: "MLUpdateTask",
        parent: "MLTask",
        of_class: &[
            (
                "updateTaskForModelAtURL:trainingData:completionHandler:error:",
                Answer::Fails(3, ML_ERROR_DOMAIN, 8, "On-device model training is unavailable"),
            ),
            (
                "updateTaskForModelAtURL:trainingData:configuration:completionHandler:error:",
                Answer::Fails(4, ML_ERROR_DOMAIN, 8, "On-device model training is unavailable"),
            ),
            (
                "updateTaskForModelAtURL:trainingData:progressHandlers:error:",
                Answer::Fails(3, ML_ERROR_DOMAIN, 8, "On-device model training is unavailable"),
            ),
            (
                "updateTaskForModelAtURL:trainingData:configuration:progressHandlers:error:",
                Answer::Fails(4, ML_ERROR_DOMAIN, 8, "On-device model training is unavailable"),
            ),
        ],
        of_object: &[("resumeWithParameters:", Answer::Nothing)],
        ..BARE
    },
    Described {
        name: "MLModelCollectionEntry",
        properties: &[("modelIdentifier", Kind::Text("")), ("modelURL", Kind::Copied)],
        of_object: &[("isEqualToModelCollectionEntry:", Answer::Whole(0))],
        ..BARE
    },
    Described {
        name: "MLModelCollection",
        properties: &[
            ("identifier", Kind::Text("")),
            ("entries", Kind::Strong),
            ("deploymentID", Kind::Text("")),
        ],
        of_class: &[
            (
                "beginAccessingModelCollectionWithIdentifier:completionHandler:",
                Answer::Tell(1, &[Told::Whole(0), COLLECTION_UNAVAILABLE]),
            ),
            (
                "endAccessingModelCollectionWithIdentifier:completionHandler:",
                Answer::Tell(1, &[Told::Whole(1), Told::Whole(0)]),
            ),
        ],
        ..BARE
    },
];

/// Registers CoreML devices, plans, structures, keys, update tasks, and collections.
pub(super) fn register() {
    describe(CLASSES);
    wire_keys();
    wire_plans_and_structure();
}

pub(super) fn available_compute_devices() -> Id {
    let cpu = counted::autorelease(runtime::alloc_instance(runtime::class_named("MLCPUComputeDevice")));
    counted::autorelease(collections::array_from(&[cpu]))
}

fn wire_keys() {
    let param = runtime::class_named("MLParameterKey");
    class_methods(
        param,
        &[
            ("learningRate", key_learning_rate as usize),
            ("momentum", key_momentum as usize),
            ("miniBatchSize", key_mini_batch_size as usize),
            ("beta1", key_beta1 as usize),
            ("beta2", key_beta2 as usize),
            ("eps", key_eps as usize),
            ("epochs", key_epochs as usize),
            ("shuffle", key_shuffle as usize),
            ("seed", key_seed as usize),
            ("numberOfNeighbors", key_neighbors as usize),
            ("linkedModelFileName", key_linked_name as usize),
            ("linkedModelSearchPath", key_linked_path as usize),
            ("weights", key_weights as usize),
            ("biases", key_biases as usize),
        ],
    );
    methods(param, &[("scopedTo:", key_scoped_to as usize)]);

    let metric = runtime::class_named("MLMetricKey");
    class_methods(
        metric,
        &[
            ("lossValue", metric_loss as usize),
            ("epochIndex", metric_epoch as usize),
            ("miniBatchIndex", metric_mini_batch as usize),
        ],
    );
}

fn wire_plans_and_structure() {
    let structure = runtime::class_named("MLModelStructure");
    class_methods(
        structure,
        &[
            ("loadContentsOfURL:completionHandler:", structure_load_url as usize),
            ("loadModelAsset:completionHandler:", structure_load_asset as usize),
        ],
    );

    let plan = runtime::class_named("MLComputePlan");
    class_methods(
        plan,
        &[
            (
                "loadContentsOfURL:configuration:completionHandler:",
                plan_load_url as usize,
            ),
            (
                "loadModelAsset:configuration:completionHandler:",
                plan_load_asset as usize,
            ),
        ],
    );
    methods(
        plan,
        &[
            ("computeDeviceUsageForNeuralNetworkLayer:", plan_device_usage as usize),
            ("computeDeviceUsageForMLProgramOperation:", plan_device_usage as usize),
            ("estimatedCostOfMLProgramOperation:", plan_estimated_cost as usize),
        ],
    );
}

fn make_key(class: Class, name: &str) -> Id {
    let key = counted::autorelease(runtime::alloc_instance(class));
    property_set_object(key, "name", counted::autorelease(string::make(name)));
    key
}

extern "C" fn key_learning_rate(class: Class, _: Sel) -> Id {
    make_key(class, "learningRate")
}
extern "C" fn key_momentum(class: Class, _: Sel) -> Id {
    make_key(class, "momentum")
}
extern "C" fn key_mini_batch_size(class: Class, _: Sel) -> Id {
    make_key(class, "miniBatchSize")
}
extern "C" fn key_beta1(class: Class, _: Sel) -> Id {
    make_key(class, "beta1")
}
extern "C" fn key_beta2(class: Class, _: Sel) -> Id {
    make_key(class, "beta2")
}
extern "C" fn key_eps(class: Class, _: Sel) -> Id {
    make_key(class, "eps")
}
extern "C" fn key_epochs(class: Class, _: Sel) -> Id {
    make_key(class, "epochs")
}
extern "C" fn key_shuffle(class: Class, _: Sel) -> Id {
    make_key(class, "shuffle")
}
extern "C" fn key_seed(class: Class, _: Sel) -> Id {
    make_key(class, "seed")
}
extern "C" fn key_neighbors(class: Class, _: Sel) -> Id {
    make_key(class, "numberOfNeighbors")
}
extern "C" fn key_linked_name(class: Class, _: Sel) -> Id {
    make_key(class, "linkedModelFileName")
}
extern "C" fn key_linked_path(class: Class, _: Sel) -> Id {
    make_key(class, "linkedModelSearchPath")
}
extern "C" fn key_weights(class: Class, _: Sel) -> Id {
    make_key(class, "weights")
}
extern "C" fn key_biases(class: Class, _: Sel) -> Id {
    make_key(class, "biases")
}

extern "C" fn key_scoped_to(this: Id, _: Sel, scope: Id) -> Id {
    let copy = counted::autorelease(runtime::alloc_instance(runtime::class_named("MLParameterKey")));
    let name = property_get(this, "name").unwrap_or(0) as Id;
    property_set_object(copy, "name", name);
    property_set_object(copy, "scope", scope);
    copy
}

extern "C" fn metric_loss(class: Class, _: Sel) -> Id {
    make_key(class, "lossValue")
}
extern "C" fn metric_epoch(class: Class, _: Sel) -> Id {
    make_key(class, "epochIndex")
}
extern "C" fn metric_mini_batch(class: Class, _: Sel) -> Id {
    make_key(class, "miniBatchIndex")
}

extern "C" fn structure_load_url(_: Class, _: Sel, url: Id, completion: usize) {
    if completion == 0 {
        return;
    }
    let copied = block_copy(completion as *mut BlockHeader) as usize;
    if copied == 0 {
        return;
    }
    let kept_url = if url != 0 { counted::retain(url) } else { 0 };
    done_blocks::run(0, move || {
        let invoke = unsafe { (*(copied as *const BlockHeader)).invoke };
        if invoke != 0 {
            let block: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke) };
            match descriptions::structure_for_url(kept_url) {
                Ok(structure) => block(copied, structure, 0),
                Err(reason) => {
                    let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 3, &reason));
                    block(copied, 0, error);
                }
            }
        }
        if kept_url != 0 {
            counted::release(kept_url);
        }
        block_release(copied as *mut BlockHeader);
    });
}

extern "C" fn structure_load_asset(class: Class, _: Sel, asset: Id, completion: usize) {
    let url = if asset != 0 {
        property_get(asset, "url").unwrap_or(0) as Id
    } else {
        0
    };
    structure_load_url(class, 0, url, completion);
}

extern "C" fn plan_load_url(_: Class, _: Sel, url: Id, _configuration: Id, completion: usize) {
    if completion == 0 {
        return;
    }
    let copied = block_copy(completion as *mut BlockHeader) as usize;
    if copied == 0 {
        return;
    }
    let kept_url = if url != 0 { counted::retain(url) } else { 0 };
    done_blocks::run(0, move || {
        let invoke = unsafe { (*(copied as *const BlockHeader)).invoke };
        if invoke != 0 {
            let block: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke) };
            match descriptions::structure_for_url(kept_url) {
                Ok(structure) => {
                    let plan = counted::autorelease(runtime::alloc_instance(runtime::class_named("MLComputePlan")));
                    property_set_object(plan, "modelStructure", structure);
                    block(copied, plan, 0);
                }
                Err(reason) => {
                    let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 3, &reason));
                    block(copied, 0, error);
                }
            }
        }
        if kept_url != 0 {
            counted::release(kept_url);
        }
        block_release(copied as *mut BlockHeader);
    });
}

extern "C" fn plan_load_asset(class: Class, _: Sel, asset: Id, configuration: Id, completion: usize) {
    let url = if asset != 0 {
        property_get(asset, "url").unwrap_or(0) as Id
    } else {
        0
    };
    plan_load_url(class, 0, url, configuration, completion);
}

extern "C" fn plan_device_usage(_: Id, _: Sel, _item: Id) -> Id {
    let devices = available_compute_devices();
    let cpu = collections::array_items(devices).first().copied().unwrap_or(0);
    let usage = counted::autorelease(runtime::alloc_instance(runtime::class_named(
        "MLComputePlanDeviceUsage",
    )));
    property_set_object(usage, "supportedComputeDevices", devices);
    property_set_object(usage, "preferredComputeDevice", cpu);
    usage
}

extern "C" fn plan_estimated_cost(_: Id, _: Sel, _operation: Id) -> Id {
    counted::autorelease(runtime::alloc_instance(runtime::class_named("MLComputePlanCost")))
}
