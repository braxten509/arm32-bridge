//! Multipass `SCNTechnique` post-processing execution over Metal `DRAW_SCENE` and `DRAW_QUAD` passes.
//!
//! Used by `super::chip::draw_scene` whenever an `SCNView` or `SCNRenderer` has a non-nil `technique`.
//! Walks each pass in the technique's `sequence`, rendering scene passes into intermediate targets
//! and running custom Metal quad shaders into intermediate or final `"COLOR"` outputs.
//!
//! Uses `super::{program_draw, programs}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::{metal, metal_shaders}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `draw_with_technique`, target allocation, and reflected input packing.

use std::collections::HashMap;

use super::program_draw::{pack_objc_value, texture_source_from_object, write_at};
use super::programs::{custom_value, technique_dictionaries};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::metal::{self, ChipPicture, TextureSource};
use crate::apple::graphics::metal_shaders::{ReflectedArgumentKind, ReflectedStruct, TranslatedFunction};
use crate::apple_objects::runtime::Id;

/// Runs an `SCNTechnique`'s `DRAW_SCENE` and Metal `DRAW_QUAD` pass sequence into `target`.
///
/// Returns `true` when the technique handled rendering, or `false` to fall back to a plain scene draw.
pub(super) fn draw_with_technique(
    technique: Id,
    target: &ChipPicture,
    draw_scene_into: &mut dyn FnMut(&ChipPicture) -> bool,
) -> bool {
    let dictionaries = technique_dictionaries(technique);
    if dictionaries.is_empty() {
        return false;
    }
    let mut targets: HashMap<String, ChipPicture> = HashMap::new();
    let mut drew_final = false;
    for dictionary in dictionaries {
        let sequence = collections::dictionary_named(dictionary, "sequence");
        let passes = collections::dictionary_named(dictionary, "passes");
        let target_defs = collections::dictionary_named(dictionary, "targets");
        let pass_names: Vec<String> = collections::array_items(sequence)
            .into_iter()
            .map(string::get)
            .collect();
        if pass_names.is_empty() || passes == 0 {
            continue;
        }
        for pass_name in pass_names {
            let pass_dict = collections::dictionary_named(passes, &pass_name);
            if pass_dict == 0 {
                continue;
            }
            let draw_kind = string::get(collections::dictionary_named(pass_dict, "draw"));
            let outputs = collections::dictionary_named(pass_dict, "outputs");
            let color_output = if outputs != 0 {
                string::get(collections::dictionary_named(outputs, "color"))
            } else {
                "COLOR".to_string()
            };
            let output_is_final = color_output.is_empty() || color_output == "COLOR";
            if draw_kind == "DRAW_SCENE" {
                let destination = if output_is_final {
                    drew_final = true;
                    target
                } else {
                    let Some(picture) = ensure_technique_target(&mut targets, &color_output, target_defs, target)
                    else {
                        return false;
                    };
                    picture
                };
                if !draw_scene_into(destination) {
                    return false;
                }
            } else if draw_kind == "DRAW_QUAD" {
                let vertex_name = string::get(collections::dictionary_named(pass_dict, "metalVertexShader"));
                let fragment_name = string::get(collections::dictionary_named(pass_dict, "metalFragmentShader"));
                let (Some(vertex), Some(fragment)) = (
                    metal::function_from_library(0, &vertex_name),
                    metal::function_from_library(0, &fragment_name),
                ) else {
                    crate::log!("SceneKit: SCNTechnique pass '{pass_name}' has no Metal shaders; falling back");
                    return false;
                };
                let inputs = collections::dictionary_named(pass_dict, "inputs");
                let (vertex_buffers, fragment_buffers, fragment_textures) =
                    collect_technique_inputs(&vertex, &fragment, inputs, technique, &targets, target);
                let destination = if output_is_final {
                    drew_final = true;
                    target
                } else {
                    let Some(picture) = ensure_technique_target(&mut targets, &color_output, target_defs, target)
                    else {
                        return false;
                    };
                    picture
                };
                if let Err(error) = metal::run_quad_pass(
                    (vertex_name, fragment_name),
                    &vertex,
                    &fragment,
                    &vertex_buffers,
                    &fragment_buffers,
                    &fragment_textures,
                    None,
                    destination,
                ) {
                    crate::log!("SceneKit: SCNTechnique pass '{pass_name}' failed: {error}");
                    return false;
                }
            }
        }
    }
    drew_final
}

fn ensure_technique_target<'a>(
    targets: &'a mut HashMap<String, ChipPicture>,
    name: &str,
    target_defs: Id,
    reference: &ChipPicture,
) -> Option<&'a ChipPicture> {
    if !targets.contains_key(name) {
        let mut width = reference.width();
        let mut height = reference.height();
        if target_defs != 0 {
            let def = collections::dictionary_named(target_defs, name);
            if def != 0 {
                let scale = collections::dictionary_named(def, "scaleFactor");
                if scale != 0 && collections::is_number(scale) {
                    let factor = collections::number_as_f64(scale).clamp(0.0625, 2.0);
                    width = ((width as f64 * factor).round() as usize).max(1);
                    height = ((height as f64 * factor).round() as usize).max(1);
                }
            }
        }
        targets.insert(name.to_string(), metal::make_target_picture(width, height)?);
    }
    targets.get(name)
}

fn collect_technique_inputs(
    vertex: &TranslatedFunction,
    fragment: &TranslatedFunction,
    inputs: Id,
    technique: Id,
    targets: &HashMap<String, ChipPicture>,
    final_target: &ChipPicture,
) -> (
    Vec<(usize, Vec<u8>)>,
    Vec<(usize, Vec<u8>)>,
    Vec<(usize, TextureSource)>,
) {
    let mut input_map: HashMap<String, String> = HashMap::new();
    if inputs != 0 {
        for (key, value) in collections::dictionary_pairs(inputs) {
            input_map.insert(string::get(key), string::get(value));
        }
    }
    let pack_buffers = |function: &TranslatedFunction| -> Vec<(usize, Vec<u8>)> {
        let mut out = Vec::new();
        for argument in &function.reflected_arguments {
            if argument.kind != ReflectedArgumentKind::Buffer {
                continue;
            }
            let mapped = input_map
                .get(&argument.name)
                .map(String::as_str)
                .unwrap_or(&argument.name);
            let value = custom_value(technique, mapped);
            if value != 0 {
                if let Some(bytes) = pack_objc_value(value, argument.buffer_data_size) {
                    out.push((argument.index, bytes));
                    continue;
                }
            }
            if let Some(layout) = &argument.buffer_struct {
                if let Some(bytes) = pack_struct_from_technique(layout, technique, &input_map) {
                    out.push((argument.index, bytes));
                }
            }
        }
        out
    };
    let mut textures = Vec::new();
    for argument in &fragment.reflected_arguments {
        if argument.kind != ReflectedArgumentKind::Texture {
            continue;
        }
        let target_name = input_map.get(&argument.name).map(String::as_str).unwrap_or("COLOR");
        if target_name == "COLOR" {
            textures.push((argument.index, TextureSource::Picture(final_target.clone())));
        } else if let Some(picture) = targets.get(target_name) {
            textures.push((argument.index, TextureSource::Picture(picture.clone())));
        } else {
            let value = custom_value(technique, target_name);
            if let Some(source) = texture_source_from_object(value, &|_| None) {
                textures.push((argument.index, source));
            }
        }
    }
    (pack_buffers(vertex), pack_buffers(fragment), textures)
}

fn pack_struct_from_technique(
    layout: &ReflectedStruct,
    technique: Id,
    input_map: &HashMap<String, String>,
) -> Option<Vec<u8>> {
    let mut bytes = vec![0u8; layout.byte_size.max(16)];
    let mut any = false;
    for member in &layout.members {
        let key = input_map.get(&member.name).map(String::as_str).unwrap_or(&member.name);
        let value = custom_value(technique, key);
        if value != 0 {
            if let Some(encoded) = pack_objc_value(value, 0) {
                write_at(&mut bytes, member.offset, &encoded);
                any = true;
            }
        }
    }
    any.then_some(bytes)
}
