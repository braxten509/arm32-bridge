//! Metal Shading Language (MSL) program translator emitting OpenGL ES 3.00 and 3.10 GLSL.
//!
//! Used by `compile_msl` in `metal_shaders/mod.rs` to translate every `vertex`, `fragment`, and
//! `kernel` entry point in an `MslProgram` into a `TranslatedFunction` with resource and vertex
//! attribute reflection. Uses `msl_scope`, `msl_statements`, `msl_types` and `glsl_shapes`.
//!
//! Main parts, in order: `translate_program`, per-entry translation, argument binding, stage
//! inputs and outputs, and the resource declarations.

use std::fmt::Write as _;

use super::air_values::literal_of_bytes;
use super::glsl_memory::{Offset, Words};
use super::glsl_shapes::{
    header, identifier, stage_prefix, struct_declaration, with_extensions, Scalar, Shape, TextureShape,
};
use super::msl_scope::{BufferUse, Term, TextureUse, Translator};
use super::msl_statements::{is_boolean, ReturnStyle, Writer};
use super::msl_types::{AddressSpace, MslAttribute, MslFunction, MslParameter, MslProgram, MslStruct};
use super::{
    ResourceBinding, ResourceKind, SamplerChoice, ShaderStage, TranslatedFunction, VertexAttribute, FIRST_INSTANCE,
    FIRST_VERTEX, GRID_GUARD_LINE, STORAGE_START,
};

/// Vectors in the largest uniform block every GLES 3 device accepts (16 KB).
const LARGEST_UNIFORM_VECTORS: u64 = 1024;
const VECTOR_BYTES: u64 = 16;
/// The most color targets a Metal pass has.
const COLOR_TARGETS: u32 = 8;

/// The declarations and reflection collected from the signature.
#[derive(Default)]
struct Interface {
    declarations: String,
    prologue: String,
    vertex_attributes: Vec<VertexAttribute>,
    bindings: Vec<ResourceBinding>,
    samplers: u32,
    /// Outputs of a vertex shader, or the fragment inputs that are not blended.
    corner_varyings: Vec<String>,
}

/// Translates all `vertex`, `fragment`, and `kernel` entry points; each result carries its name.
pub(crate) fn translate_program(
    program: &MslProgram,
) -> Result<Vec<(&str, Result<TranslatedFunction, String>)>, String> {
    let results: Vec<_> = program
        .functions
        .iter()
        .filter_map(|function| {
            let stage = function.stage?;
            Some((function.name.as_str(), translate_entry(program, function, stage)))
        })
        .collect();
    if results.is_empty() {
        return Err("MSL source contains no vertex, fragment, or kernel entry points".to_string());
    }
    Ok(results)
}

fn translate_entry(
    program: &MslProgram,
    entry: &MslFunction,
    stage: ShaderStage,
) -> Result<TranslatedFunction, String> {
    let mut translator = Translator::new(program, stage);
    let mut interface = Interface::default();
    let globals = global_constants(&mut translator, &mut interface.prologue)?;
    translator.scopes.push(Default::default());
    for parameter in &entry.parameters {
        bind_parameter(&mut translator, &mut interface, parameter)?;
    }
    let mut outputs_depth = false;
    let returns = declare_outputs(&mut translator, &mut interface, entry, &mut outputs_depth)?;
    let mut writer = Writer {
        output: String::new(),
        indent: 1,
        returns: &returns,
    };
    translator.statements(&mut writer, &entry.body)?;

    let mut start = interface.prologue.clone();
    if stage == ShaderStage::Compute {
        start.insert_str(0, &format!("    {GRID_GUARD_LINE}\n"));
    }
    for first in [FIRST_INSTANCE, FIRST_VERTEX] {
        if start.contains(first) || writer.output.contains(first) {
            let _ = writeln!(interface.declarations, "uniform highp int {first};");
        }
    }
    let resources = declare_resources(&translator, &mut interface.bindings)?;
    let structs: String = translator
        .structs
        .iter()
        .map(|(_, shape)| struct_declaration(shape))
        .collect();
    let glsl_source = format!(
        "{}{structs}{globals}{resources}{}{}\n{}void main() {{\n{}{}}}\n",
        header(stage),
        interface.declarations,
        translator.shared,
        translator.helpers,
        start,
        writer.output
    );
    Ok(TranslatedFunction {
        name: entry.name.clone(),
        stage,
        glsl_source: with_extensions(glsl_source),
        vertex_attributes: interface.vertex_attributes,
        bindings: interface.bindings,
        held: Vec::new(),
        argument_layouts: Vec::new(),
        shared_buffers: Vec::new(),
        outputs_depth,
        corner_varyings: interface.corner_varyings,
        constants: program.constants.iter().map(|item| item.constant.clone()).collect(),
    })
}

/// Declares program-scope constants; ones the translator cannot express only matter if used.
///
/// One that a function of the shader works out gets its value in the `prologue`.
fn global_constants(translator: &mut Translator<'_>, prologue: &mut String) -> Result<String, String> {
    let program = translator.program;
    for sampler in &program.samplers {
        let choice = SamplerChoice::Fixed(sampler.settings);
        translator.declare(&sampler.name, Term::Sampler(Some(choice)));
    }
    let mut output = String::new();
    for item in &program.constants {
        let shape = translator.resolve(&item.value_type)?;
        let value = literal_of_bytes(&shape, item.given.as_deref().unwrap_or_default());
        let name = identifier(&item.constant.name);
        let _ = writeln!(output, "const {} = {value};", shape.declare(&name));
        translator.declare(&item.constant.name, Term::value(name, shape));
    }
    let mut worked_out: Vec<String> = Vec::new();
    for global in &program.globals {
        let Some(initializer) = &global.initializer else {
            continue;
        };
        let Ok(shape) = translator.resolve(&global.value_type) else {
            continue;
        };
        let functions = translator.helpers.len();
        let Ok(value) = translator.value_as(initializer, &shape) else {
            translator.pending.clear();
            continue;
        };
        let name = identifier(&global.name);
        let mut words = value.split(|letter: char| !(letter.is_alphanumeric() || letter == '_'));
        if translator.helpers.len() > functions || words.any(|word| worked_out.iter().any(|known| known == word)) {
            let _ = writeln!(output, "{};", shape.declare(&name));
            let _ = writeln!(prologue, "    {name} = {value};");
            worked_out.push(name.clone());
        } else {
            let _ = writeln!(output, "const {} = {value};", shape.declare(&name));
        }
        translator.declare(&global.name, Term::value(name, shape));
    }
    Ok(output)
}

fn bind_parameter(
    translator: &mut Translator<'_>,
    interface: &mut Interface,
    parameter: &MslParameter,
) -> Result<(), String> {
    let stage = translator.stage;
    let prefix = stage_prefix(stage);
    let attributes = &parameter.attributes;
    let name = &parameter.name;
    if attributes.contains(&MslAttribute::StageIn) {
        return bind_stage_in(translator, interface, parameter);
    }
    for attribute in attributes {
        match attribute {
            MslAttribute::Buffer(index) => return bind_buffer(translator, parameter, *index),
            MslAttribute::Texture(index) => {
                let declared = translator.unaliased(&parameter.parameter_type);
                let texture = TextureShape::parse(&declared.name, &declared.template_arguments)
                    .ok_or_else(|| format!("texture type '{}' is not supported", declared.name))?;
                if texture.written && (stage != ShaderStage::Compute || texture.read_write) {
                    return Err("this kind of writable texture is not supported".to_string());
                }
                let glsl_name = identifier(&format!("{prefix}_tex_{name}"));
                translator.textures.push(TextureUse {
                    name: glsl_name.clone(),
                    metal_index: *index,
                    texture: texture.clone(),
                    compared: false,
                    sampled: false,
                    sampler: None,
                });
                translator.declare(
                    name,
                    Term::Texture {
                        name: glsl_name,
                        texture,
                    },
                );
                return Ok(());
            }
            MslAttribute::Sampler(index) => {
                interface.bindings.push(ResourceBinding {
                    name: name.clone(),
                    kind: ResourceKind::Sampler,
                    metal_index: *index,
                    gl_binding: interface.samplers,
                    byte_size: None,
                    sampler: SamplerChoice::Slot(*index),
                    compares: false,
                });
                interface.samplers += 1;
                translator.declare(name, Term::Sampler(Some(SamplerChoice::Slot(*index))));
                return Ok(());
            }
            _ => {}
        }
    }

    let shape = translator.resolve(&parameter.parameter_type)?;
    let builtin = attributes.iter().find_map(|attribute| {
        Some(match attribute {
            MslAttribute::VertexId => "gl_VertexID",
            // Metal counts copies from the first one asked for, OpenGL from zero.
            MslAttribute::InstanceId => "(gl_InstanceID + first_instance)",
            MslAttribute::BaseVertex => FIRST_VERTEX,
            MslAttribute::BaseInstance => FIRST_INSTANCE,
            MslAttribute::FrontFacing => "gl_FrontFacing",
            MslAttribute::PointCoord => "gl_PointCoord",
            MslAttribute::Position => "gl_FragCoord",
            MslAttribute::SampleId => "gl_SampleID",
            MslAttribute::SampleMask => "gl_SampleMaskIn[0]",
            MslAttribute::PrimitiveId => "gl_PrimitiveID",
            MslAttribute::ThreadsPerGrid => "(gl_NumWorkGroups * gl_WorkGroupSize)",
            MslAttribute::ThreadgroupsPerGrid => "gl_NumWorkGroups",
            MslAttribute::ThreadPositionInGrid => "gl_GlobalInvocationID",
            MslAttribute::ThreadgroupPositionInGrid => "gl_WorkGroupID",
            MslAttribute::ThreadPositionInThreadgroup => "gl_LocalInvocationID",
            MslAttribute::ThreadsPerThreadgroup => "gl_WorkGroupSize",
            MslAttribute::ThreadIndexInThreadgroup => "gl_LocalInvocationIndex",
            _ => return None,
        })
    });
    if let Some(builtin) = builtin {
        let vector = matches!(
            builtin,
            "gl_GlobalInvocationID"
                | "gl_WorkGroupID"
                | "gl_LocalInvocationID"
                | "gl_WorkGroupSize"
                | "gl_NumWorkGroups"
                | "(gl_NumWorkGroups * gl_WorkGroupSize)"
        );
        let source = if vector {
            let swizzle = ["x", "xy", "xyz"][(shape.lanes().clamp(1, 3) - 1) as usize];
            format!("{builtin}.{swizzle}")
        } else {
            builtin.to_string()
        };
        // A variable of its own, since a shader may change what it was given, as Unity's do.
        let variable = identifier(name);
        let declared = shape.declare(&variable);
        let _ = writeln!(interface.prologue, "    {declared} = {}({source});", shape.glsl());
        translator.declare(name, Term::variable(variable, shape));
        return Ok(());
    }
    let location = attributes.iter().find_map(|attribute| match attribute {
        MslAttribute::Attribute(location) => Some(*location),
        _ => None,
    });
    match location {
        Some(location) if stage == ShaderStage::Vertex => {
            let glsl_name = identifier(&format!("in_{name}"));
            vertex_attribute(interface, &glsl_name, location, &shape)?;
            translator.declare(name, Term::value(glsl_name, shape));
            Ok(())
        }
        None if stage == ShaderStage::Fragment => {
            let mut colors = attributes.iter();
            let color = colors.find_map(|attribute| match attribute {
                MslAttribute::Color(color) => Some(*color),
                _ => None,
            });
            let color =
                color.ok_or_else(|| format!("parameter '{name}' has a kind the translator does not support"))?;
            let last = last_color(&mut interface.declarations, color, &shape);
            translator.declare(name, Term::value(last, shape));
            Ok(())
        }
        _ => Err(format!("parameter '{name}' has a kind the translator does not support")),
    }
}

fn vertex_attribute(interface: &mut Interface, name: &str, location: u32, shape: &Shape) -> Result<(), String> {
    let base = shape
        .base()
        .filter(|_| !is_boolean(shape))
        .ok_or_else(|| format!("vertex attribute '{name}' must be a number or vector"))?;
    let _ = writeln!(
        interface.declarations,
        "layout(location = {location}) in {};",
        shape.declare(name)
    );
    interface.vertex_attributes.push(VertexAttribute {
        name: name.to_string(),
        location,
        components: shape.lanes() as u8,
        is_integer: !base.is_float(),
    });
    Ok(())
}

fn bind_buffer(translator: &mut Translator<'_>, parameter: &MslParameter, metal_index: u32) -> Result<(), String> {
    let compute = translator.stage == ShaderStage::Compute;
    let element = translator.pointed_at(&parameter.parameter_type)?;
    let buffer = translator.buffers.len();
    if translator.buffers.iter().any(|item| item.metal_index == metal_index) {
        return Err(format!("buffer index {metal_index} is used twice"));
    }
    let is_pointer = translator.unaliased(&parameter.parameter_type).is_pointer;
    translator.buffers.push(BufferUse {
        metal_index,
        words: Words {
            name: format!("{}_buffer{metal_index}", stage_prefix(translator.stage)),
            vectors: !compute,
            has_start: compute,
        },
        writable: compute && parameter.address_space == AddressSpace::Device && !parameter.is_const,
        used_bytes: 0,
        indexed_at_run_time: false,
        whole: (!is_pointer).then(|| element.size()),
    });
    let term = if is_pointer {
        Term::Pointer {
            buffer,
            offset: Offset::default(),
            element,
        }
    } else {
        Term::Place {
            buffer,
            offset: Offset::default(),
            shape: element,
        }
    };
    translator.declare(&parameter.name, term);
    Ok(())
}

/// Declares the members of a `[[stage_in]]` struct and gathers them back into one local.
fn bind_stage_in(
    translator: &mut Translator<'_>,
    interface: &mut Interface,
    parameter: &MslParameter,
) -> Result<(), String> {
    let shape = translator.resolve(&parameter.parameter_type)?;
    let Shape::Struct(fields) = &shape else {
        return Err("[[stage_in]] needs a struct".to_string());
    };
    let definition = struct_definition(
        translator.program,
        translator.unaliased(&parameter.parameter_type).name.as_str(),
    )?;
    let mut items = Vec::new();
    for (index, (field, (field_name, field_shape))) in definition.fields.iter().zip(&fields.fields).enumerate() {
        if translator.stage == ShaderStage::Vertex {
            let location = field
                .attributes
                .iter()
                .find_map(|attribute| match attribute {
                    MslAttribute::Attribute(location) => Some(*location),
                    _ => None,
                })
                .unwrap_or(index as u32);
            let input = identifier(&format!("in_{field_name}"));
            vertex_attribute(interface, &input, location, field_shape)?;
            items.push(input);
        } else if field.attributes.contains(&MslAttribute::Position) {
            items.push("gl_FragCoord".to_string());
        } else if let Some(MslAttribute::Color(color)) = field
            .attributes
            .iter()
            .find(|item| matches!(item, MslAttribute::Color(_)))
        {
            items.push(last_color(&mut interface.declarations, *color, field_shape));
        } else if field.attributes.contains(&MslAttribute::PointSize) {
            // Only the vertex stage has a use for it, and it is not handed on.
            items.push("0.0".to_string());
        } else {
            let varying = varying_name(&field.attributes, field_name);
            let flat = declare_varying(
                &mut interface.declarations,
                "in",
                &field.attributes,
                field_shape,
                &varying,
            )?;
            if flat {
                interface.corner_varyings.push(varying.clone());
            }
            items.push(varying);
        }
    }
    let glsl_name = identifier(&parameter.name);
    let _ = writeln!(
        interface.prologue,
        "    {} = {}({});",
        shape.declare(&glsl_name),
        shape.glsl(),
        items.join(", ")
    );
    translator.declare(&parameter.name, Term::variable(glsl_name, shape));
    Ok(())
}

fn struct_definition<'p>(program: &'p MslProgram, name: &str) -> Result<&'p MslStruct, String> {
    program
        .structs
        .iter()
        .find(|item| item.name == name)
        .ok_or_else(|| format!("struct '{name}' is not declared"))
}

/// The name that links a vertex output to a fragment input.
fn varying_name(attributes: &[MslAttribute], field_name: &str) -> String {
    let tag = attributes.iter().find_map(|attribute| match attribute {
        MslAttribute::User(tag) if !tag.is_empty() => Some(tag.as_str()),
        _ => None,
    });
    identifier(&match tag {
        Some(tag) => format!("v_user_{tag}"),
        None => format!("v_{field_name}"),
    })
}

/// Declares a value passed between the stages, and tells whether it is taken from one corner.
fn declare_varying(
    declarations: &mut String,
    direction: &str,
    attributes: &[MslAttribute],
    shape: &Shape,
    name: &str,
) -> Result<bool, String> {
    let base = shape
        .base()
        .filter(|_| !is_boolean(shape))
        .ok_or_else(|| format!("stage value '{name}' must be a number or vector"))?;
    let flat = attributes.contains(&MslAttribute::Flat) || !base.is_float();
    let qualifier = if flat { "flat " } else { "" };
    let _ = writeln!(declarations, "{qualifier}{direction} {};", shape.declare(name));
    Ok(flat)
}

/// Declares the outputs named by the return type and says where `return` puts them.
fn declare_outputs(
    translator: &mut Translator<'_>,
    interface: &mut Interface,
    entry: &MslFunction,
    outputs_depth: &mut bool,
) -> Result<ReturnStyle, String> {
    let stage = translator.stage;
    if entry.return_type.name == "void" {
        return Ok(ReturnStyle::Entry {
            shape: None,
            targets: Vec::new(),
        });
    }
    if stage == ShaderStage::Compute {
        return Err("a kernel cannot return a value".to_string());
    }
    let shape = translator.resolve(&entry.return_type)?;
    let mut targets = Vec::new();
    if let Shape::Struct(fields) = &shape {
        let definition = struct_definition(
            translator.program,
            translator.unaliased(&entry.return_type).name.as_str(),
        )?;
        for (index, (field, (field_name, field_shape))) in definition.fields.iter().zip(&fields.fields).enumerate() {
            let target = if stage == ShaderStage::Vertex {
                if field.attributes.contains(&MslAttribute::Position) {
                    "gl_Position".to_string()
                } else if field.attributes.contains(&MslAttribute::PointSize) {
                    "gl_PointSize".to_string()
                } else if field.attributes.contains(&MslAttribute::ClipDistance) {
                    let count = match field_shape {
                        Shape::Array(_, count) => *count,
                        _ => 1,
                    };
                    let _ = writeln!(interface.declarations, "out highp float gl_ClipDistance[{count}];");
                    "gl_ClipDistance".to_string()
                } else {
                    let varying = varying_name(&field.attributes, field_name);
                    declare_varying(
                        &mut interface.declarations,
                        "out",
                        &field.attributes,
                        field_shape,
                        &varying,
                    )?;
                    interface.corner_varyings.push(varying.clone());
                    varying
                }
            } else if field.attributes.contains(&MslAttribute::Depth) {
                *outputs_depth = true;
                "gl_FragDepth".to_string()
            } else if field.attributes.contains(&MslAttribute::SampleMask) {
                "gl_SampleMask[0]".to_string()
            } else {
                let location = field
                    .attributes
                    .iter()
                    .find_map(|attribute| match attribute {
                        MslAttribute::Color(location) => Some(*location),
                        _ => None,
                    })
                    .unwrap_or(index as u32);
                color_output(&mut interface.declarations, location, field_shape)
            };
            targets.push((Some(field_name.clone()), target));
        }
    } else if stage == ShaderStage::Vertex {
        targets.push((None, "gl_Position".to_string()));
    } else {
        targets.push((None, color_output(&mut interface.declarations, 0, &shape)));
    }
    Ok(ReturnStyle::Entry {
        shape: Some(shape),
        targets,
    })
}

/// The color that is in the picture already, read from the same place the new one goes to.
fn last_color(declarations: &mut String, location: u32, shape: &Shape) -> String {
    let name = format!("frag_color_{location}");
    let whole = Shape::of(shape.base().unwrap_or(Scalar::Float), 4);
    let line = format!("layout(location = {location}) inout {};\n", whole.declare(&name));
    if !declarations.contains(&line) {
        declarations.push_str(&line);
    }
    let lanes = ["x", "xy", "xyz", "xyzw"][(shape.lanes().clamp(1, 4) - 1) as usize];
    format!("{}({name}.{lanes})", shape.glsl())
}

fn color_output(declarations: &mut String, location: u32, shape: &Shape) -> String {
    let name = format!("frag_color_{location}");
    let read = format!(
        ") inout {}",
        Shape::of(shape.base().unwrap_or(Scalar::Float), 4).declare(&name)
    );
    if declarations.contains(&read) {
        // One that is read as well always has four lanes.
        return format!(
            "{name}.{}",
            ["x", "xy", "xyz", "xyzw"][(shape.lanes().clamp(1, 4) - 1) as usize]
        );
    }
    let declared = shape.declare(&name);
    // A game sends an output nobody wants to a target no pass can have.
    let _ = if location < COLOR_TARGETS {
        writeln!(declarations, "layout(location = {location}) out {declared};")
    } else {
        writeln!(declarations, "{declared};")
    };
    name
}

/// Declares textures and the word arrays behind buffers, sized to what the shader reaches.
fn declare_resources(translator: &Translator<'_>, bindings: &mut Vec<ResourceBinding>) -> Result<String, String> {
    let mut output = String::new();
    for (position, texture) in translator.textures.iter().enumerate() {
        let gl_binding = position as u32;
        let declaration = texture.texture.declare(&texture.name, texture.compared, gl_binding);
        let _ = writeln!(output, "{declaration}");
        bindings.push(ResourceBinding {
            name: texture.name.clone(),
            kind: texture.texture.kind.clone(),
            metal_index: texture.metal_index,
            gl_binding,
            byte_size: None,
            sampler: texture.sampler.unwrap_or(SamplerChoice::Slot(texture.metal_index)),
            compares: texture.compared,
        });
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
