//! GLSL resource and stage-interface declarations for translated Metal Shading Language entry points.
//!
//! Used by `super::msl_to_glsl` to emit texture, image, uniform-block, compute-storage,
//! varying, and color-output declarations together with their `ResourceBinding` reflection entries.
//!
//! Uses `super::{glsl_shapes, glsl_textures, msl_scope, msl_statements, msl_types}` and parent
//! binding types.
//!
//! Main parts, in order: program-scope global preparation, resource declarations, and stage outputs.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::rc::Rc;

use super::air_values::literal_of_bytes;
use super::glsl_memory::{Offset, Words};
use super::glsl_shapes::{identifier, stage_prefix, Scalar, Shape, StructShape};
use super::glsl_textures::{compared_name, read_name, VERTEX_IMAGE_UNITS_FROM};
use super::msl_scope::{BufferUse, EmittedHelper, HandedKey, Term, Translator};
use super::msl_statements::{is_boolean, ReturnStyle};
use super::msl_types::{MslAttribute, MslExpression, MslFunction, MslParameter, MslProgram, MslStruct};
use super::reflection::{reflect_buffer, ReflectedArgument};
use super::{ResourceBinding, ResourceKind, SamplerChoice, ShaderStage, SHARED_WORDS, STORAGE_START};

/// The most color targets a Metal pass has.
const COLOR_TARGETS: u32 = 8;

/// Vectors in the largest uniform block every GLES 3 device accepts (16 KB).
const LARGEST_UNIFORM_VECTORS: u64 = 1024;
const VECTOR_BYTES: u64 = 16;

/// One pre-translated program-scope constant or global variable.
pub(super) struct PreparedGlobal {
    pub(super) glsl_name: String,
    pub(super) declaration: String,
    pub(super) prologue: Option<String>,
}

/// Program-scope samplers, function constants, and globals translated once for all entry points.
pub(super) struct PreparedGlobals {
    pub(super) scope: HashMap<String, Term>,
    pub(super) structs: Vec<(String, Rc<StructShape>)>,
    pub(super) helpers: String,
    pub(super) emitted_helpers: HashMap<(usize, String, Vec<HandedKey>), EmittedHelper>,
    pub(super) entries: Vec<PreparedGlobal>,
}

/// Evaluates program-scope samplers, function constants, and globals once for all entry points.
pub(super) fn prepare_globals(program: &MslProgram) -> Result<PreparedGlobals, String> {
    let mut translator = Translator::new(program, ShaderStage::Compute);
    for sampler in &program.samplers {
        let choice = SamplerChoice::Fixed(sampler.settings);
        translator.declare(&sampler.name, Term::Sampler(Some(choice)));
    }
    let mut entries = Vec::with_capacity(program.constants.len() + program.globals.len());
    for item in &program.constants {
        let shape = translator.resolve(&item.value_type)?;
        let value = literal_of_bytes(&shape, item.given.as_deref().unwrap_or_default());
        let name = identifier(&item.constant.name);
        entries.push(PreparedGlobal {
            glsl_name: name.clone(),
            declaration: format!("const {} = {value};\n", shape.declare(&name)),
            prologue: None,
        });
        translator.declare(&item.constant.name, Term::value(name, shape));
    }
    let mut worked_out: HashSet<String> = HashSet::new();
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
        if translator.helpers.len() > functions || words.any(|word| worked_out.contains(word)) {
            entries.push(PreparedGlobal {
                glsl_name: name.clone(),
                declaration: format!("{};\n", shape.declare(&name)),
                prologue: Some(format!("    {name} = {value};\n")),
            });
            worked_out.insert(name.clone());
        } else {
            entries.push(PreparedGlobal {
                glsl_name: name.clone(),
                declaration: format!("const {} = {value};\n", shape.declare(&name)),
                prologue: None,
            });
        }
        translator.declare(&global.name, Term::value(name, shape));
    }
    let scope = translator.scopes.into_iter().next().unwrap_or_default();
    Ok(PreparedGlobals {
        scope,
        structs: translator.structs,
        helpers: translator.helpers,
        emitted_helpers: translator.emitted_helpers,
        entries,
    })
}

/// Emits only the program-scope globals transitively referenced by an entry point.
pub(super) fn select_used_globals(entries: &[PreparedGlobal], sources: &[&str]) -> (String, String) {
    if entries.is_empty() {
        return (String::new(), String::new());
    }
    let mut needed: HashSet<&str> = HashSet::new();
    for source in sources {
        collect_identifiers(source, &mut needed);
    }
    let mut keep = vec![false; entries.len()];
    for (index, entry) in entries.iter().enumerate().rev() {
        if needed.contains(entry.glsl_name.as_str()) {
            keep[index] = true;
            collect_identifiers(&entry.declaration, &mut needed);
            if let Some(prologue) = &entry.prologue {
                collect_identifiers(prologue, &mut needed);
            }
        }
    }
    let mut declarations = String::new();
    let mut prologue = String::new();
    for (entry, kept) in entries.iter().zip(keep) {
        if kept {
            declarations.push_str(&entry.declaration);
            if let Some(line) = &entry.prologue {
                prologue.push_str(line);
            }
        }
    }
    (declarations, prologue)
}

fn collect_identifiers<'a>(text: &'a str, target: &mut HashSet<&'a str>) {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index].is_ascii_alphabetic() || bytes[index] == b'_' {
            let start = index;
            index += 1;
            while index < bytes.len() && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_') {
                index += 1;
            }
            target.insert(&text[start..index]);
        } else {
            index += 1;
        }
    }
}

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
        if !texture.used {
            continue;
        }
        if texture.texture.written {
            let needs_read = texture.texture.read_write && texture.reads_image;
            let needs_write =
                !texture.texture.read_write || texture.writes_image || texture.atomic_image || !needs_read;
            let mut entries = Vec::new();
            if needs_write {
                entries.push((texture.name.clone(), false, texture.atomic_image));
            }
            if needs_read {
                entries.push((read_name(&texture.name), true, false));
            }
            for (name, reads, atomic) in entries {
                let declaration = if atomic {
                    texture.texture.declare_atomic(&name, image_unit)
                } else if reads {
                    texture.texture.declare_read(&name, image_unit)
                } else {
                    texture.texture.declare(&name, false, image_unit)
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
    for counted in &translator.counted_textures {
        let _ = writeln!(output, "uniform highp int {counted};");
    }
    let stage = translator.stage;
    let mut ubo_binding = 0u32;
    let mut storage_binding = 0u32;
    for buffer in &translator.buffers {
        if buffer.shared {
            let name = &buffer.words.name;
            match buffer.whole {
                Some(bytes) => {
                    let words = bytes.div_ceil(4).max(1);
                    let _ = writeln!(output, "shared uint {name}[{words}];");
                }
                None => {
                    let _ = writeln!(output, "shared uint {name}[{SHARED_WORDS}{}];", buffer.metal_index);
                }
            }
            continue;
        }
        if buffer.is_argument_buffer && buffer.used_bytes == 0 && !buffer.indexed_at_run_time {
            continue;
        }
        let block = format!("{}Buf{}", stage_prefix(stage), buffer.metal_index);
        let name = &buffer.words.name;
        let (gl_binding, byte_size) = if buffer.is_storage {
            let binding = storage_binding;
            storage_binding += 1;
            let _ = writeln!(
                output,
                "layout(std430, binding = {binding}) buffer {block} {{ uint {name}[]; }};\n\
                 uniform highp int {name}{STORAGE_START};"
            );
            (binding, None)
        } else {
            let binding = ubo_binding;
            ubo_binding += 1;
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
            (binding, Some((vectors * VECTOR_BYTES) as u32))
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

/// Explicit `[[threadgroup(n)]]` slot attached to a parameter, if any.
pub(super) fn threadgroup_slot(attributes: &[MslAttribute]) -> Option<u32> {
    attributes.iter().find_map(|attribute| match attribute {
        MslAttribute::Threadgroup(slot) => Some(*slot),
        MslAttribute::Detail("threadgroup", text) => text.parse().ok(),
        _ => None,
    })
}

/// Picks `explicit` when given, otherwise the lowest threadgroup slot not yet taken.
pub(super) fn next_threadgroup_slot(used: &mut HashSet<u32>, explicit: Option<u32>) -> u32 {
    if let Some(slot) = explicit {
        used.insert(slot);
        return slot;
    }
    let mut slot = 0;
    while used.contains(&slot) {
        slot += 1;
    }
    used.insert(slot);
    slot
}

/// Whether `type_name` names a Metal visible or intersection function table.
pub(super) fn is_function_table(type_name: &str) -> bool {
    matches!(
        type_name.trim_start_matches("metal::"),
        "visible_function_table" | "intersection_function_table"
    )
}

/// Whether `shape` ends with a 1-element array, as MSL spells a runtime-sized storage buffer array.
pub(super) fn has_trailing_runtime_array(shape: &Shape) -> bool {
    match shape {
        Shape::Array(_, 1) => true,
        Shape::Struct(fields) => fields
            .fields
            .last()
            .is_some_and(|(_, field)| has_trailing_runtime_array(field)),
        _ => false,
    }
}

/// Binds a `threadgroup` kernel parameter by reference, array, or pointer.
pub(super) fn bind_threadgroup(
    translator: &mut Translator<'_>,
    prologue: &mut String,
    reflected_arguments: &mut Vec<ReflectedArgument>,
    parameter: &MslParameter,
    slot: u32,
    aliased: bool,
) -> Result<(), String> {
    let declared = translator.unaliased(&parameter.parameter_type).clone();
    let is_pointer = parameter.parameter_type.is_pointer || declared.is_pointer;
    let writable = !parameter.is_const;
    if !is_pointer && !aliased {
        let shape = translator.resolve(&parameter.parameter_type)?;
        let glsl_name = format!("{}_shared{}", identifier(&parameter.name), translator.temporaries);
        translator.temporaries += 1;
        let _ = writeln!(translator.shared, "shared {};", shape.declare(&glsl_name));
        reflected_arguments.push(reflect_buffer(
            parameter.name.clone(),
            slot,
            true,
            writable,
            Some(&shape),
            Some(shape.size() as u32),
            Some(shape.alignment() as u32),
        ));
        translator.declare(&parameter.name, Term::variable(glsl_name, shape));
        return Ok(());
    }
    let element = translator.pointed_at(&parameter.parameter_type)?;
    let (arg_size, arg_alignment) = if is_pointer {
        (None, None)
    } else {
        (Some(element.size() as u32), Some(element.alignment() as u32))
    };
    reflected_arguments.push(reflect_buffer(
        parameter.name.clone(),
        slot,
        true,
        writable,
        Some(&element),
        arg_size,
        arg_alignment,
    ));
    let buffer = if let Some(existing) = translator
        .buffers
        .iter()
        .position(|item| item.shared && item.metal_index == slot)
    {
        let entry = &mut translator.buffers[existing];
        entry.writable |= writable;
        entry.whole = match (entry.whole, is_pointer) {
            (Some(previous), false) => Some(previous.max(element.size())),
            _ => None,
        };
        existing
    } else {
        let index = translator.buffers.len();
        translator.buffers.push(BufferUse {
            metal_index: slot,
            words: Words {
                name: format!("{}_shared{slot}", stage_prefix(translator.stage)),
                vectors: false,
                has_start: false,
            },
            writable,
            is_storage: true,
            shared: true,
            used_bytes: 0,
            indexed_at_run_time: false,
            whole: (!is_pointer).then(|| element.size()),
            is_argument_buffer: false,
        });
        index
    };
    let term = if is_pointer {
        let offset = if translator.mutated_names.contains(&parameter.name) {
            let offset_var = translator.temporary();
            let _ = writeln!(prologue, "    int {offset_var} = 0;");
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

pub(super) fn struct_definition<'p>(program: &'p MslProgram, name: &str) -> Result<&'p MslStruct, String> {
    program
        .structs
        .iter()
        .find(|item| item.name == name)
        .ok_or_else(|| format!("struct '{name}' is not declared"))
}

/// The name that links a vertex output to a fragment input.
///
/// It is spelled as for compiled shaders (`air_metadata`, whose tag reads "user(locn0)"): a game may
/// pair a compiled vertex shader with a fragment shader it brings as text.
pub(super) fn varying_name(attributes: &[MslAttribute], field_name: &str) -> String {
    let tag = attributes.iter().find_map(|attribute| match attribute {
        MslAttribute::User(tag) if !tag.is_empty() => Some(tag.as_str()),
        _ => None,
    });
    identifier(&match tag {
        Some(tag) => format!("v_user({tag})"),
        None => format!("v_{field_name}"),
    })
}

/// Declares a value passed between the stages, and tells whether it is taken from one corner.
pub(super) fn declare_varying(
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
pub(super) fn declare_outputs(
    translator: &mut Translator<'_>,
    declarations: &mut String,
    corner_varyings: &mut Vec<String>,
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
            // A member whose constant is off is not there: nothing is written for it.
            if is_left_out(translator.program, &field.attributes) {
                continue;
            }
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
                    let _ = writeln!(declarations, "out highp float gl_ClipDistance[{count}];");
                    "gl_ClipDistance".to_string()
                } else if field.attributes.contains(&MslAttribute::RenderTargetArrayIndex) {
                    "metal_chosen_layer".to_string()
                } else if field.attributes.contains(&MslAttribute::ViewportArrayIndex) {
                    "metal_chosen_viewport".to_string()
                } else {
                    let varying = varying_name(&field.attributes, field_name);
                    declare_varying(declarations, "out", &field.attributes, field_shape, &varying)?;
                    corner_varyings.push(varying.clone());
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
                let blend_index = field.attributes.iter().find_map(|attribute| match attribute {
                    MslAttribute::Index(blend_index) => Some(*blend_index),
                    _ => None,
                });
                color_output(declarations, location, blend_index, field_shape)
            };
            targets.push((Some(field_name.clone()), target));
        }
    } else if stage == ShaderStage::Vertex {
        targets.push((None, "gl_Position".to_string()));
    } else {
        targets.push((None, color_output(declarations, 0, None, &shape)));
    }
    Ok(ReturnStyle::Entry {
        shape: Some(shape),
        targets,
    })
}

/// The color that is in the picture already, read from the same place the new one goes to.
pub(super) fn last_color(declarations: &mut String, location: u32, shape: &Shape) -> String {
    let name = format!("frag_color_{location}");
    let whole = Shape::of(shape.base().unwrap_or(Scalar::Float), 4);
    let line = format!("layout(location = {location}) inout {};\n", whole.declare(&name));
    if !declarations.contains(&line) {
        declarations.push_str(&line);
    }
    let lanes = ["x", "xy", "xyz", "xyzw"][(shape.lanes().clamp(1, 4) - 1) as usize];
    format!("{}({name}.{lanes})", shape.glsl())
}

/// Whether `[[function_constant(name)]]` takes a member out, as the constant it names is off.
fn is_left_out(program: &MslProgram, attributes: &[MslAttribute]) -> bool {
    attributes.iter().any(|attribute| {
        let MslAttribute::Detail("function_constant", name) = attribute else {
            return false;
        };
        is_on(program, &MslExpression::Ident(name.clone()), 0) == Some(false)
    })
}

/// What a yes-or-no constant comes to; `None` when it cannot be worked out here.
fn is_on(program: &MslProgram, expression: &MslExpression, depth: usize) -> Option<bool> {
    if depth > 16 {
        return None;
    }
    let on = |inner: &MslExpression| is_on(program, inner, depth + 1);
    match expression {
        MslExpression::BoolLiteral(value) => Some(*value),
        MslExpression::Ident(name) => {
            let set = program.constants.iter().find(|item| item.constant.name == *name);
            if let Some(constant) = set {
                // One the game left out is off, as it is in the shader's text.
                let given = constant.given.as_ref();
                return Some(given.is_some_and(|bytes| bytes.iter().any(|byte| *byte != 0)));
            }
            let global = program.globals.iter().find(|item| item.name == *name)?;
            on(global.initializer.as_ref()?)
        }
        MslExpression::Unary { operator, operand, .. } if operator == "!" => Some(!on(operand)?),
        MslExpression::Binary { operator, left, right } => match operator.as_str() {
            "||" => Some(on(left)? | on(right)?),
            "&&" => Some(on(left)? & on(right)?),
            "==" => Some(on(left)? == on(right)?),
            "!=" => Some(on(left)? != on(right)?),
            _ => None,
        },
        _ => None,
    }
}

fn color_output(declarations: &mut String, location: u32, blend_index: Option<u32>, shape: &Shape) -> String {
    let name = match blend_index {
        Some(index) if index > 0 => format!("frag_color_{location}_index_{index}"),
        _ => format!("frag_color_{location}"),
    };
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
        match blend_index {
            Some(index) => writeln!(
                declarations,
                "layout(location = {location}, index = {index}) out {declared};"
            ),
            None => writeln!(declarations, "layout(location = {location}) out {declared};"),
        }
    } else {
        writeln!(declarations, "{declared};")
    };
    name
}
