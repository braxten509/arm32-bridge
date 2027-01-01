//! The render passes of the Vulkan way, one for each set of attachment kinds and actions, kept.
//!
//! Used by `super::vulkan_render`, which draws in them, and `super::vulkan_pipelines`, which compiles
//! against a pass of the same formats. Uses `crate::apple::graphics::vulkan`'s device.
//!
//! Every pass has one subpass in which the colors can also be read back, for shaders that look at the
//! pixel they draw over, and every picture stays in the general layout.
//!
//! Main parts, in order: `ColorKey`, `DepthKey`, `PassKey` and making a pass from a key.

use ash::vk;

use super::constants::{LOAD_ACTION_CLEAR, LOAD_ACTION_DONT_CARE};
use super::vulkan_backend::{said, State};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct ColorKey {
    pub(super) format: vk::Format,
    pub(super) load: usize,
    pub(super) store: bool,
    pub(super) resolve: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct DepthKey {
    pub(super) format: vk::Format,
    pub(super) depth_load: usize,
    pub(super) depth_store: bool,
    pub(super) stencil_load: usize,
    pub(super) stencil_store: bool,
    pub(super) resolve: bool,
    pub(super) resolve_depth: bool,
    pub(super) resolve_stencil: bool,
    pub(super) depth_resolve_filter: usize,
    pub(super) stencil_resolve_filter: usize,
}

/// What a render pass is made of.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct PassKey {
    pub(super) colors: Vec<Option<ColorKey>>,
    pub(super) depth: Option<DepthKey>,
    pub(super) samples: u32,
    /// Views drawn at once (vertex amplification); 1 without.
    pub(super) views: u32,
}

impl PassKey {
    /// The pass pipelines are compiled against: the same formats, whatever the actions.
    pub(super) fn shape(&self) -> PassKey {
        let colors = self
            .colors
            .iter()
            .map(|color| {
                color.map(|color| ColorKey {
                    load: LOAD_ACTION_DONT_CARE,
                    store: false,
                    resolve: false,
                    ..color
                })
            })
            .collect();
        let depth = self.depth.map(|depth| DepthKey {
            depth_load: LOAD_ACTION_DONT_CARE,
            depth_store: false,
            stencil_load: LOAD_ACTION_DONT_CARE,
            stencil_store: false,
            resolve: false,
            resolve_depth: false,
            resolve_stencil: false,
            depth_resolve_filter: 0,
            stencil_resolve_filter: 0,
            ..depth
        });
        PassKey {
            colors,
            depth,
            samples: self.samples,
            views: self.views,
        }
    }
}

fn load_op(action: usize) -> vk::AttachmentLoadOp {
    match action {
        LOAD_ACTION_CLEAR => vk::AttachmentLoadOp::CLEAR,
        LOAD_ACTION_DONT_CARE => vk::AttachmentLoadOp::DONT_CARE,
        _ => vk::AttachmentLoadOp::LOAD,
    }
}

fn store_op(stores: bool) -> vk::AttachmentStoreOp {
    if stores {
        vk::AttachmentStoreOp::STORE
    } else {
        vk::AttachmentStoreOp::DONT_CARE
    }
}

fn description(format: vk::Format, samples: vk::SampleCountFlags) -> vk::AttachmentDescription2<'static> {
    vk::AttachmentDescription2::default()
        .format(format)
        .samples(samples)
        .load_op(vk::AttachmentLoadOp::DONT_CARE)
        .store_op(vk::AttachmentStoreOp::DONT_CARE)
        .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
        .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
        .initial_layout(vk::ImageLayout::GENERAL)
        .final_layout(vk::ImageLayout::GENERAL)
}

fn reference(attachment: u32, aspect: vk::ImageAspectFlags) -> vk::AttachmentReference2<'static> {
    vk::AttachmentReference2::default()
        .attachment(attachment)
        .layout(vk::ImageLayout::GENERAL)
        .aspect_mask(aspect)
}

impl State {
    /// The render pass for `key`. Its attachments are the colors, their resolves, the depth and its
    /// resolve, each only where the key has one.
    pub(super) fn render_pass(&mut self, key: &PassKey) -> Result<vk::RenderPass, String> {
        if let Some(&pass) = self.passes.get(key) {
            return Ok(pass);
        }
        let samples = vk::SampleCountFlags::from_raw(key.samples.max(1));
        let unused = reference(vk::ATTACHMENT_UNUSED, vk::ImageAspectFlags::COLOR);
        let mut attachments = Vec::new();
        let mut colors = Vec::new();
        for color in &key.colors {
            let Some(color) = color else {
                colors.push(unused);
                continue;
            };
            colors.push(reference(attachments.len() as u32, vk::ImageAspectFlags::COLOR));
            attachments.push(
                description(color.format, samples)
                    .load_op(load_op(color.load))
                    .store_op(store_op(color.store)),
            );
        }
        let mut resolves = Vec::new();
        if key.colors.iter().flatten().any(|color| color.resolve) {
            for color in &key.colors {
                let Some(color) = color.filter(|color| color.resolve) else {
                    resolves.push(unused);
                    continue;
                };
                resolves.push(reference(attachments.len() as u32, vk::ImageAspectFlags::COLOR));
                attachments.push(
                    description(color.format, vk::SampleCountFlags::TYPE_1).store_op(vk::AttachmentStoreOp::STORE),
                );
            }
        }
        let mut depth_reference = None;
        let mut depth_resolve = None;
        if let Some(depth) = key.depth {
            let aspects = aspects_of(depth.format);
            depth_reference = Some(reference(attachments.len() as u32, aspects));
            attachments.push(
                description(depth.format, samples)
                    .load_op(load_op(depth.depth_load))
                    .store_op(store_op(depth.depth_store))
                    .stencil_load_op(load_op(depth.stencil_load))
                    .stencil_store_op(store_op(depth.stencil_store)),
            );
            if depth.resolve {
                depth_resolve = Some(reference(attachments.len() as u32, aspects));
                attachments.push(
                    description(depth.format, vk::SampleCountFlags::TYPE_1)
                        .store_op(vk::AttachmentStoreOp::STORE)
                        .stencil_store_op(vk::AttachmentStoreOp::STORE),
                );
            }
        }
        let (depth_mode, stencil_mode) = key.depth.map_or(
            (vk::ResolveModeFlags::SAMPLE_ZERO, vk::ResolveModeFlags::SAMPLE_ZERO),
            |depth| choose_depth_stencil_resolve_modes(&self.device.features, depth),
        );
        let mut resolving = vk::SubpassDescriptionDepthStencilResolve::default()
            .depth_resolve_mode(depth_mode)
            .stencil_resolve_mode(stencil_mode);
        let mut subpass = vk::SubpassDescription2::default()
            .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
            .color_attachments(&colors)
            .input_attachments(&colors);
        if !resolves.is_empty() {
            subpass = subpass.resolve_attachments(&resolves);
        }
        if let Some(depth) = depth_reference.as_ref() {
            subpass = subpass.depth_stencil_attachment(depth);
        }
        // One bit a view; each view draws into the layer of its own number.
        let views = if key.views > 1 {
            (1u32 << key.views.min(8)) - 1
        } else {
            0
        };
        subpass = subpass.view_mask(views);
        if let Some(resolved) = depth_resolve.as_ref() {
            resolving = resolving.depth_stencil_resolve_attachment(resolved);
            subpass = subpass.push_next(&mut resolving);
        }
        let subpasses = [subpass];
        // Lets a barrier between two draws make drawn colors readable.
        let own = [vk::SubpassDependency2::default()
            .src_subpass(0)
            .dst_subpass(0)
            .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
            .dst_stage_mask(vk::PipelineStageFlags::FRAGMENT_SHADER)
            .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
            .dst_access_mask(vk::AccessFlags::INPUT_ATTACHMENT_READ)
            .dependency_flags(if views != 0 {
                vk::DependencyFlags::BY_REGION | vk::DependencyFlags::VIEW_LOCAL
            } else {
                vk::DependencyFlags::BY_REGION
            })];
        let together = [views];
        let mut made = vk::RenderPassCreateInfo2::default()
            .attachments(&attachments)
            .subpasses(&subpasses)
            .dependencies(&own);
        if views != 0 {
            made = made.correlated_view_masks(&together);
        }
        let pass = unsafe { self.device.logical.create_render_pass2(&made, None) }.map_err(said)?;
        self.passes.insert(key.clone(), pass);
        Ok(pass)
    }
}

/// The aspects a depth or stencil format has.
pub(super) fn aspects_of(format: vk::Format) -> vk::ImageAspectFlags {
    match format {
        vk::Format::S8_UINT => vk::ImageAspectFlags::STENCIL,
        vk::Format::D16_UNORM | vk::Format::D32_SFLOAT => vk::ImageAspectFlags::DEPTH,
        _ => vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL,
    }
}

const RESOLVE_FILTER_MIN: usize = 1;
const RESOLVE_FILTER_MAX: usize = 2;
const STENCIL_FILTER_DEPTH_RESOLVED: usize = 1;

fn choose_depth_stencil_resolve_modes(
    features: &crate::apple::graphics::vulkan::device::Features,
    depth: DepthKey,
) -> (vk::ResolveModeFlags, vk::ResolveModeFlags) {
    let aspects = aspects_of(depth.format);
    let has_depth = aspects.contains(vk::ImageAspectFlags::DEPTH);
    let has_stencil = aspects.contains(vk::ImageAspectFlags::STENCIL);
    let supported_depth = vk::ResolveModeFlags::from_raw(features.depth_resolve_modes);
    let supported_stencil = vk::ResolveModeFlags::from_raw(features.stencil_resolve_modes);

    let mut depth_mode = if !has_depth || (!depth.resolve_depth && features.independent_resolve_none) {
        vk::ResolveModeFlags::NONE
    } else {
        match depth.depth_resolve_filter {
            RESOLVE_FILTER_MIN if supported_depth.contains(vk::ResolveModeFlags::MIN) => vk::ResolveModeFlags::MIN,
            RESOLVE_FILTER_MAX if supported_depth.contains(vk::ResolveModeFlags::MAX) => vk::ResolveModeFlags::MAX,
            _ => vk::ResolveModeFlags::SAMPLE_ZERO,
        }
    };

    let mut stencil_mode = if !has_stencil || (!depth.resolve_stencil && features.independent_resolve_none) {
        vk::ResolveModeFlags::NONE
    } else if depth.stencil_resolve_filter == STENCIL_FILTER_DEPTH_RESOLVED {
        match depth_mode {
            vk::ResolveModeFlags::MIN if supported_stencil.contains(vk::ResolveModeFlags::MIN) => {
                vk::ResolveModeFlags::MIN
            }
            vk::ResolveModeFlags::MAX if supported_stencil.contains(vk::ResolveModeFlags::MAX) => {
                vk::ResolveModeFlags::MAX
            }
            _ => vk::ResolveModeFlags::SAMPLE_ZERO,
        }
    } else {
        vk::ResolveModeFlags::SAMPLE_ZERO
    };

    // Vulkan requires matching modes when both aspects resolve and `independentResolve` is false.
    if !features.independent_resolve
        && depth_mode != vk::ResolveModeFlags::NONE
        && stencil_mode != vk::ResolveModeFlags::NONE
        && depth_mode != stencil_mode
    {
        if supported_stencil.contains(depth_mode) {
            stencil_mode = depth_mode;
        } else {
            depth_mode = vk::ResolveModeFlags::SAMPLE_ZERO;
            stencil_mode = vk::ResolveModeFlags::SAMPLE_ZERO;
        }
    }

    (depth_mode, stencil_mode)
}
