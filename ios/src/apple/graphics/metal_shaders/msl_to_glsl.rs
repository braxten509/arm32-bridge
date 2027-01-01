//! Metal Shading Language (MSL) program translator emitting OpenGL ES 3.00 and 3.10 GLSL.
//!
//! Used by `compile_msl` in `metal_shaders/mod.rs` to translate every `vertex`, `fragment`, and
//! `kernel` entry point in an `MslProgram` into a `TranslatedFunction` with resource and vertex
//! attribute reflection. Uses `msl_scope`, `msl_statements`, `msl_types` and `glsl_shapes`.
//!
//! Main parts, in order: `translate_program`, per-entry translation, argument binding, stage
//! inputs and outputs, and the resource declarations.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use super::glsl_memory::{Offset, Words};
use super::glsl_shapes::{
    header, identifier, stage_prefix, straight_value, struct_declaration, with_extensions, Shape, TextureShape,
};
use super::glsl_textures::CUBE_DIRECTION;
use super::msl_pointers::collect_mutated_names;
use super::msl_resources::{
    bind_threadgroup, declare_outputs, declare_resources, declare_varying, has_trailing_runtime_array,
    is_function_table, last_color, next_threadgroup_slot, prepare_globals, select_used_globals, struct_definition,
    threadgroup_slot, varying_name, PreparedGlobals,
};
use super::msl_scope::{BufferUse, Term, TextureUse, Translator};
use super::msl_statements::{is_boolean, Writer};
use super::msl_types::{AddressSpace, MslAttribute, MslFunction, MslParameter, MslProgram};
use super::reflection::{reflect_buffer, reflect_sampler, reflect_texture, ReflectedArgument};
use super::{
    ResourceBinding, ResourceKind, SamplerChoice, ShaderStage, TranslatedFunction, VertexAttribute, FIRST_INSTANCE,
    FIRST_VERTEX, GRID_GUARD_LINE, TARGET_LAYER, TARGET_VIEWPORT,
};

/// The declarations and reflection collected from the signature.
#[derive(Default)]
struct Interface {
    declarations: String,
    prologue: String,
    vertex_attributes: Vec<VertexAttribute>,
    bindings: Vec<ResourceBinding>,
    reflected_arguments: Vec<ReflectedArgument>,
    samplers: u32,
    /// Outputs of a vertex shader, or the fragment inputs that are not blended.
    corner_varyings: Vec<String>,
    /// Threadgroup slots already reserved or assigned in this entry point.
    used_threadgroup_slots: HashSet<u32>,
    /// Number of parameters explicitly referencing each `[[threadgroup(n)]]` slot.
    shared_slot_counts: HashMap<u32, usize>,
}

/// Translates all `vertex`, `fragment`, and `kernel` entry points; each result carries its name.
pub(crate) fn translate_program(
    program: &MslProgram,
) -> Result<Vec<(&str, Result<TranslatedFunction, String>)>, String> {
    let prepared = prepare_globals(program)?;
    let results: Vec<_> = program
        .functions
        .iter()
        .filter_map(|function| {
            let stage = function.stage?;
            Some((
                function.name.as_str(),
                translate_entry(program, function, stage, &prepared),
            ))
        })
        .collect();
    // A library may hold only functions that other libraries or tables call.
    if results.is_empty() && program.functions.is_empty() {
        return Err("MSL source contains no vertex, fragment, or kernel entry points".to_string());
    }
    Ok(results)
}

fn translate_entry(
    program: &MslProgram,
    entry: &MslFunction,
    stage: ShaderStage,
    prepared: &PreparedGlobals,
) -> Result<TranslatedFunction, String> {
    translate_entry_with_storage(program, entry, stage, prepared, &HashSet::new())
}

fn translate_entry_with_storage(
    program: &MslProgram,
    entry: &MslFunction,
    stage: ShaderStage,
    prepared: &PreparedGlobals,
    storage_buffers: &HashSet<u32>,
) -> Result<TranslatedFunction, String> {
    let mut translator = Translator::new(program, stage);
    translator.storage_buffers = storage_buffers.clone();
    translator.mutated_names = collect_mutated_names(&entry.body);
    translator.program_globals = Some(&prepared.scope);
    if !prepared.structs.is_empty() {
        translator.structs = prepared.structs.clone();
    }
    if !prepared.helpers.is_empty() {
        translator.helpers = prepared.helpers.clone();
        translator.emitted_helpers = prepared.emitted_helpers.clone();
    }
    let mut interface = Interface::default();
    for parameter in &entry.parameters {
        if let Some(slot) = threadgroup_slot(&parameter.attributes) {
            interface.used_threadgroup_slots.insert(slot);
            *interface.shared_slot_counts.entry(slot).or_insert(0) += 1;
        }
    }
    translator.scopes.push(Default::default());
    for parameter in &entry.parameters {
        bind_parameter(&mut translator, &mut interface, parameter)?;
    }
    let mut outputs_depth = false;
    let returns = declare_outputs(
        &mut translator,
        &mut interface.declarations,
        &mut interface.corner_varyings,
        entry,
        &mut outputs_depth,
    )?;
    let mut writer = Writer {
        output: String::new(),
        indent: 1,
        returns: &returns,
    };
    translator.statements(&mut writer, &entry.body)?;
    for buffer in &translator.buffers {
        if !buffer.is_storage {
            let used_vectors = buffer.used_bytes.div_ceil(16).max(1);
            let whole_vectors = buffer.whole.map(|bytes| bytes.div_ceil(16)).unwrap_or(0);
            let exceeds_ubo = used_vectors > 1024 || (buffer.indexed_at_run_time && whole_vectors > 1024);
            let dynamic_runtime_buffer = buffer.indexed_at_run_time && buffer.whole.is_none();
            if exceeds_ubo || dynamic_runtime_buffer {
                translator.needs_storage.insert(buffer.metal_index);
            }
        }
    }
    if !translator.needs_storage.is_empty() && storage_buffers.is_empty() {
        return translate_entry_with_storage(program, entry, stage, prepared, &translator.needs_storage);
    }

    let (globals, global_prologue) = select_used_globals(
        &prepared.entries,
        &[
            &interface.declarations,
            &interface.prologue,
            &translator.helpers,
            &writer.output,
        ],
    );
    let mut start = String::with_capacity(global_prologue.len() + interface.prologue.len() + 48);
    if stage == ShaderStage::Compute {
        let _ = writeln!(start, "    {GRID_GUARD_LINE}");
    }
    start.push_str(&global_prologue);
    start.push_str(&interface.prologue);
    for uniform_name in [FIRST_INSTANCE, FIRST_VERTEX, TARGET_LAYER, TARGET_VIEWPORT] {
        if start.contains(uniform_name) || writer.output.contains(uniform_name) {
            let _ = writeln!(interface.declarations, "uniform highp int {uniform_name};");
        }
    }
    let resources = declare_resources(&translator, &mut interface.bindings)?;
    let structs: String = translator
        .structs
        .iter()
        .map(|(_, shape)| struct_declaration(shape))
        .collect();
    let cube_helper = if translator.needs_cube_direction {
        CUBE_DIRECTION
    } else {
        ""
    };
    let glsl_source = format!(
        "{}{structs}{globals}{resources}{}{}\n{cube_helper}{}void main() {{\n{}{}}}\n",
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
        reflected_arguments: interface.reflected_arguments,
        held: translator.held,
        argument_layouts: translator.argument_layouts,
        shared_buffers: translator
            .buffers
            .iter()
            .filter(|buffer| buffer.shared && buffer.whole.is_none())
            .map(|buffer| buffer.metal_index)
            .collect(),
        outputs_depth,
        corner_varyings: interface.corner_varyings,
        constants: program.constants.iter().map(|item| item.constant.clone()).collect(),
        stage_in: None,
    })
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
    if is_function_table(&translator.unaliased(&parameter.parameter_type).name) {
        return bind_table(translator, interface, parameter);
    }
    if attributes.contains(&MslAttribute::StageIn) {
        return bind_stage_in(translator, interface, parameter);
    }
    let explicit_shared = threadgroup_slot(attributes);
    if parameter.address_space == AddressSpace::Threadgroup || explicit_shared.is_some() {
        let slot = next_threadgroup_slot(&mut interface.used_threadgroup_slots, explicit_shared);
        let aliased =
            explicit_shared.is_some_and(|index| interface.shared_slot_counts.get(&index).copied().unwrap_or(0) > 1);
        return bind_threadgroup(
            translator,
            &mut interface.prologue,
            &mut interface.reflected_arguments,
            parameter,
            slot,
            aliased,
        );
    }
    for attribute in attributes {
        match attribute {
            MslAttribute::Buffer(index) => return bind_buffer(translator, interface, parameter, *index),
            MslAttribute::Texture(index) => {
                let declared = translator.unaliased(&parameter.parameter_type).clone();
                let mut dimensions = parameter.parameter_type.dimensions.clone();
                if dimensions.is_empty() {
                    dimensions = declared.dimensions.clone();
                }
                let texture = TextureShape::parse(&declared.name, &declared.template_arguments)
                    .ok_or_else(|| format!("texture type '{}' is not supported", declared.name))?;
                let count = translator.list_length(&dimensions)?;
                interface
                    .reflected_arguments
                    .push(reflect_texture(name.clone(), *index, &texture, count));
                if !dimensions.is_empty() {
                    return translator.bind_texture_list(name, *index, texture, &dimensions);
                }
                let glsl_name = identifier(&format!("{prefix}_tex_{name}"));
                translator.textures.push(TextureUse {
                    name: glsl_name.clone(),
                    metal_index: *index,
                    texture: texture.clone(),
                    compared: false,
                    sampled: false,
                    used: false,
                    reads_image: false,
                    writes_image: false,
                    atomic_image: false,
                    sampler: None,
                    compare_sampler: None,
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
                let declared = translator.unaliased(&parameter.parameter_type).clone();
                let mut dimensions = parameter.parameter_type.dimensions.clone();
                if dimensions.is_empty() {
                    dimensions = declared.dimensions.clone();
                }
                let count = translator.list_length(&dimensions)?;
                interface
                    .reflected_arguments
                    .push(reflect_sampler(name.clone(), *index, count));
                if !dimensions.is_empty() {
                    return translator.bind_sampler_list(
                        name,
                        *index,
                        &dimensions,
                        &mut interface.bindings,
                        &mut interface.samplers,
                    );
                }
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
            MslAttribute::RenderTargetArrayIndex => TARGET_LAYER,
            MslAttribute::ViewportArrayIndex => TARGET_VIEWPORT,
            // Without the region's buffer, the region is the one nothing has set.
            MslAttribute::GridOrigin | MslAttribute::GridSize => "uvec3(0u)",
            MslAttribute::ThreadsPerGrid => "(gl_NumWorkGroups * gl_WorkGroupSize)",
            MslAttribute::ThreadgroupsPerGrid => "gl_NumWorkGroups",
            MslAttribute::ThreadPositionInGrid => "gl_GlobalInvocationID",
            MslAttribute::ThreadgroupPositionInGrid => "gl_WorkGroupID",
            MslAttribute::ThreadPositionInThreadgroup => "gl_LocalInvocationID",
            MslAttribute::ThreadsPerThreadgroup => "gl_WorkGroupSize",
            MslAttribute::DispatchThreadsPerThreadgroup => "metal_asked_group",
            MslAttribute::ThreadIndexInThreadgroup => "gl_LocalInvocationIndex",
            MslAttribute::ThreadIndexInSimdgroup => "metal_simd_lane",
            MslAttribute::ThreadsPerSimdgroup => "metal_simd_size",
            MslAttribute::SimdgroupIndexInThreadgroup => "metal_simd_group",
            MslAttribute::SimdgroupsPerThreadgroup => "metal_simd_groups",
            MslAttribute::ThreadExecutionWidth => "metal_simd_size",
            MslAttribute::ThreadIndexInQuadgroup => "(metal_simd_lane & 3u)",
            MslAttribute::QuadgroupIndexInThreadgroup => {
                "(metal_simd_group * max(metal_simd_size / 4u, 1u) + metal_simd_lane / 4u)"
            }
            MslAttribute::QuadgroupsPerThreadgroup => "(metal_simd_groups * max(metal_simd_size / 4u, 1u))",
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
                | "metal_asked_group"
                | "gl_NumWorkGroups"
                | "(gl_NumWorkGroups * gl_WorkGroupSize)"
                | "uvec3(0u)"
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
            if let Some(color) = attributes.iter().find_map(|attribute| match attribute {
                MslAttribute::Color(color) => Some(*color),
                _ => None,
            }) {
                let last = last_color(&mut interface.declarations, color, &shape);
                translator.declare(name, Term::value(last, shape));
                return Ok(());
            }
            if attributes
                .iter()
                .any(|attribute| matches!(attribute, MslAttribute::User(_)))
            {
                let varying = varying_name(attributes, name);
                let flat = declare_varying(&mut interface.declarations, "in", attributes, &shape, &varying)?;
                if flat {
                    interface.corner_varyings.push(varying.clone());
                } else if attributes.contains(&MslAttribute::Straight) {
                    let value = straight_value(&mut interface.declarations, &varying);
                    translator.declare(name, Term::value(value, shape));
                    return Ok(());
                }
                translator.declare(name, Term::value(varying, shape));
                return Ok(());
            }
            Err(format!("parameter '{name}' has a kind the translator does not support"))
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

fn bind_buffer(
    translator: &mut Translator<'_>,
    interface: &mut Interface,
    parameter: &MslParameter,
    metal_index: u32,
) -> Result<(), String> {
    let declared_name = translator.unaliased(&parameter.parameter_type).name.clone();
    if translator.is_argument_struct(&declared_name) {
        translator.bind_argument_buffer(parameter, metal_index)?;
        let layout = translator.argument_layouts.last().map(|(_, layout)| layout);
        interface.reflected_arguments.push(reflect_buffer(
            parameter.name.clone(),
            metal_index,
            false,
            false,
            None,
            layout.map(|layout| layout.bytes as u32),
            layout.map(|layout| layout.alignment as u32),
        ));
        return Ok(());
    }
    let compute = translator.stage == ShaderStage::Compute;
    let is_storage = compute || translator.storage_buffers.contains(&metal_index);
    let element = translator.pointed_at(&parameter.parameter_type)?;
    let buffer = translator.buffers.len();
    if translator
        .buffers
        .iter()
        .any(|item| !item.shared && item.metal_index == metal_index)
    {
        return Err(format!("buffer index {metal_index} is used twice"));
    }
    let is_pointer = parameter.parameter_type.is_pointer || translator.unaliased(&parameter.parameter_type).is_pointer;
    let writable = parameter.address_space == AddressSpace::Device && !parameter.is_const;
    let shared = parameter.address_space == AddressSpace::Threadgroup;
    interface.reflected_arguments.push(reflect_buffer(
        parameter.name.clone(),
        metal_index,
        shared,
        writable,
        Some(&element),
        None,
        None,
    ));
    let runtime_sized = parameter.address_space == AddressSpace::Device && has_trailing_runtime_array(&element);
    translator.buffers.push(BufferUse {
        metal_index,
        words: Words {
            name: format!("{}_buffer{metal_index}", stage_prefix(translator.stage)),
            vectors: !is_storage,
            has_start: is_storage,
        },
        writable,
        is_storage,
        shared: false,
        used_bytes: 0,
        indexed_at_run_time: false,
        whole: (!is_pointer && !runtime_sized).then(|| element.size()),
        is_argument_buffer: false,
    });
    let term = if is_pointer {
        let offset = if translator.mutated_names.contains(&parameter.name) {
            let offset_var = translator.temporary();
            let _ = writeln!(interface.prologue, "    int {offset_var} = 0;");
            Offset {
                constant: 0,
                dynamic: Some(offset_var),
                strides: Vec::new(),
            }
        } else {
            Offset::default()
        };
        Term::Pointer {
            buffer,
            offset,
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

/// A function table is a buffer of function numbers, one for each place.
fn bind_table(
    translator: &mut Translator<'_>,
    interface: &mut Interface,
    parameter: &MslParameter,
) -> Result<(), String> {
    let index = parameter.attributes.iter().find_map(|attribute| match attribute {
        MslAttribute::Buffer(index) => Some(*index),
        _ => None,
    });
    let Some(metal_index) = index else {
        return Err(format!("function table '{}' needs a buffer index", parameter.name));
    };
    let mut words = parameter.clone();
    words.parameter_type = super::msl_types::MslType::plain("uint");
    words.parameter_type.is_pointer = true;
    bind_buffer(translator, interface, &words, metal_index)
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
        if translator.stage == ShaderStage::Compute {
            let input = identifier(&format!("stage_in_{field_name}"));
            let _ = writeln!(interface.declarations, "uniform {};", field_shape.declare(&input));
            items.push(input);
        } else if translator.stage == ShaderStage::Vertex {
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
        } else if field.attributes.contains(&MslAttribute::RenderTargetArrayIndex) {
            items.push(format!("{}({TARGET_LAYER})", field_shape.glsl()));
        } else if field.attributes.contains(&MslAttribute::ViewportArrayIndex) {
            items.push(format!("{}({TARGET_VIEWPORT})", field_shape.glsl()));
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
            } else if field.attributes.contains(&MslAttribute::Straight) {
                items.push(straight_value(&mut interface.declarations, &varying));
                continue;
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
