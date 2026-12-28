//! Draws many flat pictures, plain boxes, and soft dots on the graphics chip with few calls.
//!
//! Used by `crate::apple::graphics::sprite_kit`, whose scenes are made of such pieces. Uses
//! `super::{backend, constants, chip_pictures}` and `crate::apple::graphics::metal_shaders`.
//!
//! Main parts, in order: `Cut`, `Mixing`, `FlatPiece`, `FlatShader`, `FlatPass`, `draw_passes`, the shaders, and the pipelines.
//!
//! Every piece is a square laid over the target by three vectors. All pieces of a frame lie one after the
//! other in one buffer, and neighbors with the same picture and mixing are drawn with one call.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use super::backend::MetalBackend;
use super::backend::{
    own_backend, BoundBuffer, ColorAttachmentBlend, RecordedCommand, RenderAction, RenderAttachmentSpec,
    RenderPassSpec, RenderPipelineSpec, SamplerSpec, VertexAttributeSpec, VertexLayoutSpec,
};
use super::chip_pictures::{white_picture, ChipPicture};
use super::constants::{
    BLEND_FACTOR_DESTINATION_COLOR, BLEND_FACTOR_ONE, BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA,
    BLEND_FACTOR_ONE_MINUS_SOURCE_COLOR, BLEND_FACTOR_SOURCE_ALPHA, BLEND_FACTOR_SOURCE_COLOR, BLEND_FACTOR_ZERO,
    BLEND_OPERATION_REVERSE_SUBTRACT, LOAD_ACTION_CLEAR, PRIMITIVE_TRIANGLE_STRIP, SAMPLER_FILTER_LINEAR,
    STEP_FUNCTION_PER_INSTANCE, STORE_ACTION_STORE, TEXTURE_TYPE_TWO_DIMENSIONAL,
};
use super::MetalClearColor;
use crate::apple::graphics::metal_shaders::{
    compile_msl, ResourceBinding, ResourceKind, SamplerChoice, ShaderLibrary, ShaderStage, TranslatedFunction,
};

const CORNERS: usize = 4;
/// `MTLLoadActionLoad`: the target keeps what it shows.
const LOAD_ACTION_LOAD: usize = 1;
/// `MTLVertexFormatFloat2` and `MTLVertexFormatFloat4`.
const TWO_NUMBERS: usize = 29;
const FOUR_NUMBERS: usize = 31;
const NUMBER_BYTES: usize = 4;
const PIECE_NUMBERS: usize = 18;
const PIECE_BYTES: usize = PIECE_NUMBERS * NUMBER_BYTES;
/// How many numbers each attribute of a piece has, in the order of `FlatPiece::write`.
const ATTRIBUTES: [usize; 6] = [2, 2, 2, 4, 4, 4];

const SHADERS: &str = "
#include <metal_stdlib>
using namespace metal;
struct Piece {
    float2 origin [[attribute(0)]];
    float2 across [[attribute(1)]];
    float2 upward [[attribute(2)]];
    float4 part [[attribute(3)]];
    float4 tint [[attribute(4)]];
    float4 more [[attribute(5)]];
};
struct Corner {
    float4 position [[position]];
    float2 spot;
    float2 face;
    float4 tint;
    float4 more;
};
vertex Corner flat_corner(Piece piece [[stage_in]], uint number [[vertex_id]]) {
    float2 face = float2(number & 1, number >> 1);
    Corner corner;
    corner.position = float4(piece.origin + piece.across * face.x + piece.upward * face.y, 0.0, 1.0);
    corner.spot = mix(piece.part.xy, piece.part.zw, face);
    corner.face = face * 2.0 - 1.0;
    corner.tint = piece.tint;
    corner.more = piece.more;
    return corner;
}
fragment float4 flat_color(Corner corner [[stage_in]], texture2d<float> picture [[texture(0)]],
                           sampler reading [[sampler(0)]]) {
    float4 found = picture.sample(reading, corner.spot);
    float strength = corner.tint.a;
    if (corner.more.y > 0.5) {
        found = float4(corner.tint.rgb, 1.0);
    } else {
        found.rgb *= corner.tint.rgb;
    }
    found *= strength;
    return found;
}
fragment float4 masked_color(Corner corner [[stage_in]], texture2d<float> picture [[texture(0)]],
                             texture2d<float> mask [[texture(1)]], sampler reading [[sampler(0)]]) {
    float open = mask.sample(reading, corner.spot).a;
    if (corner.more.z > 0.5) {
        open = open > 0.05 ? 1.0 : 0.0;
    }
    return picture.sample(reading, corner.spot) * open * corner.tint.a;
}
fragment float4 holed_color(Corner corner [[stage_in]], texture2d<float> picture [[texture(0)]],
                            texture2d<float> mask [[texture(1)]], sampler reading [[sampler(0)]]) {
    if (mask.sample(reading, corner.spot).a <= 0.05) { discard_fragment(); }
    return picture.sample(reading, corner.spot);
}
";

/// How a mask lets a picture through.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Cut {
    /// As strongly as the mask is opaque.
    Soft,
    /// Fully, wherever the mask is more than barely there.
    Hard,
    /// Like `Hard`, in place of what was there.
    HardReplacing,
}

/// How a piece's colors go together with those already there; all but the last two are SpriteKit's.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Mixing {
    Over,
    Add,
    Subtract,
    /// See-through parts turn what is behind them black.
    Multiply,
    MultiplyTwice,
    Screen,
    Replace,
    /// Multiply, but see-through parts leave what is behind them as it is.
    MultiplyAlpha,
    /// Over, as strong as a second picture is opaque.
    ThroughMask,
    /// Replace, only where a second picture shows anything.
    ThroughHole,
}

/// What a piece shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Filling {
    Picture,
    Plain,
}

/// One square, its corner and sides in the target's own coordinates: from -1 to 1, with 1 at the top.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FlatPiece {
    pub(crate) origin: [f32; 2],
    pub(crate) across: [f32; 2],
    pub(crate) upward: [f32; 2],
    /// Where in the picture the origin and the corner opposite to it are, from 0 to 1, with 0 at the top.
    pub(crate) part: [f32; 4],
    /// What a picture's colors are multiplied with, or a plain piece's own color; its alpha is the strength of the
    /// whole piece and not part of the others.
    pub(crate) tint: [f32; 4],
    pub(crate) filling: Filling,
}

/// What a shader of a game starts with: the values every piece gives, and where it writes its color.
const OWN_SHADER_START: &str = "#version 300 es
precision highp float;
precision highp int;
in vec2 v_spot;
in vec2 v_face;
in vec4 v_tint;
in vec4 v_more;
out vec4 sprite_color;
uniform sampler2D u_texture;
";

/// A fragment shader written by a game, in OpenGL ES text that knows the names of [`OWN_SHADER_START`].
pub(crate) struct FlatShader {
    function: TranslatedFunction,
    /// The chip's programs for the ways of mixing asked for so far; `None` for one that can't be made.
    pipelines: Mutex<HashMap<Mixing, Arc<OnceLock<Option<u64>>>>>,
}

impl FlatShader {
    /// `values` is how many `vec4`s of `sprite_values` it reads, `textures` the names of its other pictures.
    pub(crate) fn new(text: String, values: usize, textures: Vec<String>) -> Self {
        let mut source = OWN_SHADER_START.to_string();
        for name in &textures {
            source.push_str(&format!("uniform sampler2D {name};\n"));
        }
        source.push_str(&format!(
            "layout(std140) uniform SpriteValues {{ vec4 sprite_values[{values}]; }};\n{text}"
        ));
        let names = std::iter::once("u_texture".to_string()).chain(textures);
        let mut bindings: Vec<ResourceBinding> = names
            .zip(0..)
            .map(|(name, index)| ResourceBinding {
                name,
                kind: ResourceKind::Texture2D,
                metal_index: index,
                gl_binding: index,
                byte_size: None,
                sampler: SamplerChoice::Slot(0),
                compares: false,
            })
            .collect();
        bindings.push(ResourceBinding {
            name: "SpriteValues".to_string(),
            kind: ResourceKind::Buffer,
            metal_index: 0,
            gl_binding: 0,
            byte_size: Some((values * 4 * NUMBER_BYTES) as u32),
            sampler: SamplerChoice::Unsampled,
            compares: false,
        });
        FlatShader {
            function: TranslatedFunction {
                name: "sprite_main".to_string(),
                stage: ShaderStage::Fragment,
                glsl_source: source,
                vertex_attributes: Vec::new(),
                bindings,
                reflected_arguments: Vec::new(),
                held: Vec::new(),
                argument_layouts: Vec::new(),
                shared_buffers: Vec::new(),
                outputs_depth: false,
                corner_varyings: Vec::new(),
                constants: Vec::new(),
                stage_in: None,
            },
            pipelines: Mutex::new(HashMap::new()),
        }
    }

    fn pipeline(&self, mixing: Mixing) -> Option<u64> {
        let cell = {
            let mut known = self.pipelines.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            Arc::clone(known.entry(mixing).or_insert_with(|| Arc::new(OnceLock::new())))
        };
        *cell.get_or_init(|| {
            let made = pipeline_with(self.function.clone(), mixing);
            if let Err(problem) = &made {
                crate::log!(
                    "SpriteKit: a game's shader cannot be used: {problem}\n{}",
                    self.function.glsl_source
                );
            }
            made.ok()
        })
    }
}

/// A game's shader for one run, with its values and other pictures.
struct OwnShader {
    pipeline: u64,
    values: Vec<u8>,
    pictures: Vec<u64>,
}

struct Run {
    /// Draws one piece alone.
    own: Option<OwnShader>,
    picture: u64,
    mask: u64,
    smooth: bool,
    mixing: Mixing,
    count: usize,
}

/// The pieces drawn into one target, which starts out in one color.
pub(crate) struct FlatPass {
    target: ChipPicture,
    /// `None` keeps what the target shows.
    background: Option<[f64; 4]>,
    numbers: Vec<f32>,
    runs: Vec<Run>,
    /// Keeps the pictures of the runs until they are drawn.
    used: Vec<ChipPicture>,
}

impl FlatPass {
    /// `background` is a color multiplied by its alpha.
    pub(crate) fn new(target: &ChipPicture, background: [f64; 4]) -> Self {
        Self {
            target: target.clone(),
            background: Some(background),
            numbers: Vec::new(),
            runs: Vec::new(),
            used: Vec::new(),
        }
    }

    /// Draws over what the target shows instead of a background.
    pub(crate) fn keep_what_is_there(&mut self) {
        self.background = None;
    }

    pub(crate) fn add(&mut self, piece: &FlatPiece, picture: Option<&ChipPicture>, smooth: bool, mixing: Mixing) {
        self.hold(picture);
        self.push(piece, picture.map_or(0, ChipPicture::handle), 0, smooth, mixing);
    }

    /// Draws `picture` through `mask`, a picture of the same size.
    pub(crate) fn add_masked(&mut self, piece: &FlatPiece, picture: &ChipPicture, mask: &ChipPicture, cut: Cut) {
        self.hold(Some(picture));
        self.hold(Some(mask));
        let mixing = if cut == Cut::HardReplacing {
            Mixing::ThroughHole
        } else {
            Mixing::ThroughMask
        };
        self.push(piece, picture.handle(), mask.handle(), true, mixing);
        if cut == Cut::Hard {
            let flag = self.numbers.len() - 2;
            self.numbers[flag] = 1.0;
        }
    }

    /// Draws a piece with a game's own shader; `false` when that can't be used, with nothing added.
    pub(crate) fn add_shaded(
        &mut self,
        piece: &FlatPiece,
        picture: Option<&ChipPicture>,
        (smooth, mixing): (bool, Mixing),
        shader: &FlatShader,
        (values, pictures): (&[[f32; 4]], &[ChipPicture]),
    ) -> bool {
        let Some(pipeline) = shader.pipeline(mixing) else {
            return false;
        };
        // A run of its own, that neither the piece before nor the one after joins.
        self.push(piece, 0, u64::MAX, smooth, mixing);
        self.used.extend(picture.into_iter().chain(pictures).cloned());
        if let Some(run) = self.runs.last_mut() {
            run.picture = picture.map_or(0, ChipPicture::handle);
            run.mask = 0;
            run.own = Some(OwnShader {
                pipeline,
                values: values
                    .iter()
                    .flatten()
                    .flat_map(|number| number.to_ne_bytes())
                    .collect(),
                pictures: pictures.iter().map(ChipPicture::handle).collect(),
            });
        }
        true
    }

    fn hold(&mut self, picture: Option<&ChipPicture>) {
        let last = self.used.last().map_or(0, ChipPicture::handle);
        self.used
            .extend(picture.filter(|picture| picture.handle() != last).cloned());
    }

    fn push(&mut self, piece: &FlatPiece, picture: u64, mask: u64, smooth: bool, mixing: Mixing) {
        let [origin, across, upward] = [piece.origin, piece.across, piece.upward];
        for part in [&origin[..], &across, &upward, &piece.part, &piece.tint] {
            self.numbers.extend_from_slice(part);
        }
        let filling = f32::from(piece.filling as u8);
        self.numbers.extend_from_slice(&[0.0, filling, 0.0, 0.0]);
        // A piece without a picture joins any run.
        if let Some(run) = self.runs.last_mut() {
            let same_picture = picture == 0 || run.picture == 0 || (run.picture == picture && run.smooth == smooth);
            if run.own.is_none() && run.mixing == mixing && run.mask == mask && same_picture {
                if picture != 0 {
                    (run.picture, run.smooth) = (picture, smooth);
                }
                run.count += 1;
                return;
            }
        }
        self.runs.push(Run {
            own: None,
            picture,
            mask,
            smooth,
            mixing,
            count: 1,
        });
    }
}

/// Draws the passes in order; `false` when the chip cannot.
pub(crate) fn draw_passes(passes: &[FlatPass]) -> bool {
    let Some(tools) = tools() else {
        return false;
    };
    let numbers: usize = passes.iter().map(|pass| pass.numbers.len()).sum();
    let mut bytes = Vec::with_capacity(numbers * NUMBER_BYTES);
    for number in passes.iter().flat_map(|pass| &pass.numbers) {
        bytes.extend_from_slice(&number.to_ne_bytes());
    }
    let length = bytes.len().max(PIECE_BYTES);
    let buffer = own_backend().create_buffer(length, (!bytes.is_empty()).then_some(bytes.as_slice()));
    if buffer == 0 {
        return false;
    }
    let mut offset = 0;
    let Some(commands) = passes
        .iter()
        .map(|pass| record(pass, tools, (buffer, length), &mut offset))
        .collect::<Option<Vec<RecordedCommand>>>()
    else {
        own_backend().destroy_buffer(buffer);
        return false;
    };
    let done = own_backend().execute_commands(&commands, &[]);
    own_backend().destroy_buffer(buffer);
    if let Err(problem) = &done {
        crate::log!("Metal: a scene's pieces cannot be drawn: {problem}");
    }
    done.is_ok()
}

fn record(
    pass: &FlatPass,
    tools: &Tools,
    (buffer, length): (u64, usize),
    offset: &mut usize,
) -> Option<RecordedCommand> {
    let [red, green, blue, alpha] = pass.background.unwrap_or_default();
    let target = RenderAttachmentSpec {
        texture_handle: pass.target.handle(),
        texture_spec: pass.target.spec(),
        load_action: if pass.background.is_some() {
            LOAD_ACTION_CLEAR
        } else {
            LOAD_ACTION_LOAD
        },
        store_action: STORE_ACTION_STORE,
        clear_color: MetalClearColor {
            red,
            green,
            blue,
            alpha,
        },
        ..RenderAttachmentSpec::default()
    };
    let mut actions = Vec::with_capacity(pass.runs.len() * 5);
    let picture_at = |index: usize, handle: u64| RenderAction::SetFragmentTexture {
        index,
        handle: if handle == 0 { tools.white.handle() } else { handle },
        texture_type: TEXTURE_TYPE_TWO_DIMENSIONAL,
    };
    let mut mixing = None;
    for run in &pass.runs {
        if let Some(own) = &run.own {
            mixing = None;
            actions.push(RenderAction::SetPipeline(own.pipeline));
            actions.push(RenderAction::SetFragmentBuffer {
                index: 0,
                binding: Some(BoundBuffer::InlineBytes(own.values.clone())),
            });
            actions.extend(
                own.pictures
                    .iter()
                    .zip(1..)
                    .map(|(&handle, index)| picture_at(index, handle)),
            );
        } else if mixing != Some(run.mixing) {
            mixing = Some(run.mixing);
            actions.push(RenderAction::SetPipeline(tools.pipeline(run.mixing)?));
        }
        actions.push(RenderAction::SetVertexBuffer {
            index: 0,
            binding: Some(BoundBuffer::DeviceBuffer {
                handle: buffer,
                offset: *offset,
                total_length: length,
            }),
        });
        actions.push(picture_at(0, run.picture));
        if run.mask != 0 {
            actions.push(picture_at(1, run.mask));
        }
        actions.push(RenderAction::SetFragmentSampler {
            index: 0,
            handle: if run.smooth { tools.smooth } else { tools.sharp },
        });
        actions.push(RenderAction::DrawPrimitives {
            primitive_type: PRIMITIVE_TRIANGLE_STRIP,
            vertex_start: 0,
            vertex_count: CORNERS,
            instance_count: run.count,
            base_instance: 0,
        });
        *offset += run.count * PIECE_BYTES;
    }
    Some(RecordedCommand::RenderPass {
        pass: Box::new(RenderPassSpec {
            color_attachments: vec![Some(target)],
            width: pass.target.width(),
            height: pass.target.height(),
            ..RenderPassSpec::default()
        }),
        actions,
    })
}

struct Tools {
    /// One slot per `Mixing`, built lazily on first use so mixings compile independently.
    pipelines: [OnceLock<Option<u64>>; 10],
    smooth: u64,
    sharp: u64,
    white: ChipPicture,
}

impl Tools {
    fn pipeline(&self, mixing: Mixing) -> Option<u64> {
        *self.pipelines[mixing as usize].get_or_init(|| match make_pipeline(mixing) {
            Ok(handle) => Some(handle),
            Err(problem) => {
                crate::log!("Metal: scenes are drawn without the graphics chip: {problem}");
                None
            }
        })
    }
}

/// What every frame is drawn with; `None` if the chip cannot make it.
fn tools() -> Option<&'static Tools> {
    static TOOLS: OnceLock<Option<Tools>> = OnceLock::new();
    TOOLS
        .get_or_init(|| {
            let linear = SamplerSpec {
                min_filter: SAMPLER_FILTER_LINEAR,
                mag_filter: SAMPLER_FILTER_LINEAR,
                ..SamplerSpec::default()
            };
            Some(Tools {
                pipelines: std::array::from_fn(|_| OnceLock::new()),
                smooth: own_backend().create_sampler(&linear),
                sharp: own_backend().create_sampler(&SamplerSpec::default()),
                white: white_picture()?,
            })
        })
        .as_ref()
}

/// The factors for the colors already there, and what the alpha there becomes.
fn blend_of(mixing: Mixing) -> ColorAttachmentBlend {
    let over = ColorAttachmentBlend {
        blending_enabled: true,
        source_rgb_factor: BLEND_FACTOR_ONE,
        destination_rgb_factor: BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA,
        source_alpha_factor: BLEND_FACTOR_ONE,
        destination_alpha_factor: BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA,
        ..ColorAttachmentBlend::default()
    };
    match mixing {
        Mixing::Over | Mixing::ThroughMask => over,
        Mixing::Add => ColorAttachmentBlend {
            destination_rgb_factor: BLEND_FACTOR_ONE,
            ..over
        },
        // As measured, a see-through piece takes away its color times how opaque it is twice.
        Mixing::Subtract => ColorAttachmentBlend {
            source_rgb_factor: BLEND_FACTOR_SOURCE_ALPHA,
            destination_rgb_factor: BLEND_FACTOR_ONE,
            rgb_operation: BLEND_OPERATION_REVERSE_SUBTRACT,
            source_alpha_factor: BLEND_FACTOR_ZERO,
            destination_alpha_factor: BLEND_FACTOR_ONE,
            ..over
        },
        Mixing::Multiply => ColorAttachmentBlend {
            source_rgb_factor: BLEND_FACTOR_DESTINATION_COLOR,
            destination_rgb_factor: BLEND_FACTOR_ZERO,
            ..over
        },
        Mixing::MultiplyAlpha => ColorAttachmentBlend {
            source_rgb_factor: BLEND_FACTOR_DESTINATION_COLOR,
            ..over
        },
        Mixing::MultiplyTwice => ColorAttachmentBlend {
            source_rgb_factor: BLEND_FACTOR_DESTINATION_COLOR,
            destination_rgb_factor: BLEND_FACTOR_SOURCE_COLOR,
            ..over
        },
        Mixing::Screen => ColorAttachmentBlend {
            destination_rgb_factor: BLEND_FACTOR_ONE_MINUS_SOURCE_COLOR,
            ..over
        },
        Mixing::Replace | Mixing::ThroughHole => ColorAttachmentBlend::default(),
    }
}

/// The shaders, translated once for all ways of mixing.
fn library() -> Result<&'static ShaderLibrary, String> {
    static LIBRARY: OnceLock<Result<ShaderLibrary, String>> = OnceLock::new();
    LIBRARY
        .get_or_init(|| compile_msl(SHADERS, &[]))
        .as_ref()
        .map_err(Clone::clone)
}

/// One of the shaders above.
fn function(name: &str) -> Result<TranslatedFunction, String> {
    let known = library()?.functions.iter().find(|function| function.name == name);
    known.cloned().ok_or(format!("no shader {name}"))
}

fn make_pipeline(mixing: Mixing) -> Result<u64, String> {
    let color = match mixing {
        Mixing::ThroughMask => "masked_color",
        Mixing::ThroughHole => "holed_color",
        _ => "flat_color",
    };
    pipeline_with(function(color)?, mixing)
}

fn pipeline_with(color: TranslatedFunction, mixing: Mixing) -> Result<u64, String> {
    let mut offset = 0;
    let vertex_attributes = ATTRIBUTES
        .iter()
        .zip(0..)
        .map(|(&numbers, location)| {
            let attribute = VertexAttributeSpec {
                location,
                format: if numbers == 2 { TWO_NUMBERS } else { FOUR_NUMBERS },
                offset,
                buffer_index: 0,
            };
            offset += numbers * NUMBER_BYTES;
            attribute
        })
        .collect();
    own_backend().create_render_pipeline(&RenderPipelineSpec {
        vertex_function: function("flat_corner")?,
        fragment_function: Some(color),
        vertex_attributes,
        vertex_layouts: vec![VertexLayoutSpec {
            buffer_index: 0,
            stride: PIECE_BYTES,
            step_function: STEP_FUNCTION_PER_INSTANCE,
            step_rate: 1,
        }],
        color_attachments: vec![blend_of(mixing)],
        alpha_to_coverage: false,
        rasterization_enabled: true,
        extras: Default::default(),
    })
}
