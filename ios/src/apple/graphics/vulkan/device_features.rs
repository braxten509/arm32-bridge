//! What a graphics chip offers, read before its device is made, and the switches to ask for it.
//!
//! Used by `super::device`. Uses `ash`. A chip that lacks something the Metal way cannot do without
//! is refused here by name, and the OpenGL ES way is used as before.
//!
//! Main parts, in order: `Features`, `Wanted` (the chained structures), `read` and `what_is_missing`.

use std::ffi::CStr;

use ash::vk;

/// What the chosen chip can do beyond what every chip used here does.
#[derive(Clone, Copy, Default)]
// Some are only asked after by the shader side's options.
#[allow(dead_code)]
pub(crate) struct Features {
    /// Vulkan 1.3: cull mode, front face, depth and stencil rules, topology and strides set per draw.
    pub dynamic_state: bool,
    pub multi_viewport: bool,
    pub output_layer: bool,
    pub output_viewport: bool,
    pub fill_lines: bool,
    pub depth_clamp: bool,
    pub depth_bias_clamp: bool,
    pub dual_source_blend: bool,
    pub anisotropy: bool,
    pub mirror_clamp: bool,
    pub bc_textures: bool,
    pub astc_textures: bool,
    pub etc2_textures: bool,
    pub cube_array: bool,
    pub exact_occlusion: bool,
    pub sample_shading: bool,
    pub first_instance_indirect: bool,
    pub vertex_stores: bool,
    pub fragment_stores: bool,
    pub barycentric: bool,
    pub interlock: bool,
    pub divisor: bool,
    pub zero_divisor: bool,
    pub int16: bool,
    pub int8: bool,
    pub float16: bool,
    pub storage16: bool,
    pub storage8: bool,
    pub subgroup_size: u32,
    pub image_without_format: bool,
    pub stencil_export: bool,
    pub android_memory: bool,
    pub foreign_queue: bool,
    pub semaphore_files: bool,
    pub clip_distance: bool,
    pub alpha_to_one: bool,
    pub multiview: bool,
    pub tessellation: bool,
    /// The `geometryShader` feature, which reading a primitive's number asks for.
    pub primitive_id: bool,
    /// Lines drawn by the diamond-exit rule, as Metal draws them.
    pub bresenham_lines: bool,
    /// `VK_EXT_sample_locations`.
    pub sample_locations: bool,
    /// The sample counts whose places it sets, one bit each.
    pub sample_location_counts: u32,
    /// `shaderBufferFloat32AtomicAdd`.
    pub atomic_float: bool,
    /// `shaderDemoteToHelperInvocation`.
    pub demote: bool,
    pub int64_atomics: bool,
    pub min_lod: bool,
    pub non_uniform_storage: bool,
    /// The `VkSubgroupFeatureFlags` the chip's subgroups carry out.
    pub subgroup_operations: u32,
    /// `textureCompressionASTC_HDR`.
    pub astc_hdr_textures: bool,
    /// Supported `VkResolveModeFlags` for depth and stencil multisample resolve.
    pub depth_resolve_modes: u32,
    pub stencil_resolve_modes: u32,
    pub independent_resolve_none: bool,
    pub independent_resolve: bool,
}

/// Every structure of switches, chained for asking and for making the device.
#[derive(Default)]
pub(super) struct Wanted {
    pub core: vk::PhysicalDeviceFeatures,
    pub eleven: vk::PhysicalDeviceVulkan11Features<'static>,
    pub twelve: vk::PhysicalDeviceVulkan12Features<'static>,
    pub thirteen: vk::PhysicalDeviceVulkan13Features<'static>,
    pub maintenance: vk::PhysicalDeviceMaintenance4Features<'static>,
    pub barycentric: vk::PhysicalDeviceFragmentShaderBarycentricFeaturesKHR<'static>,
    pub interlock: vk::PhysicalDeviceFragmentShaderInterlockFeaturesEXT<'static>,
    pub lines: vk::PhysicalDeviceLineRasterizationFeaturesKHR<'static>,
    pub divisor: vk::PhysicalDeviceVertexAttributeDivisorFeaturesEXT<'static>,
    pub atomic_float: vk::PhysicalDeviceShaderAtomicFloatFeaturesEXT<'static>,
}

/// What `read` found out about one chip.
pub(super) struct Offer {
    pub features: Features,
    pub wanted: Wanted,
    /// The device extensions to switch on.
    pub extensions: Vec<&'static CStr>,
    /// The first thing missing that the Metal way needs.
    pub missing: Option<&'static str>,
}

/// Asks the chip what it can do. `version` is what both it and the instance speak.
pub(super) fn read(instance: &ash::Instance, physical: vk::PhysicalDevice, version: u32) -> Offer {
    let listed = unsafe { instance.enumerate_device_extension_properties(physical) }.unwrap_or_default();
    let has = |name: &CStr| {
        listed
            .iter()
            .any(|extension| extension.extension_name_as_c_str().is_ok_and(|found| found == name))
    };
    let newer = version >= vk::API_VERSION_1_3;
    let mut extensions = Vec::new();
    let mut take = |name: &'static CStr| {
        let found = has(name);
        if found {
            extensions.push(name);
        }
        found
    };
    let maintenance = newer || take(ash::khr::maintenance4::NAME);
    let barycentric = take(ash::khr::fragment_shader_barycentric::NAME);
    let interlock = take(ash::ext::fragment_shader_interlock::NAME);
    let lines = take(ash::khr::line_rasterization::NAME) || take(ash::ext::line_rasterization::NAME);
    let divisor = take(ash::ext::vertex_attribute_divisor::NAME);
    let stencil_export = take(ash::ext::shader_stencil_export::NAME);
    let foreign_queue = take(ash::ext::queue_family_foreign::NAME);
    let android_memory = foreign_queue && take(ash::android::external_memory_android_hardware_buffer::NAME);
    let semaphore_files = take(ash::khr::external_semaphore_fd::NAME);
    let sample_locations = take(ash::ext::sample_locations::NAME);
    let atomic_float = take(ash::ext::shader_atomic_float::NAME);

    let mut wanted = Wanted::default();
    {
        let mut asked = vk::PhysicalDeviceFeatures2::default()
            .push_next(&mut wanted.eleven)
            .push_next(&mut wanted.twelve);
        if newer {
            asked = asked.push_next(&mut wanted.thirteen);
        } else if maintenance {
            asked = asked.push_next(&mut wanted.maintenance);
        }
        if barycentric {
            asked = asked.push_next(&mut wanted.barycentric);
        }
        if interlock {
            asked = asked.push_next(&mut wanted.interlock);
        }
        if lines {
            asked = asked.push_next(&mut wanted.lines);
        }
        if divisor {
            asked = asked.push_next(&mut wanted.divisor);
        }
        if atomic_float {
            asked = asked.push_next(&mut wanted.atomic_float);
        }
        unsafe { instance.get_physical_device_features2(physical, &mut asked) };
        wanted.core = asked.features;
    }
    let mut subgroup = vk::PhysicalDeviceSubgroupProperties::default();
    let mut depth_resolve = vk::PhysicalDeviceDepthStencilResolveProperties::default();
    let mut placing = vk::PhysicalDeviceSampleLocationsPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceProperties2::default()
        .push_next(&mut subgroup)
        .push_next(&mut depth_resolve);
    if sample_locations {
        properties = properties.push_next(&mut placing);
    }
    unsafe { instance.get_physical_device_properties2(physical, &mut properties) };

    let yes = |switch: vk::Bool32| switch == vk::TRUE;
    let core = wanted.core;
    let features = Features {
        dynamic_state: newer,
        multi_viewport: yes(core.multi_viewport),
        output_layer: yes(wanted.twelve.shader_output_layer),
        output_viewport: yes(wanted.twelve.shader_output_viewport_index) && yes(core.multi_viewport),
        fill_lines: yes(core.fill_mode_non_solid),
        depth_clamp: yes(core.depth_clamp),
        depth_bias_clamp: yes(core.depth_bias_clamp),
        dual_source_blend: yes(core.dual_src_blend),
        anisotropy: yes(core.sampler_anisotropy),
        mirror_clamp: yes(wanted.twelve.sampler_mirror_clamp_to_edge),
        bc_textures: yes(core.texture_compression_bc),
        astc_textures: yes(core.texture_compression_astc_ldr),
        etc2_textures: yes(core.texture_compression_etc2),
        cube_array: yes(core.image_cube_array),
        exact_occlusion: yes(core.occlusion_query_precise),
        sample_shading: yes(core.sample_rate_shading),
        first_instance_indirect: yes(core.draw_indirect_first_instance),
        vertex_stores: yes(core.vertex_pipeline_stores_and_atomics),
        fragment_stores: yes(core.fragment_stores_and_atomics),
        barycentric: barycentric && yes(wanted.barycentric.fragment_shader_barycentric),
        interlock: interlock && yes(wanted.interlock.fragment_shader_pixel_interlock),
        divisor: divisor && yes(wanted.divisor.vertex_attribute_instance_rate_divisor),
        zero_divisor: divisor && yes(wanted.divisor.vertex_attribute_instance_rate_zero_divisor),
        int16: yes(core.shader_int16),
        int8: yes(wanted.twelve.shader_int8),
        float16: yes(wanted.twelve.shader_float16),
        storage16: yes(wanted.eleven.storage_buffer16_bit_access),
        storage8: yes(wanted.twelve.storage_buffer8_bit_access),
        subgroup_size: subgroup.subgroup_size,
        image_without_format: yes(core.shader_storage_image_read_without_format)
            && yes(core.shader_storage_image_write_without_format),
        stencil_export,
        android_memory,
        foreign_queue,
        semaphore_files,
        clip_distance: yes(core.shader_clip_distance),
        alpha_to_one: yes(core.alpha_to_one),
        multiview: yes(wanted.eleven.multiview),
        tessellation: yes(core.tessellation_shader),
        primitive_id: yes(core.geometry_shader),
        bresenham_lines: lines && yes(wanted.lines.bresenham_lines),
        sample_locations,
        sample_location_counts: placing.sample_location_sample_counts.as_raw(),
        atomic_float: atomic_float && yes(wanted.atomic_float.shader_buffer_float32_atomic_add),
        demote: newer && yes(wanted.thirteen.shader_demote_to_helper_invocation),
        int64_atomics: yes(wanted.twelve.shader_buffer_int64_atomics),
        min_lod: yes(core.shader_resource_min_lod),
        non_uniform_storage: yes(wanted.twelve.shader_storage_image_array_non_uniform_indexing),
        subgroup_operations: subgroup.supported_operations.as_raw(),
        astc_hdr_textures: newer && yes(wanted.thirteen.texture_compression_astc_hdr),
        depth_resolve_modes: depth_resolve.supported_depth_resolve_modes.as_raw(),
        stencil_resolve_modes: depth_resolve.supported_stencil_resolve_modes.as_raw(),
        independent_resolve_none: yes(depth_resolve.independent_resolve_none),
        independent_resolve: yes(depth_resolve.independent_resolve),
    };
    let missing = what_is_missing(&wanted, newer, maintenance);
    Offer {
        features,
        wanted,
        extensions,
        missing,
    }
}

/// The first thing the Metal way cannot do without and the chip does not have.
fn what_is_missing(wanted: &Wanted, newer: bool, maintenance: bool) -> Option<&'static str> {
    let twelve = &wanted.twelve;
    let local_size = if newer {
        wanted.thirteen.maintenance4
    } else {
        wanted.maintenance.maintenance4
    };
    let needed = [
        (twelve.buffer_device_address, "bufferDeviceAddress"),
        (twelve.descriptor_indexing, "descriptorIndexing"),
        (twelve.runtime_descriptor_array, "runtimeDescriptorArray"),
        (
            twelve.descriptor_binding_partially_bound,
            "descriptorBindingPartiallyBound",
        ),
        (
            twelve.descriptor_binding_sampled_image_update_after_bind,
            "updateAfterBind for sampled images",
        ),
        (
            twelve.descriptor_binding_storage_image_update_after_bind,
            "updateAfterBind for storage images",
        ),
        (
            twelve.descriptor_binding_uniform_texel_buffer_update_after_bind,
            "updateAfterBind for texel buffers",
        ),
        (
            twelve.descriptor_binding_storage_texel_buffer_update_after_bind,
            "updateAfterBind for storage texel buffers",
        ),
        (
            twelve.descriptor_binding_update_unused_while_pending,
            "descriptorBindingUpdateUnusedWhilePending",
        ),
        (
            twelve.shader_sampled_image_array_non_uniform_indexing,
            "non-uniform indexing of images",
        ),
        (twelve.scalar_block_layout, "scalarBlockLayout"),
        (twelve.timeline_semaphore, "timelineSemaphore"),
        (wanted.core.shader_int64, "shaderInt64"),
        // Metal blends and masks each target on its own.
        (wanted.core.independent_blend, "independentBlend"),
        (if maintenance { local_size } else { vk::FALSE }, "maintenance4"),
    ];
    needed
        .iter()
        .find(|(switch, _)| *switch != vk::TRUE)
        .map(|&(_, name)| name)
}
