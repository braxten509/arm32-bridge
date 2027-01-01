//! Asynchronous `MTLDevice` library and pipeline creation on background dispatch workers.
//!
//! Used by `super::device` for all `completionHandler:` library and render/compute pipeline
//! methods so callers return immediately while translation and GLES linking run concurrently.
//!
//! Uses `super::{constants, libraries, newer::linking, pipeline_descriptors, pipelines, reflection,
//! write_error}`, `crate::apple::core_data::string`, `crate::apple::shared::{counted, done_blocks,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: library async builder, render pipeline async builders, and compute
//! pipeline async builders.

use super::constants::{
    BINARY_ARCHIVE_ERROR_COMPILATION_FAILURE, BINARY_ARCHIVE_ERROR_DOMAIN, LIBRARY_ERROR_DOMAIN,
    PIPELINE_OPTION_FAIL_ON_BINARY_ARCHIVE_MISS, PIPELINE_OPTION_REFLECTION_MASK,
};
use super::libraries::{compile_library_from_source, compile_options_defines};
use super::newer::linking;
use super::pipeline_descriptors::render_pipeline_spec;
use super::pipelines::{make_compute_pipeline_from_input, make_render_pipeline_state_with_label};
use super::reflection::{make_compute_reflection, make_render_reflection};
use super::write_error;
use crate::apple::core_data::string;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::{counted, properties};
use crate::apple_objects::runtime::{self, Id, Sel};

const LIBRARY_ERROR_COMPILE_FAILURE: isize = 3;

fn descriptor_label(descriptor: Id) -> String {
    if descriptor == 0 {
        return String::new();
    }
    let label_id = properties::property_get(descriptor, "label").unwrap_or(0) as Id;
    if label_id != 0 {
        string::get(label_id)
    } else {
        String::new()
    }
}

/// Implements `newLibraryWithSource:options:completionHandler:` on a background dispatch worker.
pub(super) extern "C" fn device_new_library_source_async(
    this: Id,
    _selector: Sel,
    source: Id,
    options: Id,
    completion: usize,
) {
    let Some(done) = DoneBlock::new(completion, &[]) else {
        return;
    };
    let linked = (source != 0).then(|| linking::with_libraries(options, &string::get(source)));
    let defines = compile_options_defines(options);
    let install_name = (options != 0)
        .then(|| properties::property_get(options, "installName").unwrap_or(0) as Id)
        .filter(|&name| name != 0)
        .map(string::get);
    let retained_device = counted::retain(this);
    done_blocks::run(0, move || {
        let mut error_object = 0;
        let library = match linked {
            Some(source_text) => {
                let made = compile_library_from_source(retained_device, &source_text, &defines, &mut error_object);
                if made != 0 {
                    if let Some(name_text) = install_name {
                        let name_object = string::make(&name_text);
                        properties::property_set_object(made, "installName", name_object);
                        counted::release(name_object);
                    }
                }
                made
            }
            None => {
                write_error(
                    &mut error_object,
                    LIBRARY_ERROR_DOMAIN,
                    LIBRARY_ERROR_COMPILE_FAILURE,
                    "Nil shader source",
                );
                0
            }
        };
        done.give(&[library, error_object]);
        if library != 0 {
            counted::release(library);
        }
        counted::release(retained_device);
    });
}

fn spawn_render_pipeline_async(device: Id, descriptor: Id, options: Option<usize>, completion: usize) {
    let Some(done) = DoneBlock::new(completion, &[]) else {
        return;
    };
    let has_reflection_arg = options.is_some();
    let option_bits = options.unwrap_or(0);
    let want_reflection = option_bits & PIPELINE_OPTION_REFLECTION_MASK != 0;
    let fail_on_miss = option_bits & PIPELINE_OPTION_FAIL_ON_BINARY_ARCHIVE_MISS != 0;
    let spec_result = render_pipeline_spec(descriptor);
    let archive_miss = fail_on_miss
        && spec_result.as_ref().is_ok_and(|spec| {
            let fragment_name = spec.fragment_function.as_ref().map(|function| function.name.as_str());
            !linking::render_in_binary_archives(descriptor, &spec.vertex_function.name, fragment_name)
        });
    let label = descriptor_label(descriptor);
    let retained_device = counted::retain(device);
    done_blocks::run(0, move || {
        let mut error_object = 0;
        let (pipeline, reflection_object) = if archive_miss {
            write_error(
                &mut error_object,
                BINARY_ARCHIVE_ERROR_DOMAIN,
                BINARY_ARCHIVE_ERROR_COMPILATION_FAILURE,
                "Render pipeline not found in binary archives",
            );
            (0, 0)
        } else {
            match spec_result {
                Ok(spec) => {
                    let reflection_pair =
                        want_reflection.then(|| (spec.vertex_function.clone(), spec.fragment_function.clone()));
                    let pipeline =
                        make_render_pipeline_state_with_label(retained_device, label, spec, &mut error_object);
                    let reflection = match (pipeline != 0, reflection_pair) {
                        (true, Some((vertex, fragment))) => make_render_reflection(Some(&vertex), fragment.as_ref()),
                        _ => 0,
                    };
                    (pipeline, reflection)
                }
                Err(message) => {
                    write_error(
                        &mut error_object,
                        LIBRARY_ERROR_DOMAIN,
                        LIBRARY_ERROR_COMPILE_FAILURE,
                        &message,
                    );
                    (0, 0)
                }
            }
        };
        if has_reflection_arg {
            done.give(&[pipeline, reflection_object, error_object]);
        } else {
            done.give(&[pipeline, error_object]);
        }
        if pipeline != 0 {
            counted::release(pipeline);
        }
        counted::release(retained_device);
    });
}

/// Implements `newRenderPipelineStateWithDescriptor:completionHandler:` on a background worker.
pub(super) extern "C" fn device_new_render_pipeline_async(this: Id, _selector: Sel, descriptor: Id, completion: usize) {
    spawn_render_pipeline_async(this, descriptor, None, completion);
}

/// Implements `newRenderPipelineStateWithDescriptor:options:completionHandler:` on a worker.
pub(super) extern "C" fn device_new_render_pipeline_options_async(
    this: Id,
    _selector: Sel,
    descriptor: Id,
    options: usize,
    completion: usize,
) {
    spawn_render_pipeline_async(this, descriptor, Some(options), completion);
}

fn spawn_compute_pipeline_async(device: Id, function: Id, descriptor: Id, options: Option<usize>, completion: usize) {
    let Some(done) = DoneBlock::new(completion, &[]) else {
        return;
    };
    let has_reflection_arg = options.is_some();
    let option_bits = options.unwrap_or(0);
    let want_reflection = option_bits & PIPELINE_OPTION_REFLECTION_MASK != 0;
    let fail_on_miss = option_bits & PIPELINE_OPTION_FAIL_ON_BINARY_ARCHIVE_MISS != 0;
    let input = linking::snapshot_linked_compute(function, descriptor);
    let archive_miss = fail_on_miss
        && input
            .as_ref()
            .is_some_and(|snapshot| !linking::compute_in_binary_archives(descriptor, snapshot.function_name()));
    let label = descriptor_label(descriptor);
    let retained_device = counted::retain(device);
    done_blocks::run(0, move || {
        let mut error_object = 0;
        let (pipeline, reflection_object) = if archive_miss {
            write_error(
                &mut error_object,
                BINARY_ARCHIVE_ERROR_DOMAIN,
                BINARY_ARCHIVE_ERROR_COMPILATION_FAILURE,
                "Compute pipeline not found in binary archives",
            );
            (0, 0)
        } else {
            let (pipeline, translated) =
                make_compute_pipeline_from_input(retained_device, label, input, &mut error_object);
            let reflection = if want_reflection && pipeline != 0 {
                make_compute_reflection(translated.as_ref())
            } else {
                0
            };
            (pipeline, reflection)
        };
        if has_reflection_arg {
            done.give(&[pipeline, reflection_object, error_object]);
        } else {
            done.give(&[pipeline, error_object]);
        }
        if pipeline != 0 {
            counted::release(pipeline);
        }
        counted::release(retained_device);
    });
}

/// Implements `newComputePipelineStateWithFunction:completionHandler:` on a background worker.
pub(super) extern "C" fn device_new_compute_pipeline_function_async(
    this: Id,
    _selector: Sel,
    function: Id,
    completion: usize,
) {
    spawn_compute_pipeline_async(this, function, 0, None, completion);
}

/// Implements `newComputePipelineStateWithFunction:options:completionHandler:` on a worker.
pub(super) extern "C" fn device_new_compute_pipeline_function_options_async(
    this: Id,
    _selector: Sel,
    function: Id,
    options: usize,
    completion: usize,
) {
    spawn_compute_pipeline_async(this, function, 0, Some(options), completion);
}

/// Implements `newComputePipelineStateWithDescriptor:completionHandler:` on a background worker.
pub(super) extern "C" fn device_new_compute_pipeline_descriptor_simple_async(
    this: Id,
    _selector: Sel,
    descriptor: Id,
    completion: usize,
) {
    let function = if descriptor != 0 {
        runtime::send(descriptor, "computeFunction", &[])
    } else {
        0
    };
    spawn_compute_pipeline_async(this, function, descriptor, None, completion);
}

/// Implements `newComputePipelineStateWithDescriptor:options:completionHandler:` on a worker.
pub(super) extern "C" fn device_new_compute_pipeline_descriptor_async(
    this: Id,
    _selector: Sel,
    descriptor: Id,
    options: usize,
    completion: usize,
) {
    let function = if descriptor != 0 {
        runtime::send(descriptor, "computeFunction", &[])
    } else {
        0
    };
    spawn_compute_pipeline_async(this, function, descriptor, Some(options), completion);
}
