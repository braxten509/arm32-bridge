//! Apple AIR decoded bitcode to OpenGL ES 3.00 and 3.10 GLSL entry-point coordinator.
//!
//! Used by `compile_metallib` in `metal_shaders/mod.rs` to turn an `AirModule` and entry point
//! name into a `TranslatedFunction` with resource and vertex attribute reflection. Uses
//! `air_metadata`, `air_values`, `air_instructions`, `glsl_memory`, `glsl_shapes` and
//! `bitcode_model`.
//!
//! Main parts, in order: `translate_air_entry`, entry function lookup, argument binding with the
//! interface declarations, output declarations, and buffer block declarations.

use std::fmt::Write as _;

use super::air_instructions::{emit_function_body, per_lane};
use super::air_metadata::{extract_entry_interface, AirEntryInterface, OutputRole, ParameterSemantic};
use super::air_values::{Buffer, Emitter, Operand, Pointer};
use super::bitcode_model::{AirFunction, AirModule, AirType};
use super::glsl_memory::{Offset, Words};
use super::glsl_shapes::{header, stage_prefix, Scalar, Shape};
use super::{ResourceBinding, ResourceKind, ShaderStage, TranslatedFunction, VertexAttribute};

/// Vectors in the largest uniform block every GLES 3 device accepts (16 KB).
const LARGEST_UNIFORM_VECTORS: u64 = 1024;
const VECTOR_BYTES: u64 = 16;

/// The declarations and reflection collected from the arguments.
#[derive(Default)]
struct Interface {
    declarations: String,
    vertex_attributes: Vec<VertexAttribute>,
    bindings: Vec<ResourceBinding>,
}

/// Translates a decoded Apple AIR entry point into OpenGL ES 3.00 or 3.10 GLSL.
pub(crate) fn translate_air_entry(
    module: &AirModule,
    entry_name: &str,
    stage: ShaderStage,
) -> Result<TranslatedFunction, String> {
    let function = find_entry_function(module, entry_name)
        .ok_or_else(|| format!("AIR bitcode missing function definition for '{entry_name}'"))?;
    let interface = extract_entry_interface(module, function, stage)?;
    let mut emitter = Emitter::new(module, function, stage);
    let mut collected = Interface::default();
    bind_arguments(&mut emitter, &mut collected, &interface)?;
    let outputs_depth = declare_outputs(&mut collected.declarations, &interface);
    emit_function_body(&mut emitter, &interface.outputs)?;
    let blocks = declare_buffers(&emitter.buffers, stage, &mut collected.bindings)?;

    let glsl_source = format!(
        "{}{}{}{blocks}{}\nvoid main() {{\n{}{}}}\n",
        header(stage),
        emitter.struct_declarations(),
        emitter.globals,
        collected.declarations,
        emitter.locals,
        emitter.body
    );
    Ok(TranslatedFunction {
        name: entry_name.to_string(),
        stage,
        glsl_source,
        vertex_attributes: collected.vertex_attributes,
        bindings: collected.bindings,
        local_size: [1, 1, 1],
        outputs_depth,
    })
}

fn find_entry_function<'a>(module: &'a AirModule, entry_name: &str) -> Option<&'a AirFunction> {
    let mut defined = module.functions.iter().filter(|function| !function.is_declaration);
    if let Some(function) = defined.clone().find(|function| function.name == entry_name) {
        return Some(function);
    }
    // A lone definition under a different (mangled) name can only be the entry.
    let only = defined.next()?;
    defined.next().is_none().then_some(only)
}

/// Gives every argument its GLSL meaning and declares what it needs.
fn bind_arguments(
    emitter: &mut Emitter<'_>,
    collected: &mut Interface,
    interface: &AirEntryInterface,
) -> Result<(), String> {
    let module = emitter.module;
    let function = emitter.function;
    let stage = emitter.stage;
    let prefix = stage_prefix(stage);
    let base_id = module.global_values.len();
    let mut texture_binding = 0u32;
    let mut sampler_binding = 0u32;
    for (index, semantic) in interface.parameters.iter().enumerate() {
        let id = base_id + index;
        let type_index = function.parameter_types[index];
        let operand = match semantic {
            ParameterSemantic::Builtin { glsl, unsigned_vector } => {
                let shape = emitter.shape(type_index)?;
                let value = if *unsigned_vector {
                    let swizzle = ["x", "xy", "xyz"][(shape.lanes().clamp(1, 3) - 1) as usize];
                    format!("{}({glsl}.{swizzle})", shape.glsl())
                } else if shape.base() == Some(Scalar::Int) {
                    format!("{}({glsl})", shape.glsl())
                } else {
                    (*glsl).to_string()
                };
                Operand::Value(value)
            }
            ParameterSemantic::VertexAttribute { location, name, shape } => {
                let _ = writeln!(
                    collected.declarations,
                    "layout(location = {location}) in {};",
                    shape.declare(name)
                );
                let base = shape.base().unwrap_or(Scalar::Float);
                collected.vertex_attributes.push(VertexAttribute {
                    name: name.clone(),
                    location: *location,
                    components: shape.lanes() as u8,
                    is_integer: !base.is_float(),
                });
                Operand::Value(converted(&emitter.shape(type_index)?, name))
            }
            ParameterSemantic::Varying { name, flat, shape } => {
                let integer = shape.base().is_some_and(|base| !base.is_float());
                let qualifier = if *flat || integer { "flat " } else { "" };
                let _ = writeln!(collected.declarations, "{qualifier}in {};", shape.declare(name));
                Operand::Value(converted(&emitter.shape(type_index)?, name))
            }
            ParameterSemantic::Buffer { metal_index } => {
                let compute = stage == ShaderStage::Compute;
                let buffer = emitter.buffers.len();
                emitter.buffers.push(Buffer {
                    metal_index: *metal_index,
                    words: Words {
                        name: format!("{prefix}_buffer{metal_index}"),
                        vectors: !compute,
                    },
                    used_bytes: 0,
                    indexed_at_run_time: false,
                });
                let pointee = match module.type_at(type_index) {
                    AirType::Pointer { pointee, .. } => *pointee,
                    _ => return Err("buffer argument is not a pointer".to_string()),
                };
                Operand::Pointer(Pointer::Buffer {
                    buffer,
                    offset: Offset::default(),
                    pointee,
                })
            }
            ParameterSemantic::Texture {
                metal_index,
                name,
                texture,
            } => {
                if texture.written && (stage != ShaderStage::Compute || texture.read_write) {
                    return Err("this kind of writable texture is not supported".to_string());
                }
                let name = super::glsl_shapes::identifier(&format!("{prefix}_tex_{name}"));
                let declaration = texture.declare(&name, false, texture_binding);
                let _ = writeln!(collected.declarations, "{declaration}");
                collected.bindings.push(ResourceBinding {
                    name: name.clone(),
                    kind: texture.kind.clone(),
                    metal_index: *metal_index,
                    gl_binding: texture_binding,
                    byte_size: None,
                });
                texture_binding += 1;
                Operand::Texture {
                    name,
                    texture: texture.clone(),
                }
            }
            ParameterSemantic::Sampler { metal_index, name } => {
                collected.bindings.push(ResourceBinding {
                    name: name.clone(),
                    kind: ResourceKind::Sampler,
                    metal_index: *metal_index,
                    gl_binding: sampler_binding,
                    byte_size: None,
                });
                sampler_binding += 1;
                Operand::Sampler
            }
        };
        emitter.operands.insert(id, operand);
    }
    Ok(())
}

/// Converts a declared input to the signed or float type the AIR code works with.
fn converted(wanted: &Shape, name: &str) -> String {
    match wanted {
        Shape::Scalar(Scalar::Bool) => format!("bool({name})"),
        Shape::Vector(Scalar::Bool, lanes) => per_lane(&wanted.glsl(), *lanes, |lane| format!("bool({name}[{lane}])")),
        _ => format!("{}({name})", wanted.glsl()),
    }
}

/// Declares varyings and color outputs; returns whether the shader writes depth.
fn declare_outputs(declarations: &mut String, interface: &AirEntryInterface) -> bool {
    let mut writes_depth = false;
    for output in &interface.outputs {
        match &output.role {
            OutputRole::Position | OutputRole::PointSize => {}
            OutputRole::Depth => writes_depth = true,
            OutputRole::Color(location) => {
                let _ = writeln!(
                    declarations,
                    "layout(location = {location}) out {};",
                    output.shape.declare(&format!("frag_color_{location}"))
                );
            }
            OutputRole::Varying { name, flat } => {
                let integer = output.shape.base().is_some_and(|base| !base.is_float());
                let qualifier = if *flat || integer { "flat " } else { "" };
                let _ = writeln!(declarations, "{qualifier}out {};", output.shape.declare(name));
            }
        }
    }
    writes_depth
}

/// Declares the word arrays behind the buffers, sized to what the shader reaches.
fn declare_buffers(
    buffers: &[Buffer],
    stage: ShaderStage,
    bindings: &mut Vec<ResourceBinding>,
) -> Result<String, String> {
    let mut output = String::new();
    for (position, buffer) in buffers.iter().enumerate() {
        let gl_binding = position as u32;
        let block = format!("{}Buf{}", stage_prefix(stage), buffer.metal_index);
        let name = &buffer.words.name;
        let byte_size = if stage == ShaderStage::Compute {
            let _ = writeln!(
                output,
                "layout(std430, binding = {gl_binding}) buffer {block} {{ uint {name}[]; }};"
            );
            None
        } else {
            let vectors = if buffer.indexed_at_run_time {
                LARGEST_UNIFORM_VECTORS
            } else {
                buffer.used_bytes.div_ceil(VECTOR_BYTES).max(1)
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
        });
    }
    Ok(output)
}
