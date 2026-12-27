//! CoreML `MLModel` and `MLModelAsset` loading, compilation, and prediction handlers.
//!
//! Used by `super::register` and `super::descriptions`. Uses `super::{descriptions, engine,
//! extras, ML_ERROR_DOMAIN}`, `core_data::{collections, data, string}`, `services::extras`,
//! `shared::{counted, object, properties, type_ids}`, `apple_objects::runtime`, and `apple_system`.
//!
//! Main parts, in order: model store, `register`, `MLModel` handlers, and `MLModelAsset` handlers.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use super::descriptions::build_description;
use super::engine::{self, CompiledModel};
use super::extras as ml_extras;
use super::ML_ERROR_DOMAIN;
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

static NEXT_COMPILED_DIRECTORY: AtomicU64 = AtomicU64::new(1);

fn model_store() -> &'static Mutex<HashMap<Id, CompiledModel>> {
    static STORE: OnceLock<Mutex<HashMap<Id, CompiledModel>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `MLModel`, `MLModelAsset`, and description/constraint classes.
pub(super) fn register() {
    super::descriptions::register();
    register_ml_model();
    wire_model_asset();
}

fn register_ml_model() {
    let class = define_class("MLModel", "NSObject", 8);
    class_methods(
        class,
        &[
            ("availableComputeDevices", model_available_devices as usize),
            ("modelWithContentsOfURL:error:", model_with_url as usize),
            (
                "modelWithContentsOfURL:configuration:error:",
                model_with_url_config as usize,
            ),
            (
                "loadContentsOfURL:configuration:completionHandler:",
                model_load_url_completion as usize,
            ),
            (
                "loadModelAsset:configuration:completionHandler:",
                model_load_asset_completion as usize,
            ),
            ("compileModelAtURL:error:", model_compile_url as usize),
            (
                "compileModelAtURL:completionHandler:",
                model_compile_url_completion as usize,
            ),
        ],
    );
    methods(
        class,
        &[
            ("modelDescription", model_description as usize),
            ("configuration", model_configuration as usize),
            ("newState", model_new_state as usize),
            ("parameterValueForKey:error:", model_parameter_value as usize),
            ("predictionFromFeatures:error:", model_predict as usize),
            ("predictionFromFeatures:options:error:", model_predict_options as usize),
            (
                "predictionFromFeatures:completionHandler:",
                model_predict_completion as usize,
            ),
            (
                "predictionFromFeatures:options:completionHandler:",
                model_predict_options_completion as usize,
            ),
            ("predictionFromFeatures:usingState:error:", model_predict_state as usize),
            (
                "predictionFromFeatures:usingState:options:error:",
                model_predict_state_options as usize,
            ),
            (
                "predictionFromFeatures:usingState:options:completionHandler:",
                model_predict_state_completion as usize,
            ),
            ("predictionsFromBatch:error:", model_predict_batch as usize),
            (
                "predictionsFromBatch:options:error:",
                model_predict_batch_options as usize,
            ),
        ],
    );
    type_ids::bind_counted_class(class);
}

fn wire_model_asset() {
    let asset = runtime::class_named("MLModelAsset");
    class_methods(
        asset,
        &[
            ("modelAssetWithURL:error:", asset_with_url as usize),
            ("modelAssetWithSpecificationData:error:", asset_with_spec as usize),
            (
                "modelAssetWithSpecificationData:blobMapping:error:",
                asset_with_spec_blobs as usize,
            ),
        ],
    );
    methods(
        asset,
        &[
            (
                "modelDescriptionWithCompletionHandler:",
                asset_description_completion as usize,
            ),
            (
                "modelDescriptionOfFunctionNamed:completionHandler:",
                asset_function_description_completion as usize,
            ),
            (
                "functionNamesWithCompletionHandler:",
                asset_function_names_completion as usize,
            ),
        ],
    );
}

pub(super) fn url_to_path(url: Id) -> Option<PathBuf> {
    if url == 0 {
        return None;
    }
    let text = string::get(runtime::send(url, "path", &[]));
    if text.is_empty() {
        None
    } else {
        Some(PathBuf::from(text))
    }
}

extern "C" fn model_available_devices(_: Class, _: Sel) -> Id {
    ml_extras::available_compute_devices()
}

extern "C" fn model_with_url(class: Class, _: Sel, url: Id, error_out: *mut Id) -> Id {
    let config = counted::autorelease(runtime::alloc_instance(runtime::class_named("MLModelConfiguration")));
    model_with_url_config(class, 0, url, config, error_out)
}

extern "C" fn model_with_url_config(class: Class, _: Sel, url: Id, configuration: Id, error_out: *mut Id) -> Id {
    let Some(path) = url_to_path(url) else {
        if !error_out.is_null() {
            let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 0, "Model URL is nil"));
            unsafe { *error_out = error };
        }
        return 0;
    };
    let compiled = match engine::load_model(&path) {
        Ok(loaded) => loaded,
        Err(reason) => {
            if !error_out.is_null() {
                let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 0, &reason));
                unsafe { *error_out = error };
            }
            return 0;
        }
    };
    let description = build_description(&compiled);
    let instance = runtime::alloc_instance(class);
    counted::track(instance, |gone| {
        model_store()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&gone);
    });
    model_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(instance, compiled);
    property_set_object(instance, "modelDescription", description);
    let effective_config = if configuration != 0 {
        configuration
    } else {
        counted::autorelease(runtime::alloc_instance(runtime::class_named("MLModelConfiguration")))
    };
    property_set_object(instance, "configuration", effective_config);
    counted::autorelease(instance)
}

extern "C" fn model_load_url_completion(class: Class, _: Sel, url: Id, configuration: Id, completion: usize) {
    let Some(done) = DoneBlock::new(completion, &[]) else {
        return;
    };
    let kept_url = counted::retain(url);
    let kept_config = counted::retain(configuration);
    done_blocks::run(0, move || {
        let mut error: Id = 0;
        let loaded = model_with_url_config(class, 0, kept_url, kept_config, &mut error);
        done.give(&[loaded, error]);
        counted::release(kept_url);
        counted::release(kept_config);
    });
}

extern "C" fn model_load_asset_completion(class: Class, _: Sel, asset: Id, configuration: Id, completion: usize) {
    let url = if asset != 0 {
        property_get(asset, "url").unwrap_or(0) as Id
    } else {
        0
    };
    model_load_url_completion(class, 0, url, configuration, completion);
}

extern "C" fn model_compile_url(_: Class, _: Sel, url: Id, error_out: *mut Id) -> Id {
    let Some(path) = url_to_path(url) else {
        if !error_out.is_null() {
            let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 3, "Model URL is nil"));
            unsafe { *error_out = error };
        }
        return 0;
    };
    if !path.exists() {
        if !error_out.is_null() {
            let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 3, "Model file does not exist"));
            unsafe { *error_out = error };
        }
        return 0;
    }
    if let Err(reason) = engine::load_model(&path) {
        if !error_out.is_null() {
            let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 3, &reason));
            unsafe { *error_out = error };
        }
        return 0;
    }
    let stem = path.file_stem().and_then(|value| value.to_str()).unwrap_or("model");
    let sequence = NEXT_COMPILED_DIRECTORY.fetch_add(1, Ordering::Relaxed);
    let output_directory = std::env::temp_dir().join(format!("{stem}-{}-{sequence}.mlmodelc", std::process::id()));
    let copy_result: Result<(), std::io::Error> = (|| {
        std::fs::create_dir_all(&output_directory)?;
        if path.is_dir() {
            for entry in std::fs::read_dir(&path)? {
                let entry = entry?;
                if entry.file_type()?.is_file() {
                    std::fs::copy(entry.path(), output_directory.join(entry.file_name()))?;
                }
            }
        } else {
            std::fs::copy(&path, output_directory.join("coremldata.bin"))?;
        }
        Ok(())
    })();
    if let Err(failure) = copy_result {
        let _ = std::fs::remove_dir_all(&output_directory);
        if !error_out.is_null() {
            let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 3, &failure.to_string()));
            unsafe { *error_out = error };
        }
        return 0;
    }
    let path_string = counted::autorelease(string::make(&output_directory.to_string_lossy()));
    runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:isDirectory:",
        &[path_string, 1],
    )
}

extern "C" fn model_compile_url_completion(class: Class, _: Sel, url: Id, completion: usize) {
    let Some(done) = DoneBlock::new(completion, &[]) else {
        return;
    };
    let kept_url = counted::retain(url);
    done_blocks::run(0, move || {
        let mut error: Id = 0;
        let compiled_url = model_compile_url(class, 0, kept_url, &mut error);
        done.give(&[compiled_url, error]);
        counted::release(kept_url);
    });
}

extern "C" fn model_description(this: Id, _: Sel) -> Id {
    property_get(this, "modelDescription").unwrap_or(0) as Id
}

extern "C" fn model_configuration(this: Id, _: Sel) -> Id {
    property_get(this, "configuration").unwrap_or(0) as Id
}

extern "C" fn model_new_state(_: Id, _: Sel) -> Id {
    counted::autorelease(runtime::alloc_instance(runtime::class_named("MLState")))
}

extern "C" fn model_parameter_value(_: Id, _: Sel, _key: Id, error_out: *mut Id) -> Id {
    if !error_out.is_null() {
        let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 7, "Model parameter is not defined"));
        unsafe { *error_out = error };
    }
    0
}

extern "C" fn model_predict(this: Id, _: Sel, input: Id, error_out: *mut Id) -> Id {
    let compiled = model_store().lock().unwrap().get(&this).cloned();
    let Some(compiled) = compiled else {
        if !error_out.is_null() {
            let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 0, "Model is not loaded"));
            unsafe { *error_out = error };
        }
        return 0;
    };
    match engine::predict(&compiled, input) {
        Ok(result) => result,
        Err(reason) => {
            if !error_out.is_null() {
                let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 0, &reason));
                unsafe { *error_out = error };
            }
            0
        }
    }
}

extern "C" fn model_predict_options(this: Id, _: Sel, input: Id, _options: Id, error_out: *mut Id) -> Id {
    model_predict(this, 0, input, error_out)
}

extern "C" fn model_predict_completion(this: Id, _: Sel, input: Id, completion: usize) {
    let Some(done) = DoneBlock::new(completion, &[]) else {
        return;
    };
    let kept_this = counted::retain(this);
    let kept_input = counted::retain(input);
    done_blocks::run(0, move || {
        let mut error: Id = 0;
        let result = model_predict(kept_this, 0, kept_input, &mut error);
        done.give(&[result, error]);
        counted::release(kept_this);
        counted::release(kept_input);
    });
}

extern "C" fn model_predict_options_completion(this: Id, _: Sel, input: Id, _options: Id, completion: usize) {
    model_predict_completion(this, 0, input, completion);
}

extern "C" fn model_predict_state(this: Id, _: Sel, input: Id, _state: Id, error_out: *mut Id) -> Id {
    model_predict(this, 0, input, error_out)
}

extern "C" fn model_predict_state_options(
    this: Id,
    _: Sel,
    input: Id,
    _state: Id,
    _options: Id,
    error_out: *mut Id,
) -> Id {
    model_predict(this, 0, input, error_out)
}

extern "C" fn model_predict_state_completion(this: Id, _: Sel, input: Id, _state: Id, _options: Id, completion: usize) {
    model_predict_completion(this, 0, input, completion);
}

extern "C" fn model_predict_batch(this: Id, _: Sel, batch: Id, error_out: *mut Id) -> Id {
    let count = runtime::send(batch, "count", &[]) as usize;
    let mut results = Vec::with_capacity(count);
    for i in 0..count {
        let input = runtime::send(batch, "featuresAtIndex:", &[i]);
        let output = model_predict(this, 0, input, error_out);
        if output == 0 {
            return 0;
        }
        results.push(output);
    }
    let array = counted::autorelease(collections::array_from(&results));
    let provider = runtime::alloc_instance(runtime::class_named("MLArrayBatchProvider"));
    property_set_object(provider, "array", array);
    counted::autorelease(provider)
}

extern "C" fn model_predict_batch_options(this: Id, _: Sel, batch: Id, _options: Id, error_out: *mut Id) -> Id {
    model_predict_batch(this, 0, batch, error_out)
}

// ----- MLModelAsset -----

extern "C" fn asset_with_url(class: Class, _: Sel, url: Id, error_out: *mut Id) -> Id {
    let Some(path) = url_to_path(url) else {
        if !error_out.is_null() {
            let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 3, "Model asset URL is nil"));
            unsafe { *error_out = error };
        }
        return 0;
    };
    if !path.exists() {
        if !error_out.is_null() {
            let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 3, "Model asset path does not exist"));
            unsafe { *error_out = error };
        }
        return 0;
    }
    let asset = counted::autorelease(runtime::alloc_instance(class));
    property_set_object(asset, "url", url);
    asset
}

extern "C" fn asset_with_spec(class: Class, _: Sel, spec: Id, error_out: *mut Id) -> Id {
    if data::bytes(spec).is_empty() {
        if !error_out.is_null() {
            let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 3, "Specification data is empty"));
            unsafe { *error_out = error };
        }
        return 0;
    }
    let asset = counted::autorelease(runtime::alloc_instance(class));
    property_set_object(asset, "specData", spec);
    asset
}

extern "C" fn asset_with_spec_blobs(class: Class, _: Sel, spec: Id, _blobs: Id, error_out: *mut Id) -> Id {
    asset_with_spec(class, 0, spec, error_out)
}

extern "C" fn asset_description_completion(this: Id, _: Sel, completion: usize) {
    let Some(done) = DoneBlock::new(completion, &[]) else {
        return;
    };
    let kept_this = counted::retain(this);
    done_blocks::run(0, move || {
        let url = property_get(kept_this, "url").unwrap_or(0) as Id;
        if let Some(path) = url_to_path(url) {
            if let Ok(compiled) = engine::load_model(&path) {
                done.give(&[build_description(&compiled), 0]);
                counted::release(kept_this);
                return;
            }
        }
        let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 3, "Could not load model description"));
        done.give(&[0, error]);
        counted::release(kept_this);
    });
}

extern "C" fn asset_function_description_completion(this: Id, _: Sel, _function_name: Id, completion: usize) {
    asset_description_completion(this, 0, completion);
}

extern "C" fn asset_function_names_completion(_: Id, _: Sel, completion: usize) {
    let Some(done) = DoneBlock::new(completion, &[]) else {
        return;
    };
    done_blocks::run(0, move || {
        let names = counted::autorelease(collections::array_from(&[]));
        done.give(&[names, 0]);
    });
}
