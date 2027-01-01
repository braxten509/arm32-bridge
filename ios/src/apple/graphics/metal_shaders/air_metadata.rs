//! Apple AIR entry point metadata: what each shader argument and result means.
//!
//! Used by `air_to_glsl.rs` to read `!air.vertex`, `!air.fragment` and `!air.kernel` into a list of
//! argument roles and outputs. Metadata it does not know is an error, never a guess.
//! Uses `argument_layouts`, `bitcode_model`, `glsl_shapes` and `ShaderStage` from the parent module.
//!
//! Main parts, in order: `ParameterSemantic`, `OutputRole`, `AirEntryInterface`,
//! `extract_entry_interface`, the constants a game may set, and private metadata node decoders.

use super::argument_layouts::{read_layout, ArgumentLayout};
use super::bitcode_model::{AirFunction, AirModule};
use super::glsl_shapes::{identifier, Scalar, Shape, TextureShape};
use super::{FunctionConstant, ShaderStage};

/// Semantic role of one AIR entry point parameter.
#[derive(Clone, Debug)]
pub(crate) enum ParameterSemantic {
    /// A GLSL built-in variable; `unsigned_vector` marks the compute `uvec3` ones.
    Builtin {
        glsl: &'static str,
        unsigned_vector: bool,
    },
    VertexAttribute {
        location: u32,
        name: String,
        shape: Shape,
    },
    Varying {
        name: String,
        flat: bool,
        /// Blended in a straight line on the screen, whatever the distance.
        straight: bool,
        shape: Shape,
    },
    /// The color already in the picture.
    LastColor {
        location: u32,
        shape: Shape,
    },
    Buffer {
        metal_index: u32,
        name: String,
        buffer_size: Option<u32>,
        arg_size: Option<u32>,
        arg_alignment: Option<u32>,
        writable: bool,
        /// What it holds when it is an argument buffer.
        layout: Option<ArgumentLayout>,
    },
    Texture {
        metal_index: u32,
        name: String,
        texture: TextureShape,
    },
    Sampler {
        metal_index: u32,
        name: String,
    },
}

/// Where one returned value goes.
#[derive(Clone, Debug)]
pub(crate) enum OutputRole {
    Position,
    PointSize,
    Depth,
    /// Which samples of a pixel are drawn at all.
    SampleMask,
    /// Distances to planes that cut off what lies behind them.
    ClipDistance,
    Color(u32),
    Varying {
        name: String,
        flat: bool,
    },
}

/// One output with the shape it is declared with.
#[derive(Clone, Debug)]
pub(crate) struct Output {
    pub(crate) role: OutputRole,
    pub(crate) shape: Shape,
}

/// Complete decoded input/output interface for one AIR shader entry point.
#[derive(Clone, Debug)]
pub(crate) struct AirEntryInterface {
    pub(crate) parameters: Vec<ParameterSemantic>,
    pub(crate) outputs: Vec<Output>,
}

/// The strings and keyed values of one argument or output description.
pub(crate) struct Description<'a> {
    pub(crate) module: &'a AirModule,
    pub(crate) items: &'a [Option<usize>],
}

impl<'a> Description<'a> {
    pub(crate) fn string_at(&self, index: usize) -> Option<&'a str> {
        let node = (*self.items.get(index)?)?;
        self.module.metadata_string(node)
    }

    pub(crate) fn position_of(&self, key: &str) -> Option<usize> {
        (0..self.items.len()).find(|&index| self.string_at(index) == Some(key))
    }

    pub(crate) fn has(&self, key: &str) -> bool {
        self.position_of(key).is_some()
    }

    fn text_after(&self, key: &str) -> Option<&'a str> {
        self.string_at(self.position_of(key)? + 1)
    }

    pub(crate) fn node_at(&self, index: usize) -> Option<usize> {
        *self.items.get(index)?
    }

    pub(crate) fn integer_at(&self, index: usize) -> Option<i64> {
        self.module.metadata_int((*self.items.get(index)?)?)
    }

    pub(crate) fn integer_after(&self, key: &str) -> Option<u32> {
        let value = self.integer_at(self.position_of(key)? + 1)?;
        u32::try_from(value).ok()
    }

    fn type_shape(&self) -> Result<Shape, String> {
        let name = self.text_after("air.arg_type_name").unwrap_or_default();
        Shape::parse(name).ok_or_else(|| format!("shader input or output type '{name}' is not supported"))
    }

    fn name(&self) -> &'a str {
        self.text_after("air.arg_name").unwrap_or("unnamed")
    }

    /// The name that links a vertex output to a fragment input.
    fn link_name(&self, role: &str) -> String {
        let key = self.text_after(role).unwrap_or_else(|| self.name());
        identifier(&format!("v_{key}"))
    }
}

/// Reads the roles of every argument and result of `function` for the given stage.
pub(crate) fn extract_entry_interface(
    module: &AirModule,
    function: &AirFunction,
    stage: ShaderStage,
) -> Result<AirEntryInterface, String> {
    let table = match stage {
        ShaderStage::Vertex => "air.vertex",
        ShaderStage::Fragment => "air.fragment",
        ShaderStage::Compute => "air.kernel",
    };
    let entries: Vec<&[Option<usize>]> = module
        .named_metadata
        .get(table)
        .into_iter()
        .flatten()
        .filter_map(|&node| module.metadata_tuple(node))
        .collect();
    let named = entries.iter().find(|tuple| {
        let first = tuple.first().copied().flatten();
        first.and_then(|node| module.metadata_function_name(node)) == Some(function.name.as_str())
    });
    let tuple = match named {
        Some(tuple) => *tuple,
        None if entries.len() == 1 => entries[0],
        None => return Err(format!("AIR bitcode has no {table} metadata for '{}'", function.name)),
    };
    let nodes = |index: usize| -> &[Option<usize>] {
        tuple
            .get(index)
            .copied()
            .flatten()
            .and_then(|node| module.metadata_tuple(node))
            .unwrap_or_default()
    };

    let mut parameters: Vec<Option<ParameterSemantic>> = vec![None; function.parameter_types.len()];
    for &node in nodes(2).iter().flatten() {
        let items = module
            .metadata_tuple(node)
            .ok_or_else(|| "AIR argument description is not a list".to_string())?;
        let description = Description { module, items };
        let index = description
            .integer_at(0)
            .and_then(|value| usize::try_from(value).ok())
            .ok_or_else(|| "AIR argument description has no argument number".to_string())?;
        let slot = parameters
            .get_mut(index)
            .ok_or_else(|| format!("AIR describes argument {index}, which does not exist"))?;
        *slot = Some(parse_input(&description, stage)?);
    }
    let parameters = parameters
        .into_iter()
        .enumerate()
        .map(|(index, item)| item.ok_or_else(|| format!("AIR does not describe argument {index}")))
        .collect::<Result<Vec<_>, _>>()?;

    let mut outputs = Vec::new();
    for &node in nodes(1).iter().flatten() {
        let items = module
            .metadata_tuple(node)
            .ok_or_else(|| "AIR output description is not a list".to_string())?;
        outputs.push(parse_output(&Description { module, items }, stage)?);
    }

    Ok(AirEntryInterface { parameters, outputs })
}

/// The constant a game may set behind a global value, or `None` for an ordinary global.
pub(crate) fn function_constant(module: &AirModule, value_id: usize) -> Option<FunctionConstant> {
    function_constants(module)
        .into_iter()
        .find_map(|(global, constant)| (global == value_id).then_some(constant))
}

/// Every constant the module lets a game set, with the global value that holds it.
pub(crate) fn function_constants(module: &AirModule) -> Vec<(usize, FunctionConstant)> {
    let nodes = module.named_metadata.get("air.function_constants");
    let described = nodes.into_iter().flatten().filter_map(|&node| {
        let items = module.metadata_tuple(node)?;
        let description = Description { module, items };
        let global = module.metadata_value((*items.first()?)?)?;
        let constant = FunctionConstant {
            type_name: description.string_at(1)?.to_string(),
            name: description.string_at(2)?.to_string(),
            index: u32::try_from(description.integer_at(3)?).ok()?,
        };
        Some((global, constant))
    });
    described.collect()
}

fn parse_input(description: &Description<'_>, stage: ShaderStage) -> Result<ParameterSemantic, String> {
    let builtins: &[(&str, &'static str, bool)] = &[
        ("air.sample_id", "gl_SampleID", false),
        ("air.sample_mask_in", "gl_SampleMaskIn[0]", false),
        ("air.primitive_id", "gl_PrimitiveID", false),
        ("air.vertex_id", "gl_VertexID", false),
        // Metal counts copies from the first one asked for, OpenGL from zero.
        ("air.instance_id", "(gl_InstanceID + first_instance)", false),
        ("air.base_instance", "first_instance", false),
        ("air.base_vertex", "first_vertex", false),
        ("air.position", "gl_FragCoord", false),
        ("air.front_facing", "gl_FrontFacing", false),
        ("air.point_coord", "gl_PointCoord", false),
        ("air.thread_position_in_grid", "gl_GlobalInvocationID", true),
        ("air.threadgroup_position_in_grid", "gl_WorkGroupID", true),
        ("air.thread_position_in_threadgroup", "gl_LocalInvocationID", true),
        ("air.threads_per_threadgroup", "gl_WorkGroupSize", true),
        ("air.dispatch_threads_per_threadgroup", "metal_asked_group", true),
        ("air.threadgroups_per_grid", "gl_NumWorkGroups", true),
        ("air.threads_per_grid", "(gl_NumWorkGroups * gl_WorkGroupSize)", true),
        ("air.thread_index_in_threadgroup", "gl_LocalInvocationIndex", false),
        ("air.thread_index_in_simdgroup", "metal_simd_lane", false),
        ("air.threads_per_simdgroup", "metal_simd_size", false),
        ("air.simdgroup_index_in_threadgroup", "metal_simd_group", false),
        ("air.simdgroups_per_threadgroup", "metal_simd_groups", false),
        ("air.thread_execution_width", "metal_simd_size", false),
        ("air.thread_index_in_quadgroup", "(metal_simd_lane & 3u)", false),
        (
            "air.quadgroup_index_in_threadgroup",
            "(metal_simd_group * max(metal_simd_size / 4u, 1u) + metal_simd_lane / 4u)",
            false,
        ),
        (
            "air.quadgroups_per_threadgroup",
            "(metal_simd_groups * max(metal_simd_size / 4u, 1u))",
            false,
        ),
    ];
    for &(key, glsl, unsigned_vector) in builtins {
        if description.has(key) {
            return Ok(ParameterSemantic::Builtin { glsl, unsigned_vector });
        }
    }
    let name = identifier(description.name());
    if let Some(metal_index) = description.integer_after("air.location_index") {
        if ["air.buffer", "air.indirect_buffer", "air.indirect_constant"]
            .iter()
            .any(|kind| description.has(kind))
        {
            return Ok(ParameterSemantic::Buffer {
                metal_index,
                name: description.name().to_string(),
                buffer_size: description.integer_after("air.buffer_size"),
                arg_size: description.integer_after("air.arg_type_size"),
                arg_alignment: description.integer_after("air.arg_type_align_size"),
                writable: description.has("air.read_write") || description.has("air.write_only"),
                layout: read_layout(description),
            });
        }
        if description.has("air.texture") {
            let type_name = description.text_after("air.arg_type_name").unwrap_or_default();
            return Ok(ParameterSemantic::Texture {
                metal_index,
                name,
                texture: parse_texture(type_name)?,
            });
        }
        if description.has("air.sampler") {
            return Ok(ParameterSemantic::Sampler { metal_index, name });
        }
        if description.has("air.vertex_input") {
            return Ok(ParameterSemantic::VertexAttribute {
                location: metal_index,
                name: identifier(&format!("in_{name}")),
                shape: description.type_shape()?,
            });
        }
    }
    if description.has("air.fragment_input") && stage == ShaderStage::Fragment {
        return Ok(ParameterSemantic::Varying {
            name: description.link_name("air.fragment_input"),
            flat: description.has("air.flat"),
            straight: description.has("air.no_perspective"),
            shape: description.type_shape()?,
        });
    }
    if let Some(location) = description.integer_after("air.render_target") {
        return Ok(ParameterSemantic::LastColor {
            location,
            shape: description.type_shape()?,
        });
    }
    Err(format!(
        "shader argument '{name}' has a kind the translator does not support"
    ))
}

/// The texture a Metal type name stands for.
pub(crate) fn parse_texture(type_name: &str) -> Result<TextureShape, String> {
    let (base, arguments) = type_name.split_once('<').unwrap_or((type_name, ""));
    let arguments: Vec<String> = arguments
        .trim_end_matches('>')
        .split(',')
        .map(|argument| argument.trim().to_string())
        .collect();
    TextureShape::parse(base, &arguments).ok_or_else(|| format!("texture type '{type_name}' is not supported"))
}

fn parse_output(description: &Description<'_>, stage: ShaderStage) -> Result<Output, String> {
    if description.has("air.position") {
        return Ok(Output {
            role: OutputRole::Position,
            shape: Shape::Vector(Scalar::Float, 4),
        });
    }
    let shape = description.type_shape()?;
    if description.has("air.clip_distance") {
        let count = description.integer_after("air.clip_distance_array_size").unwrap_or(0);
        return Ok(Output {
            role: OutputRole::ClipDistance,
            shape: if count == 0 {
                shape
            } else {
                Shape::Array(Box::new(shape), count)
            },
        });
    }
    let role = if description.has("air.depth") {
        OutputRole::Depth
    } else if description.has("air.point_size") {
        OutputRole::PointSize
    } else if description.has("air.sample_mask") {
        OutputRole::SampleMask
    } else if description.has("air.render_target") {
        OutputRole::Color(description.integer_after("air.render_target").unwrap_or(0))
    } else if description.has("air.vertex_output") && stage == ShaderStage::Vertex {
        OutputRole::Varying {
            name: description.link_name("air.vertex_output"),
            flat: description.has("air.flat"),
        }
    } else {
        return Err("a shader output has a kind the translator does not support".to_string());
    };
    Ok(Output { role, shape })
}
