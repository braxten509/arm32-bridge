//! Apple AIR decoded bitcode to OpenGL ES 3.00 and 3.10 GLSL entry-point coordinator.
//!
//! Used by `compile_metallib` in `metal_shaders/mod.rs` to turn an `AirModule` and entry point
//! name into a `TranslatedFunction` with resource and vertex attribute reflection. Uses
//! `air_held`, `air_metadata`, `air_samplers`, `air_values`, `air_instructions`, `air_memory`, `glsl_memory`,
//! `glsl_shapes` and `bitcode_model`.
//!
//! Main parts, in order: `translate_air_entry`, the constants set up before `main`, texture
//! declarations, entry function lookup, argument binding with the interface declarations, output declarations, and buffer block declarations.

use std::fmt::Write as _;

use super::air_corners::outputs_by_corner;
use super::air_held::declare_written;
use super::air_instructions::emit_function_body;
use super::air_memory::THREADGROUP_ADDRESS_SPACE;
use super::air_metadata::{
    extract_entry_interface, function_constants, AirEntryInterface, OutputRole, ParameterSemantic,
};
use super::air_operators::per_lane;
use super::air_pointer_selects::without_pointer_selects;
use super::air_samplers::TextureUse;
use super::air_values::{Buffer, Emitter, Operand, Pointer};
use super::bitcode_model::{AirFunction, AirModule, AirType};
use super::glsl_memory::{Offset, Words};
use super::glsl_shapes::{header, stage_prefix, straight_value, with_extensions, Scalar, Shape};
use super::glsl_textures::count_name;
use super::reflection::{reflect_buffer, reflect_sampler, reflect_texture, ReflectedArgument};
use super::{
    ArgumentLayout, ConstantValues, ResourceBinding, ResourceKind, SamplerChoice, ShaderStage, TranslatedFunction,
    VertexAttribute, FIRST_INSTANCE, FIRST_VERTEX, GRID_GUARD_LINE, SHARED_WORDS, STORAGE_START,
};

/// Vectors in the largest uniform block every GLES 3 device accepts (16 KB).
const LARGEST_UNIFORM_VECTORS: u64 = 1024;
const VECTOR_BYTES: u64 = 16;

/// The declarations and reflection collected from the arguments.
#[derive(Default)]
struct Interface {
    declarations: String,
    vertex_attributes: Vec<VertexAttribute>,
    bindings: Vec<ResourceBinding>,
    reflected_arguments: Vec<ReflectedArgument>,
    /// The fragment inputs that are not blended.
    flat_inputs: Vec<String>,
}

/// Translates a decoded Apple AIR entry point into OpenGL ES 3.00 or 3.10 GLSL.
pub(crate) fn translate_air_entry(
    module: &AirModule,
    entry_name: &str,
    stage: ShaderStage,
    constants: &ConstantValues,
) -> Result<TranslatedFunction, String> {
    let rewritten = without_pointer_selects(module, entry_name);
    let module = rewritten.as_ref().unwrap_or(module);
    let function = find_entry_function(module, entry_name)
        .ok_or_else(|| format!("AIR bitcode missing function definition for '{entry_name}'"))?;
    let interface = extract_entry_interface(module, function, stage)?;
    let mut emitter = Emitter::new(module, function, stage, constants);
    let mut collected = Interface::default();
    bind_arguments(&mut emitter, &mut collected, &interface)?;
    let outputs_depth = declare_outputs(&mut collected.declarations, &interface);
    emit_function_body(&mut emitter, &interface.outputs)?;
    let mut main = format!("{}{}", emitter.locals, emitter.body);
    let mut set_up = String::new();
    if emitter.needs_set_up {
        set_up = constant_set_up(&mut emitter)?;
        if !set_up.is_empty() {
            main.insert_str(0, "    set_up_constants();\n");
        }
    }
    if stage == ShaderStage::Compute {
        main.insert_str(0, &format!("    {GRID_GUARD_LINE}\n"));
    }
    collected.bindings.append(&mut emitter.written);
    declare_textures(&emitter.texture_uses, &mut collected);
    for name in [FIRST_INSTANCE, FIRST_VERTEX] {
        if main.contains(name) {
            let _ = writeln!(collected.declarations, "uniform highp int {name};");
        }
    }
    let blocks = declare_buffers(&emitter.buffers, stage, &mut collected.bindings)?;
    let glsl_source = format!(
        "{}{}{}{blocks}{}\n{set_up}void main() {{\n{main}}}\n",
        header(stage),
        emitter.struct_declarations(),
        emitter.globals,
        collected.declarations,
    );
    Ok(TranslatedFunction {
        name: entry_name.to_string(),
        stage,
        glsl_source: with_extensions(glsl_source),
        vertex_attributes: collected.vertex_attributes,
        bindings: collected.bindings,
        reflected_arguments: collected.reflected_arguments,
        held: emitter.held,
        argument_layouts: emitter
            .buffers
            .iter()
            .filter_map(|buffer| Some((buffer.metal_index, buffer.layout.clone()?)))
            .collect(),
        shared_buffers: emitter
            .buffers
            .iter()
            .filter(|buffer| buffer.shared && buffer.fixed_bytes.is_none())
            .map(|buffer| buffer.metal_index)
            .collect(),
        outputs_depth,
        corner_varyings: if stage == ShaderStage::Vertex {
            outputs_by_corner(module, function, &interface)
        } else {
            collected.flat_inputs
        },
        constants: function_constants(module)
            .into_iter()
            .map(|(_, constant)| constant)
            .collect(),
        stage_in: None,
    })
}

/// The code that computes the library's own constants, as a function for `main` to call first.
///
/// Apple's compiler puts it in functions without arguments or answer that run before any shader.
/// Without any, the values the constants start with are the final ones.
fn constant_set_up<'a>(emitter: &mut Emitter<'a>) -> Result<String, String> {
    let module: &'a AirModule = emitter.module;
    let entry: &'a AirFunction = emitter.function;
    let (mut parts, mut calls) = (String::new(), String::new());
    for (index, set_up) in module.functions.iter().enumerate() {
        let computes_constants = !set_up.is_declaration
            && set_up.parameter_types.is_empty()
            && matches!(module.type_at(set_up.return_type), AirType::Void)
            && !std::ptr::eq(set_up, entry);
        if !computes_constants {
            continue;
        }
        emitter.turn_to(set_up);
        emit_function_body(emitter, &[])?;
        let (locals, body) = emitter.turn_to(set_up);
        let _ = writeln!(parts, "void set_up_constants_{index}() {{\n{locals}{body}}}");
        let _ = writeln!(calls, "    set_up_constants_{index}();");
    }
    if calls.is_empty() {
        return Ok(calls);
    }
    Ok(format!("{parts}void set_up_constants() {{\n{calls}}}\n"))
}

/// Declares one uniform for every way a texture is looked at.
fn declare_textures(uses: &[TextureUse], collected: &mut Interface) {
    for (position, item) in uses.iter().enumerate() {
        let gl_binding = position as u32;
        let declaration = item.texture.declare(&item.name, item.compares, gl_binding);
        let _ = writeln!(collected.declarations, "{declaration}");
        if item.counts_levels {
            let counted = count_name(&item.name, &item.texture.kind);
            let _ = writeln!(collected.declarations, "uniform highp int {counted};");
        }
        collected.bindings.push(ResourceBinding {
            name: item.name.clone(),
            kind: item.texture.kind.clone(),
            metal_index: item.metal_index,
            gl_binding,
            byte_size: None,
            sampler: item.sampler,
            compares: item.compares,
        });
    }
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
                } else if shape
                    .base()
                    .is_some_and(|base| !base.is_float() && base != Scalar::Bool)
                {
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
            ParameterSemantic::Varying {
                name,
                flat,
                straight,
                shape,
            } => {
                let integer = shape.base().is_some_and(|base| !base.is_float());
                let qualifier = if *flat || integer { "flat " } else { "" };
                let _ = writeln!(collected.declarations, "{qualifier}in {};", shape.declare(name));
                if !qualifier.is_empty() {
                    collected.flat_inputs.push(name.clone());
                }
                let read = if *straight && qualifier.is_empty() {
                    straight_value(&mut collected.declarations, name)
                } else {
                    name.clone()
                };
                Operand::Value(converted(&emitter.shape(type_index)?, &read))
            }
            ParameterSemantic::LastColor { location, shape } => {
                emitter.read_colors.push(*location);
                let name = format!("frag_color_{location}");
                let whole = Shape::of(shape.base().unwrap_or(Scalar::Float), 4);
                let _ = writeln!(
                    collected.declarations,
                    "layout(location = {location}) inout {};",
                    whole.declare(&name)
                );
                let lanes = ["x", "xy", "xyz", "xyzw"][(shape.lanes().clamp(1, 4) - 1) as usize];
                Operand::Value(converted(&emitter.shape(type_index)?, &format!("{name}.{lanes}")))
            }
            ParameterSemantic::Buffer {
                metal_index,
                name,
                buffer_size,
                arg_size,
                arg_alignment,
                writable,
                layout,
            } => {
                let shared = matches!(
                    module.type_at(type_index),
                    AirType::Pointer { address_space, .. } if *address_space == THREADGROUP_ADDRESS_SPACE
                );
                let fixed_bytes = shared.then_some(*buffer_size).flatten().map(u64::from);
                // Two arguments at one index see the same memory, so they share its block.
                let known = emitter
                    .buffers
                    .iter()
                    .position(|buffer| buffer.metal_index == *metal_index && buffer.shared == shared);
                let buffer = match known {
                    Some(index) => {
                        let entry = &mut emitter.buffers[index];
                        entry.fixed_bytes = match (entry.fixed_bytes, fixed_bytes) {
                            (Some(previous), Some(next)) => Some(previous.max(next)),
                            _ => None,
                        };
                        index
                    }
                    None => {
                        let mut entry = new_buffer(stage, *metal_index, shared, layout.clone());
                        entry.fixed_bytes = fixed_bytes;
                        emitter.buffers.push(entry);
                        emitter.buffers.len() - 1
                    }
                };
                let pointee = match module.type_at(type_index) {
                    AirType::Pointer { pointee, .. } => *pointee,
                    _ => return Err("buffer argument is not a pointer".to_string()),
                };
                let pointee_shape = pointee.and_then(|target| emitter.shape(target).ok());
                collected.reflected_arguments.push(reflect_buffer(
                    name.clone(),
                    *metal_index,
                    shared,
                    *writable,
                    pointee_shape.as_ref(),
                    *arg_size,
                    *arg_alignment,
                ));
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
                collected
                    .reflected_arguments
                    .push(reflect_texture(name.clone(), *metal_index, texture, 1));
                let name = super::glsl_shapes::identifier(&format!("{prefix}_tex_{name}"));
                // Pictures the shader writes have places of their own; others are declared as used.
                if texture.written {
                    declare_written(emitter, &name, texture, *metal_index)?;
                }
                Operand::Texture {
                    name,
                    texture: texture.clone(),
                    metal_index: *metal_index,
                }
            }
            ParameterSemantic::Sampler { metal_index, name } => {
                collected
                    .reflected_arguments
                    .push(reflect_sampler(name.clone(), *metal_index, 1));
                collected.bindings.push(ResourceBinding {
                    name: name.clone(),
                    kind: ResourceKind::Sampler,
                    metal_index: *metal_index,
                    gl_binding: sampler_binding,
                    byte_size: None,
                    sampler: SamplerChoice::Slot(*metal_index),
                    compares: false,
                });
                sampler_binding += 1;
                Operand::Sampler(*metal_index)
            }
        };
        emitter.operands.insert(id, operand);
    }
    Ok(())
}

/// A Metal buffer the shader reads, before anything is known of what it reaches.
pub(crate) fn new_buffer(stage: ShaderStage, metal_index: u32, shared: bool, layout: Option<ArgumentLayout>) -> Buffer {
    let compute = stage == ShaderStage::Compute;
    let kind = if shared { "shared" } else { "buffer" };
    Buffer {
        metal_index,
        words: Words {
            name: format!("{}_{kind}{metal_index}", stage_prefix(stage)),
            vectors: !compute,
            has_start: compute && !shared,
        },
        used_bytes: 0,
        indexed_at_run_time: false,
        shared,
        fixed_bytes: None,
        layout,
    }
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
            OutputRole::Position | OutputRole::PointSize | OutputRole::SampleMask => {}
            OutputRole::ClipDistance => {
                let count = match &output.shape {
                    Shape::Array(_, count) => *count,
                    _ => 1,
                };
                let _ = writeln!(declarations, "out highp float gl_ClipDistance[{count}];");
            }
            OutputRole::Depth => writes_depth = true,
            // A color that is also read is declared once, with the arguments.
            OutputRole::Color(location) if declarations.contains(&format!(" frag_color_{location};")) => {}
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
    for buffer in buffers.iter().filter(|buffer| buffer.shared) {
        let (name, index) = (&buffer.words.name, buffer.metal_index);
        match buffer.fixed_bytes {
            Some(bytes) => {
                let words = bytes.div_ceil(4).max(1);
                let _ = writeln!(output, "shared uint {name}[{words}];");
            }
            None => {
                let _ = writeln!(output, "shared uint {name}[{SHARED_WORDS}{index}];");
            }
        }
    }
    let given = buffers.iter().filter(|buffer| !buffer.shared);
    for (position, buffer) in given.enumerate() {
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
            sampler: SamplerChoice::Unsampled,
            compares: false,
        });
    }
    Ok(output)
}
