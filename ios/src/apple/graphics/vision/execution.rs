//! Vision request execution on a worker queue (`VNImageRequestHandler` and `VNSequenceRequestHandler`).
//!
//! Used by `super::handlers`. Uses `super::{algorithms, geometry, observations, requests}`,
//! `core_image::{barcodes, detector}`, `core_data`, `graphics::geometry`, `media::core_video`,
//! `services::extras`, `shared::{counted, done_blocks, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `run_requests_on_image`, `execute_request`, and `run_coreml_request`.

use std::collections::HashMap;
use std::sync::mpsc;

use super::algorithms::{
    compute_feature_print, compute_saliency, detect_contours, detect_horizon_angle, register_translation, ContourTree,
    GrayImage,
};
use super::geometry::make_contour;
use super::handlers::SEQUENCE_PREVIOUS;
use super::observations::{
    make_barcode_observation, make_contours_observation, make_feature_print_observation, make_horizon_observation,
    make_rectangle_observation, make_saliency_observation, make_translation_observation,
};
use super::requests::{invoke_completion, is_supported_revision, is_unsupported_ml_request, targeted_ci_image};
use super::{
    write_vision_error, ERROR_INTERNAL, ERROR_INVALID_ARGUMENT, ERROR_INVALID_IMAGE, ERROR_UNSUPPORTED_REVISION,
    VISION_ERROR_DOMAIN,
};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::core_image::barcodes::{descriptor_for, scan_barcodes_filtered};
use crate::apple::graphics::core_image::detector::{detect_rectangles, image_to_grayscale};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::media::core_video::{make_buffer, with_locked_pixels, PixelBuffer, FORMAT_BGRA, FORMAT_L8};
use crate::apple::services::extras;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id};

fn gray_from_ci(ci_image: Id) -> Option<GrayImage> {
    let (pixels, width, height, _, _) = image_to_grayscale(ci_image)?;
    Some(GrayImage { pixels, width, height })
}

/// Runs `requests_array` against `ci_image` on a worker queue, blocking until completion.
pub(super) fn run_requests_on_image(sequence_owner: Id, requests_array: Id, ci_image: Id, error_out: *mut Id) -> bool {
    if ci_image == 0 {
        write_vision_error(error_out, ERROR_INVALID_IMAGE, "Vision handler has no readable image");
        return false;
    }
    let request_list = collections::array_items(requests_array);
    let kept_requests: Vec<Id> = request_list.into_iter().map(counted::retain).collect();
    let kept_image = counted::retain(ci_image);
    let kept_owner = if sequence_owner != 0 {
        counted::retain(sequence_owner)
    } else {
        0
    };

    let (sender, receiver) = mpsc::sync_channel::<Result<(), Id>>(1);
    done_blocks::run(0, move || {
        let outcome = run_requests_worker(kept_owner, &kept_requests, kept_image);
        for request in kept_requests {
            counted::release(request);
        }
        counted::release(kept_image);
        if kept_owner != 0 {
            counted::release(kept_owner);
        }
        let _ = sender.send(outcome);
    });

    match receiver.recv() {
        Ok(Ok(())) => true,
        Ok(Err(retained_error)) => {
            if !error_out.is_null() {
                unsafe { *error_out = counted::autorelease(retained_error) };
            } else {
                counted::release(retained_error);
            }
            false
        }
        Err(_) => {
            write_vision_error(error_out, ERROR_INVALID_IMAGE, "Vision worker terminated unexpectedly");
            false
        }
    }
}

fn run_requests_worker(sequence_owner: Id, request_list: &[Id], ci_image: Id) -> Result<(), Id> {
    let Some(gray) = gray_from_ci(ci_image) else {
        return Err(extras::error(
            VISION_ERROR_DOMAIN,
            ERROR_INVALID_IMAGE,
            "Vision handler has no readable image",
        ));
    };
    for &request in request_list {
        let class_name = {
            let state = runtime::lock();
            state.class_name(state.class_of(request))
        };
        let revision = property_get(request, "revision").unwrap_or(1) as usize;
        if !is_supported_revision(&class_name, revision) {
            let error = extras::error(
                VISION_ERROR_DOMAIN,
                ERROR_UNSUPPORTED_REVISION,
                "The requested Vision revision is not supported",
            );
            property_set_object(request, "results", 0);
            invoke_completion(request, counted::autorelease(counted::retain(error)));
            return Err(error);
        }
        if is_unsupported_ml_request(&class_name) {
            // These fail only because we have no such neural model. The words and codes are those
            // Apple's simulator gave; its "espresso context" one for image aesthetics is a fault of
            // the simulator, not what a phone, which has the model, would answer.
            let (domain, code, words) = if class_name == "VNCalculateImageAestheticsScoresRequest" {
                ("NSOSStatusErrorDomain", -1, "Failed to create espresso context.")
            } else {
                (
                    VISION_ERROR_DOMAIN,
                    ERROR_INTERNAL,
                    "Could not create inference context",
                )
            };
            let error = extras::error(domain, code, words);
            property_set_object(request, "results", 0);
            invoke_completion(request, counted::autorelease(counted::retain(error)));
            return Err(error);
        }
        match execute_request(&class_name, request, &gray, sequence_owner) {
            Ok(results) => {
                let result_array = counted::autorelease(collections::array_from(&results));
                property_set_object(request, "results", result_array);
                invoke_completion(request, 0);
            }
            Err(error) => {
                property_set_object(request, "results", 0);
                invoke_completion(request, counted::autorelease(counted::retain(error)));
                return Err(error);
            }
        }
    }
    if sequence_owner != 0 {
        SEQUENCE_PREVIOUS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(sequence_owner, gray);
    }
    Ok(())
}

fn execute_request(class_name: &str, request: Id, gray: &GrayImage, sequence_owner: Id) -> Result<Vec<Id>, Id> {
    let width = gray.width.max(1) as f64;
    let height = gray.height.max(1) as f64;
    match class_name {
        "VNDetectBarcodesRequest" => {
            let symbology_array = property_get(request, "symbologies").unwrap_or(0) as Id;
            let allowed: Option<Vec<String>> = if symbology_array != 0 {
                Some(
                    collections::array_items(symbology_array)
                        .into_iter()
                        .filter(|&item| item != 0)
                        .map(string::get)
                        .collect(),
                )
            } else {
                None
            };
            Ok(
                scan_barcodes_filtered(&gray.pixels, gray.width, gray.height, allowed.as_deref())
                    .into_iter()
                    .map(|code| {
                        let symbology = code.symbology.vision_name();
                        let norm_point = |point: Point| Point {
                            x: (point.x / width).clamp(0.0, 1.0),
                            y: (point.y / height).clamp(0.0, 1.0),
                        };
                        let norm_box = Rect::new(
                            (code.bounds.origin.x / width).clamp(0.0, 1.0),
                            (code.bounds.origin.y / height).clamp(0.0, 1.0),
                            (code.bounds.size.width / width).clamp(0.0, 1.0),
                            (code.bounds.size.height / height).clamp(0.0, 1.0),
                        );
                        let descriptor = descriptor_for(&code);
                        make_barcode_observation(
                            symbology,
                            &code.message,
                            &code.payload,
                            descriptor,
                            code.is_inverted,
                            norm_box,
                            [
                                norm_point(code.top_left),
                                norm_point(code.top_right),
                                norm_point(code.bottom_right),
                                norm_point(code.bottom_left),
                            ],
                        )
                    })
                    .collect(),
            )
        }
        "VNDetectRectanglesRequest" => {
            let min_size = f64::from(single_setting(request, "minimumSize", 0.2));
            let max_count = property_get(request, "maximumObservations").unwrap_or(1) as usize;
            Ok(
                detect_rectangles(&gray.pixels, gray.width, gray.height, min_size, max_count)
                    .into_iter()
                    .map(|quad| {
                        let norm_point = |point: Point| Point {
                            x: (point.x / width).clamp(0.0, 1.0),
                            y: (point.y / height).clamp(0.0, 1.0),
                        };
                        let norm_box = Rect::new(
                            (quad.bounds.origin.x / width).clamp(0.0, 1.0),
                            (quad.bounds.origin.y / height).clamp(0.0, 1.0),
                            (quad.bounds.size.width / width).clamp(0.0, 1.0),
                            (quad.bounds.size.height / height).clamp(0.0, 1.0),
                        );
                        make_rectangle_observation(
                            norm_box,
                            norm_point(quad.top_left),
                            norm_point(quad.top_right),
                            norm_point(quad.bottom_right),
                            norm_point(quad.bottom_left),
                            quad.confidence,
                        )
                    })
                    .collect(),
            )
        }
        "VNDetectContoursRequest" => {
            let dark_on_light = property_get(request, "detectsDarkOnLight").unwrap_or(1) != 0;
            let contrast = single_setting(request, "contrastAdjustment", 2.0);
            let max_dimension = property_get(request, "maximumImageDimension").unwrap_or(512) as usize;
            // One half unless the program chose; set to nil, Vision picks it from the picture.
            let pivot = match property_get(request, "contrastPivot").map(|object| object as Id) {
                Some(0) => None,
                Some(object) if collections::is_number(object) => Some(collections::number_as_f64(object) as f32),
                _ => Some(0.5),
            };
            let trees = detect_contours(gray, dark_on_light, pivot, contrast, max_dimension);
            let mut flat_all = Vec::new();
            let top_level: Vec<Id> = trees
                .into_iter()
                .enumerate()
                .map(|(index, tree)| instantiate_contour_tree(tree, &[index], width / height, &mut flat_all))
                .collect();
            Ok(vec![make_contours_observation(top_level, flat_all)])
        }
        "VNDetectHorizonRequest" => Ok(detect_horizon_angle(gray)
            .map(|(angle, confidence)| vec![make_horizon_observation(angle, confidence)])
            .unwrap_or_default()),
        "VNTranslationalImageRegistrationRequest" | "VNTrackTranslationalImageRegistrationRequest" => {
            let target = gray_from_ci(targeted_ci_image(request)).or_else(|| {
                SEQUENCE_PREVIOUS
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_ref()
                    .and_then(|table| table.get(&sequence_owner).cloned())
            });
            let transform = target
                .as_ref()
                .map_or(crate::apple::graphics::geometry::IDENTITY, |other| {
                    register_translation(gray, other)
                });
            Ok(vec![make_translation_observation(transform)])
        }
        "VNGenerateImageFeaturePrintRequest" => Ok(vec![make_feature_print_observation(compute_feature_print(gray))]),
        "VNGenerateAttentionBasedSaliencyImageRequest" | "VNGenerateObjectnessBasedSaliencyImageRequest" => {
            let objectness = class_name == "VNGenerateObjectnessBasedSaliencyImageRequest";
            let (map, map_w, map_h, boxes) = compute_saliency(gray, objectness);
            let buffer = PixelBuffer::new(FORMAT_L8, map_w, map_h).map_or(0, make_buffer);
            if buffer != 0 {
                let _ = with_locked_pixels(buffer, false, |locked| {
                    let plane = locked.planes[0];
                    let max_h = map_h.min(locked.height);
                    let max_w = map_w.min(locked.width);
                    let bytes = locked.bytes_mut();
                    for y in 0..max_h {
                        for x in 0..max_w {
                            bytes[plane.offset + y * plane.stride + x] =
                                (map[y * map_w + x].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                        }
                    }
                });
            }
            let observation = make_saliency_observation(buffer, boxes);
            if buffer != 0 {
                counted::release(buffer);
            }
            Ok(vec![observation])
        }
        "VNCoreMLRequest" => run_coreml_request(request, gray),
        _ => Err(extras::error(
            VISION_ERROR_DOMAIN,
            ERROR_UNSUPPORTED_REVISION,
            "Unsupported Vision request class",
        )),
    }
}

// A `float` setting, which the property table keeps as the bits of a `double`.
fn single_setting(request: Id, key: &'static str, usual: f32) -> f32 {
    property_get(request, key).map_or(usual, |bits| f64::from_bits(bits) as f32)
}

// `shape` is the picture's width over its height.
fn instantiate_contour_tree(tree: ContourTree, path: &[usize], shape: f64, flat_all: &mut Vec<Id>) -> Id {
    let mut children = Vec::with_capacity(tree.children.len());
    let index_path = make_index_path(path);
    let slot = flat_all.len();
    flat_all.push(0);
    for (child_index, child_tree) in tree.children.into_iter().enumerate() {
        let mut child_path = path.to_vec();
        child_path.push(child_index);
        children.push(instantiate_contour_tree(child_tree, &child_path, shape, flat_all));
    }
    let contour = make_contour(tree.points, children, index_path, shape);
    flat_all[slot] = contour;
    contour
}

fn make_index_path(indices: &[usize]) -> Id {
    let class = runtime::class_named("NSIndexPath");
    if class == 0 || indices.is_empty() {
        return 0;
    }
    runtime::send(
        class,
        "indexPathWithIndexes:length:",
        &[indices.as_ptr() as usize, indices.len()],
    )
}

fn run_coreml_request(request: Id, gray: &GrayImage) -> Result<Vec<Id>, Id> {
    let vn_model = property_get(request, "model").unwrap_or(0) as Id;
    if vn_model == 0 {
        return Err(extras::error(
            VISION_ERROR_DOMAIN,
            ERROR_INVALID_ARGUMENT,
            "VNCoreMLRequest has no VNCoreMLModel",
        ));
    }
    let ml_model = property_get(vn_model, "mlModel").unwrap_or(0) as Id;
    if ml_model == 0 {
        return Err(extras::error(
            VISION_ERROR_DOMAIN,
            ERROR_INVALID_ARGUMENT,
            "VNCoreMLModel has no underlying MLModel",
        ));
    }
    let input_name_object = property_get(vn_model, "inputImageFeatureName").unwrap_or(0) as Id;
    let feature_name = if input_name_object != 0 {
        input_name_object
    } else {
        counted::autorelease(crate::apple::core_data::string::make("image"))
    };
    let Some(mut buffer) = PixelBuffer::new(FORMAT_BGRA, gray.width.max(1), gray.height.max(1)) else {
        return Err(extras::error(
            VISION_ERROR_DOMAIN,
            ERROR_INVALID_IMAGE,
            "Unable to allocate pixel buffer for CoreML Vision input",
        ));
    };
    let plane = buffer.planes[0];
    let dest_bytes = buffer.bytes_mut();
    for y in 0..gray.height {
        for x in 0..gray.width {
            let shade = gray.pixels[y * gray.width + x];
            let offset = plane.offset + y * plane.stride + x * 4;
            if offset + 3 < dest_bytes.len() {
                dest_bytes[offset] = shade;
                dest_bytes[offset + 1] = shade;
                dest_bytes[offset + 2] = shade;
                dest_bytes[offset + 3] = 255;
            }
        }
    }
    let pixel_buffer = counted::autorelease(make_buffer(buffer));
    let feature = runtime::send(
        runtime::class_named("MLFeatureValue") as Id,
        "featureValueWithPixelBuffer:",
        &[pixel_buffer],
    );
    let dict = counted::autorelease(collections::dictionary_from(&[(feature_name, feature)]));
    let mut error: Id = 0;
    let provider = runtime::send(
        runtime::alloc_instance(runtime::class_named("MLDictionaryFeatureProvider")),
        "initWithDictionary:error:",
        &[dict, &mut error as *mut Id as usize],
    );
    if provider == 0 {
        return Err(if error != 0 {
            counted::retain(error)
        } else {
            extras::error(
                VISION_ERROR_DOMAIN,
                ERROR_INVALID_ARGUMENT,
                "Failed to build MLDictionaryFeatureProvider for VNCoreMLRequest",
            )
        });
    }
    let provider = counted::autorelease(provider);
    error = 0;
    let output = runtime::send(
        ml_model,
        "predictionFromFeatures:error:",
        &[provider, &mut error as *mut Id as usize],
    );
    if output == 0 {
        return Err(if error != 0 {
            counted::retain(error)
        } else {
            extras::error(
                VISION_ERROR_DOMAIN,
                ERROR_INVALID_ARGUMENT,
                "CoreML prediction failed for VNCoreMLRequest",
            )
        });
    }
    let names = runtime::send(output, "featureNames", &[]);
    let name_array = runtime::send(names, "allObjects", &[]);
    let mut observations = Vec::new();
    for name in collections::array_items(name_array) {
        let value = runtime::send(output, "featureValueForName:", &[name]);
        if value != 0 {
            let observation = counted::autorelease(runtime::alloc_instance(runtime::class_named(
                "VNCoreMLFeatureValueObservation",
            )));
            property_set_object(observation, "featureName", name);
            property_set_object(observation, "featureValue", value);
            property_set(observation, "confidence", 1.0f32.to_bits() as u64);
            observations.push(observation);
        }
    }
    Ok(observations)
}
