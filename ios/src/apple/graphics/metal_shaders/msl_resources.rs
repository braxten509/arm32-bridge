//! GLSL resource declarations for translated Metal Shading Language entry points.
//!
//! Used by `super::msl_to_glsl` to emit texture, image, uniform-block, and compute-storage
//! declarations together with their `ResourceBinding` reflection entries.
//!
//! Uses `super::{glsl_shapes, glsl_textures, msl_scope}` and parent binding types.
//!
//! Main parts, in order: uniform-block constants and `declare_resources`.

use std::fmt::Write as _;

use super::glsl_shapes::stage_prefix;
use super::glsl_textures::{compared_name, read_name, VERTEX_IMAGE_UNITS_FROM};
use super::msl_scope::Translator;
use super::{ResourceBinding, ResourceKind, SamplerChoice, ShaderStage, STORAGE_START};

/// Vectors in the largest uniform block every GLES 3 device accepts (16 KB).
const LARGEST_UNIFORM_VECTORS: u64 = 1024;
const VECTOR_BYTES: u64 = 16;

/// Declares textures and the word arrays behind buffers, sized to what the shader reaches.
pub(super) fn declare_resources(
    translator: &Translator<'_>,
    bindings: &mut Vec<ResourceBinding>,
) -> Result<String, String> {
    let mut output = String::new();
    let mut unit = 0;
    let mut image_unit = match translator.stage {
        ShaderStage::Vertex => VERTEX_IMAGE_UNITS_FROM,
        _ => 0,
    };
    for texture in &translator.textures {
        if texture.texture.written {
            let read = texture.texture.read_write.then(|| read_name(&texture.name));
            for (name, reads) in std::iter::once((texture.name.clone(), false)).chain(read.map(|name| (name, true))) {
                let declaration = match reads {
                    true => texture.texture.declare_read(&name, image_unit),
                    false => texture.texture.declare(&name, false, image_unit),
                };
                let _ = writeln!(output, "{declaration}");
                bindings.push(ResourceBinding {
                    name,
                    kind: texture.texture.kind.clone(),
                    metal_index: texture.metal_index,
                    gl_binding: image_unit,
                    byte_size: None,
                    sampler: SamplerChoice::Unsampled,
                    compares: false,
                });
                image_unit += 1;
            }
            continue;
        }
        // Comparing depths takes a uniform of its own type; both look at the same Metal texture.
        let plain = (texture.sampled || !texture.compared).then(|| (texture.name.clone(), false, texture.sampler));
        let compared = texture
            .compared
            .then(|| (compared_name(&texture.name), true, texture.compare_sampler));
        for (name, compares, sampler) in plain.into_iter().chain(compared) {
            let declaration = texture.texture.declare(&name, compares, unit);
            let _ = writeln!(output, "{declaration}");
            bindings.push(ResourceBinding {
                name,
                kind: texture.texture.kind.clone(),
                metal_index: texture.metal_index,
                gl_binding: unit,
                byte_size: None,
                sampler: sampler.unwrap_or(SamplerChoice::Slot(texture.metal_index)),
                compares,
            });
            unit += 1;
        }
    }
    let stage = translator.stage;
    for (position, buffer) in translator.buffers.iter().enumerate() {
        let gl_binding = position as u32;
        let block = format!("{}Buf{}", stage_prefix(stage), buffer.metal_index);
        let name = &buffer.words.name;
        let byte_size = if stage == ShaderStage::Compute {
            let _ = writeln!(
                output,
                "layout(std430, binding = {gl_binding}) buffer {block} {{ uint {name}[]; }};\n\
                 uniform highp int {name}{STORAGE_START};"
            );
            None
        } else {
            let used = buffer.used_bytes.div_ceil(VECTOR_BYTES).max(1);
            let vectors = match (buffer.indexed_at_run_time, buffer.whole) {
                (false, _) => used,
                (true, Some(whole)) => used.max(whole.div_ceil(VECTOR_BYTES)),
                (true, None) => LARGEST_UNIFORM_VECTORS,
            };
            if vectors > LARGEST_UNIFORM_VECTORS {
                return Err("a buffer is larger than a uniform block can be".to_string());
            }
            let _ = writeln!(
                output,
                "layout(std140) uniform {block} {{ highp uvec4 {name}[{vectors}]; }};"
            );
            Some((vectors * VECTOR_BYTES) as u32)
        };
        bindings.push(ResourceBinding {
            name: block,
            kind: ResourceKind::Buffer,
            metal_index: buffer.metal_index,
            gl_binding,
            byte_size,
            sampler: SamplerChoice::Unsampled,
            compares: false,
        });
    }
    Ok(output)
}
