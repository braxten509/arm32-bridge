//! Every texture and sampler in one descriptor set, each at a numbered place, and the layouts.
//!
//! Used by `crate::apple::graphics::metal`'s `vulkan_*` files; a shader finds a texture by the number
//! of its place, which a game keeps in argument buffers as it likes. Uses `super::device` and `ash`.
//!
//! The pipeline layout every pipeline shares has set 0 with each stage's root table (binding 0 for
//! vertex and compute, 1 for fragment), set 1 with the big arrays, and set 2 with a pass's own colors.
//! Tile kernels use a second layout, whose set 2 holds those colors as storage images.
//!
//! Main parts, in order: the bindings' numbers, `Pools` (small sets made as needed), and `BigSet`.

use ash::vk;

use super::device::Device;
use crate::apple::graphics::metal_shaders::root_table::PLAIN_SAMPLERS_FROM;

pub(crate) const SAMPLED_BINDING: u32 = 0;
pub(crate) const STORAGE_BINDING: u32 = 1;
const SAMPLER_BINDING: u32 = 2;
const TEXEL_BINDING: u32 = 3;
const STORAGE_TEXEL_BINDING: u32 = 4;
/// How many color attachments a shader can read back.
pub(crate) const INPUT_PLACES: u32 = 8;

const MOST_TEXTURES: u32 = 16384;
const MOST_SAMPLERS: u32 = PLAIN_SAMPLERS_FROM;
const SETS_PER_POOL: u32 = 64;
/// Arrays of the big set.
const BIG_ARRAYS: u32 = 5;

/// Descriptor sets of one layout, taken from as many pools as it needs.
pub(crate) struct Pools {
    layout: vk::DescriptorSetLayout,
    sizes: vk::DescriptorPoolSize,
    pools: Vec<vk::DescriptorPool>,
}

impl Pools {
    fn new(layout: vk::DescriptorSetLayout, kind: vk::DescriptorType, per_set: u32) -> Self {
        let sizes = vk::DescriptorPoolSize {
            ty: kind,
            descriptor_count: per_set * SETS_PER_POOL,
        };
        Self {
            layout,
            sizes,
            pools: Vec::new(),
        }
    }

    /// A new set, with the pool it has to go back to.
    pub(crate) fn take(&mut self, device: &Device) -> Result<(vk::DescriptorPool, vk::DescriptorSet), vk::Result> {
        let layouts = [self.layout];
        for &pool in self.pools.iter().rev() {
            let asked = vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(pool)
                .set_layouts(&layouts);
            if let Ok(sets) = unsafe { device.logical.allocate_descriptor_sets(&asked) } {
                return Ok((pool, sets[0]));
            }
        }
        let sizes = [self.sizes];
        let made = vk::DescriptorPoolCreateInfo::default()
            .flags(vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET)
            .max_sets(SETS_PER_POOL)
            .pool_sizes(&sizes);
        let pool = unsafe { device.logical.create_descriptor_pool(&made, None) }?;
        self.pools.push(pool);
        let asked = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(pool)
            .set_layouts(&layouts);
        let sets = unsafe { device.logical.allocate_descriptor_sets(&asked) }?;
        Ok((pool, sets[0]))
    }
}

/// Numbered places that are given out and taken back.
struct Places {
    free: Vec<u32>,
    next: u32,
    end: u32,
}

impl Places {
    /// Place 0 stays with a stand-in, so that an unset slot reads something harmless.
    fn new(end: u32) -> Self {
        Self {
            free: Vec::new(),
            next: 1,
            end,
        }
    }

    fn take(&mut self) -> Option<u32> {
        self.free.pop().or_else(|| {
            let place = (self.next < self.end).then_some(self.next)?;
            self.next += 1;
            Some(place)
        })
    }
}

/// The big set, the layouts and the pools.
pub(crate) struct BigSet {
    pub(crate) pipeline_layout: vk::PipelineLayout,
    pub(crate) set: vk::DescriptorSet,
    /// Sets that point at one buffer of root tables each.
    pub(crate) root_sets: Pools,
    /// Sets that point at the colors of one pass.
    pub(crate) input_sets: Pools,
    /// The layout of a tile kernel, and its sets 2.
    pub(crate) tile_layout: vk::PipelineLayout,
    pub(crate) tile_sets: Pools,
    textures: Places,
    samplers: Places,
}

impl BigSet {
    pub(crate) fn new(device: &Device) -> Result<Self, vk::Result> {
        let (textures, samplers) = capacities(device);
        let logical = &device.logical;
        let binding = |number: u32, kind: vk::DescriptorType, count: u32, stages: vk::ShaderStageFlags| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(number)
                .descriptor_type(kind)
                .descriptor_count(count)
                .stage_flags(stages)
        };
        let all = vk::ShaderStageFlags::ALL;

        let root_bindings = [0, 1].map(|number| binding(number, vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC, 1, all));
        let root = vk::DescriptorSetLayoutCreateInfo::default().bindings(&root_bindings);
        let root_layout = unsafe { logical.create_descriptor_set_layout(&root, None) }?;

        let kinds = [
            (SAMPLED_BINDING, vk::DescriptorType::SAMPLED_IMAGE, textures),
            (STORAGE_BINDING, vk::DescriptorType::STORAGE_IMAGE, textures),
            (
                SAMPLER_BINDING,
                vk::DescriptorType::SAMPLER,
                PLAIN_SAMPLERS_FROM + samplers,
            ),
            (TEXEL_BINDING, vk::DescriptorType::UNIFORM_TEXEL_BUFFER, textures),
            (
                STORAGE_TEXEL_BINDING,
                vk::DescriptorType::STORAGE_TEXEL_BUFFER,
                textures,
            ),
        ];
        let big_bindings = kinds.map(|(number, kind, count)| binding(number, kind, count, all));
        let flags = [vk::DescriptorBindingFlags::PARTIALLY_BOUND
            | vk::DescriptorBindingFlags::UPDATE_AFTER_BIND
            | vk::DescriptorBindingFlags::UPDATE_UNUSED_WHILE_PENDING; BIG_ARRAYS as usize];
        let mut with_flags = vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&flags);
        let big = vk::DescriptorSetLayoutCreateInfo::default()
            .flags(vk::DescriptorSetLayoutCreateFlags::UPDATE_AFTER_BIND_POOL)
            .bindings(&big_bindings)
            .push_next(&mut with_flags);
        let big_layout = unsafe { logical.create_descriptor_set_layout(&big, None) }?;

        let input_bindings: Vec<_> = (0..INPUT_PLACES)
            .map(|number| {
                binding(
                    number,
                    vk::DescriptorType::INPUT_ATTACHMENT,
                    1,
                    vk::ShaderStageFlags::FRAGMENT,
                )
            })
            .collect();
        let input_flags = [vk::DescriptorBindingFlags::PARTIALLY_BOUND; INPUT_PLACES as usize];
        let mut input_with_flags = vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&input_flags);
        let inputs = vk::DescriptorSetLayoutCreateInfo::default()
            .bindings(&input_bindings)
            .push_next(&mut input_with_flags);
        let inputs_layout = unsafe { logical.create_descriptor_set_layout(&inputs, None) }?;

        let layouts = [root_layout, big_layout, inputs_layout];
        let made = vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts);
        let pipeline_layout = unsafe { logical.create_pipeline_layout(&made, None) }?;

        let tile_bindings: Vec<_> = (0..INPUT_PLACES)
            .map(|number| {
                binding(
                    number,
                    vk::DescriptorType::STORAGE_IMAGE,
                    1,
                    vk::ShaderStageFlags::COMPUTE,
                )
            })
            .collect();
        let mut tile_with_flags = vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&input_flags);
        let tiles = vk::DescriptorSetLayoutCreateInfo::default()
            .bindings(&tile_bindings)
            .push_next(&mut tile_with_flags);
        let tiles_layout = unsafe { logical.create_descriptor_set_layout(&tiles, None) }?;
        let layouts = [root_layout, big_layout, tiles_layout];
        let made = vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts);
        let tile_layout = unsafe { logical.create_pipeline_layout(&made, None) }?;

        let sizes = kinds.map(|(_, kind, count)| vk::DescriptorPoolSize {
            ty: kind,
            descriptor_count: count,
        });
        let pool = vk::DescriptorPoolCreateInfo::default()
            .flags(vk::DescriptorPoolCreateFlags::UPDATE_AFTER_BIND)
            .max_sets(1)
            .pool_sizes(&sizes);
        let pool = unsafe { logical.create_descriptor_pool(&pool, None) }?;
        let big_layouts = [big_layout];
        let asked = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(pool)
            .set_layouts(&big_layouts);
        let set = unsafe { logical.allocate_descriptor_sets(&asked) }?[0];
        Ok(Self {
            pipeline_layout,
            set,
            root_sets: Pools::new(root_layout, vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC, 2),
            input_sets: Pools::new(inputs_layout, vk::DescriptorType::INPUT_ATTACHMENT, INPUT_PLACES),
            tile_layout,
            tile_sets: Pools::new(tiles_layout, vk::DescriptorType::STORAGE_IMAGE, INPUT_PLACES),
            textures: Places::new(textures),
            samplers: Places::new(samplers),
        })
    }

    pub(crate) fn take_texture_place(&mut self) -> Option<u32> {
        self.textures.take()
    }

    pub(crate) fn give_texture_place(&mut self, place: u32) {
        if place != 0 {
            self.textures.free.push(place);
        }
    }

    pub(crate) fn take_sampler_place(&mut self) -> Option<u32> {
        self.samplers.take()
    }

    pub(crate) fn give_sampler_place(&mut self, place: u32) {
        if place != 0 {
            self.samplers.free.push(place);
        }
    }

    /// Puts a picture at a place, to be sampled or, with `storage`, to be written.
    pub(crate) fn put_image(&self, device: &Device, place: u32, view: vk::ImageView, storage: bool) {
        let image = [vk::DescriptorImageInfo::default()
            .image_view(view)
            .image_layout(vk::ImageLayout::GENERAL)];
        let (binding, kind) = if storage {
            (STORAGE_BINDING, vk::DescriptorType::STORAGE_IMAGE)
        } else {
            (SAMPLED_BINDING, vk::DescriptorType::SAMPLED_IMAGE)
        };
        let write = vk::WriteDescriptorSet::default()
            .dst_set(self.set)
            .dst_binding(binding)
            .dst_array_element(place)
            .descriptor_type(kind)
            .image_info(&image);
        unsafe { device.logical.update_descriptor_sets(&[write], &[]) };
    }

    pub(crate) fn put_sampler(&self, device: &Device, place: u32, sampler: vk::Sampler) {
        let image = [vk::DescriptorImageInfo::default().sampler(sampler)];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(self.set)
            .dst_binding(SAMPLER_BINDING)
            .dst_array_element(place)
            .descriptor_type(vk::DescriptorType::SAMPLER)
            .image_info(&image);
        unsafe { device.logical.update_descriptor_sets(&[write], &[]) };
    }

    /// Puts a view of a buffer's bytes at a place.
    pub(crate) fn put_texels(&self, device: &Device, place: u32, view: vk::BufferView, storage: bool) {
        let views = [view];
        let (binding, kind) = if storage {
            (STORAGE_TEXEL_BINDING, vk::DescriptorType::STORAGE_TEXEL_BUFFER)
        } else {
            (TEXEL_BINDING, vk::DescriptorType::UNIFORM_TEXEL_BUFFER)
        };
        let write = vk::WriteDescriptorSet::default()
            .dst_set(self.set)
            .dst_binding(binding)
            .dst_array_element(place)
            .descriptor_type(kind)
            .texel_buffer_view(&views);
        unsafe { device.logical.update_descriptor_sets(&[write], &[]) };
    }
}

/// How many textures and samplers the big set holds on this chip.
fn capacities(device: &Device) -> (u32, u32) {
    let mut indexing = vk::PhysicalDeviceDescriptorIndexingProperties::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut indexing);
    unsafe {
        device
            .instance
            .get_physical_device_properties2(device.physical, &mut properties)
    };
    let textures = [
        MOST_TEXTURES,
        indexing.max_per_stage_descriptor_update_after_bind_sampled_images / 2,
        indexing.max_descriptor_set_update_after_bind_sampled_images / 2,
        indexing.max_per_stage_descriptor_update_after_bind_storage_images / 2,
        indexing.max_descriptor_set_update_after_bind_storage_images / 2,
        indexing.max_per_stage_update_after_bind_resources / (BIG_ARRAYS + 1),
    ];
    let samplers = [
        MOST_SAMPLERS,
        indexing
            .max_per_stage_descriptor_update_after_bind_samplers
            .saturating_sub(PLAIN_SAMPLERS_FROM),
        indexing
            .max_descriptor_set_update_after_bind_samplers
            .saturating_sub(PLAIN_SAMPLERS_FROM),
    ];
    let least = |numbers: &[u32]| numbers.iter().copied().min().unwrap_or(0).max(2);
    (least(&textures), least(&samplers))
}
