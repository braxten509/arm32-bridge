//! The targets of one render encoder and the render pass instances drawn into them.
//!
//! Used by `super::vulkan_render`, `super::vulkan_draws` and `super::vulkan_patches`. Uses
//! `super::{vulkan_joined, vulkan_passes, vulkan_queries, vulkan_transfer}` and
//! `crate::apple::graphics::vulkan`.
//!
//! The first instance of the pass clears or loads as the game asked; later ones of the same encoder keep
//! what is there. Where the pass may be started again, every target is stored.
//!
//! Main parts, in order: `Targets`, then `Encoder` with `new`, `begin`, `end` and `finish`.

use ash::vk;

use super::backend::{RenderAction, RenderAttachmentSpec, RenderPassSpec};
use super::constants::{
    LOAD_ACTION_DONT_CARE, STORE_ACTION_DONT_CARE, STORE_ACTION_MULTISAMPLE_RESOLVE,
    STORE_ACTION_STORE_AND_MULTISAMPLE_RESOLVE,
};
use super::gles_visibility::VisibilityTarget;
use super::vulkan_backend::{said, State};
use super::vulkan_joined::{carry, joined_format, Joined, JoinedKey, Side};
use super::vulkan_passes::{aspects_of, ColorKey, DepthKey, PassKey};
use super::vulkan_queries::Queries;
use super::vulkan_states::{sample_info, sample_spots};
use super::vulkan_tiles;
use super::vulkan_transfer;
use crate::apple::graphics::vulkan::big_set::INPUT_PLACES;
use crate::apple::graphics::vulkan::recorder::Trash;

const LOAD_ACTION_LOAD: usize = 1;

#[derive(Clone, Copy)]
struct Color {
    spec_index: usize,
    format: vk::Format,
}

#[derive(Clone, Copy)]
struct Deep {
    format: vk::Format,
    /// Whether the depth and the stencil come from the depth attachment's and the stencil's texture.
    has_depth: bool,
    has_stencil: bool,
}

/// What a pass draws into, checked against the textures that are there.
pub(super) struct Targets {
    pass: RenderPassSpec,
    colors: Vec<Option<Color>>,
    deep: Option<Deep>,
    /// Depth and stencil come from two textures, which are drawn into as one picture.
    apart: Option<JoinedKey>,
    joined: Joined,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) layers: u32,
    pub(super) samples: u32,
    /// Where the game wants the samples of a pixel, if the chip places them there; else empty.
    places: Vec<[f32; 2]>,
}

/// Where in which picture an attachment lies, to tell whether two textures show the same.
fn lies_at(state: &State, target: &RenderAttachmentSpec) -> Option<(u64, u32, u32)> {
    let texture = state.textures.get(&target.texture_handle)?;
    Some((
        texture.picture,
        texture.base_level + target.level as u32,
        texture.base_layer + target.slice as u32,
    ))
}

fn side_of(target: &RenderAttachmentSpec) -> Side {
    Side {
        handle: target.texture_handle,
        level: target.level,
        slice: target.slice,
    }
}

impl Targets {
    /// `None` when there is nothing to draw on.
    pub(super) fn new(state: &State, pass: &RenderPassSpec) -> Result<Option<Self>, String> {
        let mut size: Option<(u32, u32)> = None;
        let mut samples = 0;
        let mut layers = pass.render_target_array_length.max(1) as u32;
        // The format of a target, noting its size, samples and how many layers it has from its slice on.
        let mut look = |target: &RenderAttachmentSpec| -> Option<vk::Format> {
            let texture = state.textures.get(&target.texture_handle)?;
            let picture = state.pictures.get(&texture.picture)?;
            if target.level as u32 >= texture.levels {
                return None;
            }
            let mip = texture.base_level + target.level as u32;
            let (width, height) = ((picture.width >> mip).max(1), (picture.height >> mip).max(1));
            size = Some(size.map_or((width, height), |(w, h)| (w.min(width), h.min(height))));
            samples = samples.max(picture.samples.as_raw());
            let held = if picture.depth > 1 {
                (picture.depth >> mip).max(1)
            } else {
                texture.layers
            };
            let left = held.saturating_sub(target.slice as u32);
            if left == 0 {
                return None;
            }
            layers = layers.min(left);
            Some(texture.format)
        };
        let colors: Vec<Option<Color>> = pass
            .color_attachments
            .iter()
            .take(INPUT_PLACES as usize)
            .enumerate()
            .map(|(spec_index, target)| {
                let format = look(target.as_ref()?)?;
                Some(Color { spec_index, format })
            })
            .collect();
        let depth = pass.depth_attachment.as_ref().and_then(&mut look);
        let stencil = pass.stencil_attachment.as_ref().and_then(look);
        let two = match (&pass.depth_attachment, &pass.stencil_attachment) {
            (Some(first), Some(second)) if depth.is_some() && stencil.is_some() => {
                (lies_at(state, first) != lies_at(state, second)).then_some((side_of(first), side_of(second)))
            }
            _ => None,
        };
        let deep = match (depth, stencil) {
            (Some(format), _) => Some(Deep {
                format,
                has_depth: true,
                has_stencil: stencil.is_some(),
            }),
            (None, Some(format)) => Some(Deep {
                format,
                has_depth: false,
                has_stencil: true,
            }),
            (None, None) => None,
        };
        let (mut width, mut height) = size.unwrap_or((pass.width.max(1) as u32, pass.height.max(1) as u32));
        if pass.width > 0 && pass.height > 0 {
            width = width.min(pass.width as u32);
            height = height.min(pass.height as u32);
        }
        if width == 0 || height == 0 {
            return Ok(None);
        }
        let samples = samples.max(1);
        let apart = two.map(|(depth, stencil)| JoinedKey {
            depth,
            stencil,
            width,
            height,
            layers,
            samples,
        });
        let features = &state.device.features;
        let placed = features.sample_locations
            && features.sample_location_counts & samples != 0
            && samples > 1
            && pass.sample_positions.len() == samples as usize;
        let mut targets = Self {
            places: if placed {
                pass.sample_positions.clone()
            } else {
                Vec::new()
            },
            pass: pass.clone(),
            colors,
            deep,
            apart,
            joined: Joined::default(),
            width,
            height,
            layers,
            samples,
        };
        if targets.apart.is_some() {
            let format = super::vulkan_formats::stored(&state.device, joined_format(&state.device));
            if let (Some(deep), Some(kept)) = (targets.deep.as_mut(), format) {
                deep.format = kept.format;
            }
        }
        Ok(Some(targets))
    }

    pub(super) fn has_depth(&self) -> bool {
        self.deep.is_some_and(|deep| deep.has_depth)
    }

    pub(super) fn has_stencil(&self) -> bool {
        self.deep.is_some_and(|deep| deep.has_stencil)
    }

    /// Where the game wants the samples of a pixel; empty for the usual places.
    pub(super) fn sample_places(&self) -> &[[f32; 2]] {
        &self.places
    }

    /// What a tile kernel of the pass works on.
    pub(super) fn tile_pass(&self) -> vulkan_tiles::Pass {
        let side = |color: &Option<Color>| color.and_then(|color| self.color_spec(color)).map(side_of);
        vulkan_tiles::Pass {
            imageblock_length: self.pass.imageblock_length,
            colors: self.colors.iter().map(side).collect(),
            width: self.width,
            height: self.height,
            samples: self.samples,
        }
    }

    fn color_spec(&self, color: Color) -> Option<&RenderAttachmentSpec> {
        self.pass.color_attachments.get(color.spec_index)?.as_ref()
    }

    fn depth_spec(&self) -> Option<&RenderAttachmentSpec> {
        let deep = self.deep?;
        if deep.has_depth {
            self.pass.depth_attachment.as_ref()
        } else {
            self.pass.stencil_attachment.as_ref()
        }
    }

    fn resolves(&self, target: &RenderAttachmentSpec) -> bool {
        self.samples > 1
            && target.resolve_handle.is_some()
            && matches!(
                target.store_action,
                STORE_ACTION_MULTISAMPLE_RESOLVE | STORE_ACTION_STORE_AND_MULTISAMPLE_RESOLVE
            )
    }

    /// The pass of an instance; `first` keeps the game's load actions, `keep` stores everything.
    fn key(&self, first: bool, keep: bool, views: u32) -> PassKey {
        let load = |action: usize| if first { action } else { LOAD_ACTION_LOAD };
        let stores = |action: usize| keep || stores(action);
        let colors = self
            .colors
            .iter()
            .map(|color| {
                let color = (*color)?;
                let target = self.color_spec(color)?;
                Some(ColorKey {
                    format: color.format,
                    load: load(target.load_action),
                    store: stores(target.store_action),
                    resolve: self.resolves(target),
                })
            })
            .collect();
        let depth = self.deep.and_then(|deep| {
            let main = self.depth_spec()?;
            let stencil = self.pass.stencil_attachment.as_ref().filter(|_| deep.has_stencil);
            let aspects = aspects_of(deep.format);
            let has_depth = aspects.contains(vk::ImageAspectFlags::DEPTH);
            // An aspect of a combined picture that the pass does not name keeps what it holds.
            let unnamed = (LOAD_ACTION_LOAD, true);
            let depth = if deep.has_depth {
                (load(main.load_action), stores(main.store_action))
            } else if has_depth {
                unnamed
            } else {
                (LOAD_ACTION_DONT_CARE, false)
            };
            let other = stencil.is_some_and(|stencil| self.apart.is_some() && self.resolves(stencil));
            let stencil = match stencil {
                Some(target) => (load(target.load_action), stores(target.store_action)),
                None if aspects.contains(vk::ImageAspectFlags::STENCIL) => unnamed,
                None => (LOAD_ACTION_DONT_CARE, false),
            };
            Some(DepthKey {
                format: deep.format,
                depth_load: depth.0,
                depth_store: depth.1,
                stencil_load: stencil.0,
                stencil_store: stencil.1,
                resolve: self.resolves(main) || other,
            })
        });
        PassKey {
            colors,
            depth,
            samples: self.samples,
            views,
        }
    }

    /// The textures the depth attachment shows, and the one its resolve goes to.
    fn deep_views(&self, first: usize) -> Option<DeepViews> {
        let spec = self.depth_spec()?;
        if self.apart.is_some() {
            return Some(DeepViews {
                drawn: (self.joined.texture, 0, first),
                resolved: (self.joined.resolve != 0).then_some((self.joined.resolve, 0, first)),
            });
        }
        Some(DeepViews {
            drawn: (spec.texture_handle, spec.level, spec.slice + first),
            resolved: spec
                .resolve_handle
                .map(|handle| (handle, spec.resolve_level, spec.resolve_slice + first)),
        })
    }

    /// Fills the joined picture from the two textures, for the parts the pass loads.
    fn fill_joined(&mut self, state: &mut State) -> Result<(), String> {
        let Some(key) = self.apart else {
            return Ok(());
        };
        let depth = self.pass.depth_attachment.as_ref();
        let stencil = self.pass.stencil_attachment.as_ref();
        let resolving = [depth, stencil]
            .into_iter()
            .flatten()
            .any(|target| self.resolves(target));
        self.joined = state.joined(&key, resolving)?;
        if self.samples > 1 {
            return Ok(());
        }
        let joined = Side {
            handle: self.joined.texture,
            level: 0,
            slice: 0,
        };
        for (target, is_stencil) in [(depth, false), (stencil, true)] {
            if let Some(target) = target.filter(|target| target.load_action == LOAD_ACTION_LOAD) {
                carry(state, side_of(target), joined, is_stencil, &key)?;
            }
        }
        Ok(())
    }

    /// Writes what the pass stores of the joined picture back into the two textures.
    fn empty_joined(&self, state: &mut State) -> Result<(), String> {
        let Some(key) = self.apart else {
            return Ok(());
        };
        let targets = [
            (self.pass.depth_attachment.as_ref(), false),
            (self.pass.stencil_attachment.as_ref(), true),
        ];
        for (target, is_stencil) in targets {
            let Some(target) = target else {
                continue;
            };
            let kept = matches!(target.store_action, STORE_ACTION_STORE_AND_MULTISAMPLE_RESOLVE)
                || stores(target.store_action);
            if kept && self.samples == 1 {
                let joined = Side {
                    handle: self.joined.texture,
                    level: 0,
                    slice: 0,
                };
                carry(state, joined, side_of(target), is_stencil, &key)?;
            }
            if let (true, Some(handle)) = (self.resolves(target), target.resolve_handle) {
                let from = Side {
                    handle: self.joined.resolve,
                    level: 0,
                    slice: 0,
                };
                let into = Side {
                    handle,
                    level: target.resolve_level,
                    slice: target.resolve_slice,
                };
                carry(state, from, into, is_stencil, &key)?;
            }
        }
        Ok(())
    }
}

struct DeepViews {
    drawn: (u64, usize, usize),
    resolved: Option<(u64, usize, usize)>,
}

fn stores(action: usize) -> bool {
    !matches!(action, STORE_ACTION_DONT_CARE | STORE_ACTION_MULTISAMPLE_RESOLVE)
}

/// One render encoder as it is recorded.
pub(super) struct Encoder {
    pub(super) targets: Targets,
    /// The pass pipelines are compiled for.
    pub(super) shape: PassKey,
    /// Views drawn at once, into layers from `first_view` on; 1 without vertex amplification.
    pub(super) views: u32,
    first_view: u32,
    keep: bool,
    begun: bool,
    open: bool,
    /// The colors of the open instance, for shaders that read them.
    drawn: Vec<Option<vk::ImageView>>,
    pub(super) inputs: Option<vk::DescriptorSet>,
    queries: Queries,
}

impl Encoder {
    pub(super) fn new(
        state: &mut State,
        mut targets: Targets,
        keep: bool,
        actions: &[RenderAction],
    ) -> Result<Self, String> {
        targets.fill_joined(state)?;
        let mut asked_for = Vec::new();
        let actions_in_all = survey(actions, &mut asked_for);
        let most = actions_in_all.saturating_mul(targets.layers as usize + 2);
        let queries = Queries::prepare(state, &asked_for, most)?;
        let shape = targets.key(true, keep, 1).shape();
        Ok(Self {
            targets,
            shape,
            views: 1,
            first_view: 0,
            keep,
            begun: false,
            open: false,
            drawn: Vec::new(),
            inputs: None,
            queries,
        })
    }

    /// Draws `views` layers at once from `first` on, from here on.
    pub(super) fn set_views(&mut self, state: &mut State, views: u32, first: u32) -> Result<(), String> {
        if (views, first) == (self.views, self.first_view) {
            return Ok(());
        }
        self.pause(state);
        (self.views, self.first_view) = (views, first);
        self.shape = self.targets.key(true, self.keep, views).shape();
        self.begin(state, None)
    }

    /// Starts an instance: over all layers, or over one of them.
    pub(super) fn begin(&mut self, state: &mut State, layer: Option<u32>) -> Result<(), String> {
        let key = self.targets.key(!self.begun, self.keep, self.views);
        let render_pass = state.render_pass(&key)?;
        // Several views are layers of the attachments, not of the framebuffer. One view alone starts
        // at the layer the amplification names.
        let (first, count, layers) = if self.views > 1 {
            (self.first_view as usize, self.views as usize, 1)
        } else {
            let layers = match layer {
                Some(_) => 1,
                None => self.targets.layers.saturating_sub(self.first_view).max(1),
            };
            ((self.first_view + layer.unwrap_or(0)) as usize, layers as usize, layers)
        };
        let mut views = Vec::new();
        let mut clears = Vec::new();
        self.drawn = Vec::new();
        for (color, color_key) in self.targets.colors.clone().into_iter().zip(&key.colors) {
            let spec = color.and_then(|color| self.targets.color_spec(color));
            let (Some(spec), Some(color_key)) = (spec, color_key) else {
                self.drawn.push(None);
                continue;
            };
            let view = state.attachment_view(spec.texture_handle, spec.level, spec.slice + first, count)?;
            views.push(view);
            self.drawn.push(Some(view));
            clears.push(clear_color(color_key.format, spec));
        }
        for (color, color_key) in self.targets.colors.clone().into_iter().zip(&key.colors) {
            if !color_key.is_some_and(|color_key| color_key.resolve) {
                continue;
            }
            let spec = color.and_then(|color| self.targets.color_spec(color));
            let Some((spec, handle)) = spec.and_then(|spec| Some((spec, spec.resolve_handle?))) else {
                continue;
            };
            views.push(state.attachment_view(handle, spec.resolve_level, spec.resolve_slice + first, count)?);
            clears.push(vk::ClearValue::default());
        }
        let deep = key.depth.zip(self.targets.deep_views(first));
        if let (Some((depth_key, deep)), Some(spec)) = (deep, self.targets.depth_spec()) {
            let (handle, level, slice) = deep.drawn;
            views.push(state.attachment_view(handle, level, slice, count)?);
            let stencil = self.targets.pass.stencil_attachment.as_ref();
            clears.push(vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: (spec.clear_depth as f32).clamp(0.0, 1.0),
                    stencil: stencil.map_or(spec.clear_stencil, |stencil| stencil.clear_stencil),
                },
            });
            if depth_key.resolve {
                if let Some((handle, level, slice)) = deep.resolved {
                    views.push(state.attachment_view(handle, level, slice, count)?);
                    clears.push(vk::ClearValue::default());
                }
            }
        }
        let made = vk::FramebufferCreateInfo::default()
            .render_pass(render_pass)
            .attachments(&views)
            .width(self.targets.width)
            .height(self.targets.height)
            .layers(layers);
        let framebuffer = unsafe { state.device.logical.create_framebuffer(&made, None) }.map_err(said)?;
        let commands = state.barrier()?;
        let area = vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent: vk::Extent2D {
                width: self.targets.width,
                height: self.targets.height,
            },
        };
        let mut begin = vk::RenderPassBeginInfo::default()
            .render_pass(render_pass)
            .framebuffer(framebuffer)
            .render_area(area)
            .clear_values(&clears);
        // Chips that cannot change sample places within a pass are told the depth attachment's here.
        let spots = sample_spots(self.targets.sample_places());
        let deepest = key.depth.filter(|_| !spots.is_empty()).map(|depth| {
            let resolves = u32::from(depth.resolve);
            views.len() as u32 - 1 - resolves
        });
        let initial = deepest.map(|attachment| {
            vk::AttachmentSampleLocationsEXT::default()
                .attachment_index(attachment)
                .sample_locations_info(sample_info(&spots))
        });
        let after = [vk::SubpassSampleLocationsEXT::default().sample_locations_info(sample_info(&spots))];
        let mut locations;
        if let Some(initial) = initial.as_ref() {
            locations = vk::RenderPassSampleLocationsBeginInfoEXT::default()
                .attachment_initial_sample_locations(std::slice::from_ref(initial))
                .post_subpass_sample_locations(&after);
            begin = begin.push_next(&mut locations);
        }
        unsafe {
            state
                .device
                .logical
                .cmd_begin_render_pass(commands, &begin, vk::SubpassContents::INLINE);
        }
        state.discard(Trash::Framebuffer(framebuffer));
        self.begun = true;
        self.open = true;
        Ok(())
    }

    /// Ends the instance for work Vulkan lets nothing do inside one; `begin` goes on afterwards.
    pub(super) fn pause(&mut self, state: &mut State) {
        debug_assert!(self.keep, "a render pass is split that was not foreseen");
        self.end(state);
    }

    pub(super) fn end(&mut self, state: &mut State) {
        if !std::mem::take(&mut self.open) {
            return;
        }
        self.inputs = None;
        let Ok(commands) = state.commands() else {
            return;
        };
        self.queries.stop(state, commands);
        unsafe { state.device.logical.cmd_end_render_pass(commands) };
    }

    /// The set that lets a fragment shader read the open instance's colors.
    pub(super) fn input_set(&mut self, state: &mut State) -> Result<vk::DescriptorSet, String> {
        if let Some(set) = self.inputs {
            return Ok(set);
        }
        let device = std::sync::Arc::clone(&state.device);
        let (pool, set) = state.big_set.input_sets.take(&device).map_err(said)?;
        for (binding, view) in self.drawn.iter().enumerate() {
            let Some(view) = *view else {
                continue;
            };
            let image = [vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::GENERAL)];
            let write = [vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(binding as u32)
                .descriptor_type(vk::DescriptorType::INPUT_ATTACHMENT)
                .image_info(&image)];
            unsafe { device.logical.update_descriptor_sets(&write, &[]) };
        }
        state.discard(Trash::Set(pool, set));
        self.inputs = Some(set);
        Ok(set)
    }

    /// Begins or ends a query so that the next draw is counted where the game asks.
    pub(super) fn ask(&mut self, state: &State, commands: vk::CommandBuffer, target: Option<VisibilityTarget>) {
        self.queries.ask(state, commands, target, self.views);
    }

    /// Ends the pass, writes the visibility answers and carries drawn pictures to where they belong.
    pub(super) fn finish(&mut self, state: &mut State) -> Result<(), String> {
        self.end(state);
        self.queries.answer(state)?;
        state.barrier()?;
        self.targets.empty_joined(state)?;
        let colors = self.targets.pass.color_attachments.iter().flatten();
        let deep = self.targets.pass.depth_attachment.iter();
        let written: Vec<u64> = colors
            .chain(deep)
            .flat_map(|target| [Some(target.texture_handle), target.resolve_handle])
            .flatten()
            .collect();
        for handle in written {
            vulkan_transfer::written(state, handle)?;
        }
        Ok(())
    }
}

/// Collects where answers are asked for and counts the actions.
fn survey(actions: &[RenderAction], asked: &mut Vec<VisibilityTarget>) -> usize {
    let mut count = 0;
    for action in actions {
        count += 1;
        match action {
            RenderAction::SetVisibility(Some(target)) => asked.push(*target),
            RenderAction::Group(inner) => count += survey(inner, asked),
            _ => {}
        }
    }
    count
}

fn clear_color(format: vk::Format, target: &RenderAttachmentSpec) -> vk::ClearValue {
    let color = target.clear_color;
    let channels = [color.red, color.green, color.blue, color.alpha];
    let name = format!("{format:?}");
    let value = if name.contains("UINT") {
        vk::ClearColorValue {
            uint32: channels.map(|channel| channel as u32),
        }
    } else if name.contains("SINT") {
        vk::ClearColorValue {
            int32: channels.map(|channel| channel as i32),
        }
    } else {
        vk::ClearColorValue {
            float32: channels.map(|channel| channel as f32),
        }
    };
    vk::ClearValue { color: value }
}
