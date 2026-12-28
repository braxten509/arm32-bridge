//! The graphics chip that draws: finding it, asking it, and the one device and queue made on it.
//!
//! Used by `crate::apple::graphics::metal::vulkan_backend` and the other parts here. Uses
//! `super::{loader, device_features}` and `ash`. A system that lacks something needed gets an error
//! that says what, and Metal then runs over OpenGL ES.
//!
//! Main parts, in order: `Device`, `open` (instance, choice, logical device) and small questions.

use ash::vk;

pub(crate) use super::device_features::Features;
use super::device_features::{self, Offer, Wanted};
use super::loader;

/// The oldest Vulkan this way of drawing runs on.
const OLDEST_VERSION: u32 = vk::API_VERSION_1_2;
const APPLICATION_NAME: &std::ffi::CStr = c"Game Bridge";

/// The one device, its queue, and what it can do. It lives as long as the process.
pub(crate) struct Device {
    /// Kept so that the library's functions stay good.
    _entry: ash::Entry,
    pub(crate) instance: ash::Instance,
    pub(crate) physical: vk::PhysicalDevice,
    pub(crate) logical: ash::Device,
    pub(crate) queue: vk::Queue,
    pub(crate) family: u32,
    pub(crate) memory: vk::PhysicalDeviceMemoryProperties,
    pub(crate) properties: vk::PhysicalDeviceProperties,
    pub(crate) features: Features,
    /// The calls that give Android's buffers to Vulkan, where the chip has them.
    pub(crate) android_memory: Option<ash::android::external_memory_android_hardware_buffer::Device>,
    /// The calls that turn a signal into a file another driver can wait on.
    pub(crate) semaphore_files: Option<ash::khr::external_semaphore_fd::Device>,
    /// The calls that place a pixel's samples.
    pub(crate) sample_locations: Option<ash::ext::sample_locations::Device>,
}

struct Candidate {
    physical: vk::PhysicalDevice,
    family: u32,
    version: u32,
    offer: Offer,
}

impl Device {
    /// Opens the best chip that has all that is needed, or says why there is none.
    pub(crate) fn open() -> Result<Self, String> {
        let entry = loader::entry()?;
        let loader_version = unsafe { entry.try_enumerate_instance_version() }
            .ok()
            .flatten()
            .unwrap_or(vk::API_VERSION_1_0);
        if loader_version < OLDEST_VERSION {
            return Err("the Vulkan library is older than 1.2".to_string());
        }
        let version = loader_version.min(vk::API_VERSION_1_3);
        let application = vk::ApplicationInfo::default()
            .application_name(APPLICATION_NAME)
            .api_version(version);
        let made = vk::InstanceCreateInfo::default().application_info(&application);
        let instance =
            unsafe { entry.create_instance(&made, None) }.map_err(|error| format!("no Vulkan instance ({error})"))?;
        let chosen = match choose(&instance, version) {
            Ok(chosen) => chosen,
            Err(reason) => {
                unsafe { instance.destroy_instance(None) };
                return Err(reason);
            }
        };
        let logical = match create(&instance, &chosen) {
            Ok(logical) => logical,
            Err(reason) => {
                unsafe { instance.destroy_instance(None) };
                return Err(reason);
            }
        };
        let queue = unsafe { logical.get_device_queue(chosen.family, 0) };
        let features = chosen.offer.features;
        let android_memory = features
            .android_memory
            .then(|| ash::android::external_memory_android_hardware_buffer::Device::new(&instance, &logical));
        let semaphore_files = features
            .semaphore_files
            .then(|| ash::khr::external_semaphore_fd::Device::new(&instance, &logical));
        let sample_locations = features
            .sample_locations
            .then(|| ash::ext::sample_locations::Device::new(&instance, &logical));
        Ok(Self {
            memory: unsafe { instance.get_physical_device_memory_properties(chosen.physical) },
            properties: unsafe { instance.get_physical_device_properties(chosen.physical) },
            _entry: entry,
            instance,
            physical: chosen.physical,
            logical,
            queue,
            family: chosen.family,
            features,
            android_memory,
            semaphore_files,
            sample_locations,
        })
    }

    /// The chip's name, for the log.
    pub(crate) fn name(&self) -> String {
        self.properties
            .device_name_as_c_str()
            .map_or_else(|_| "unknown".to_string(), |name| name.to_string_lossy().into_owned())
    }

    /// What a format can be used for with optimal tiling.
    pub(crate) fn format_uses(&self, format: vk::Format) -> vk::FormatFeatureFlags {
        let found = unsafe {
            self.instance
                .get_physical_device_format_properties(self.physical, format)
        };
        found.optimal_tiling_features
    }

    /// Whether vertex buffers may hold this format.
    pub(crate) fn takes_vertices_of(&self, format: vk::Format) -> bool {
        let found = unsafe {
            self.instance
                .get_physical_device_format_properties(self.physical, format)
        };
        found.buffer_features.contains(vk::FormatFeatureFlags::VERTEX_BUFFER)
    }
}

/// How much a chip of a kind is preferred.
fn rank(kind: vk::PhysicalDeviceType) -> u32 {
    match kind {
        vk::PhysicalDeviceType::DISCRETE_GPU => 3,
        vk::PhysicalDeviceType::INTEGRATED_GPU => 2,
        vk::PhysicalDeviceType::VIRTUAL_GPU => 1,
        _ => 0,
    }
}

fn choose(instance: &ash::Instance, version: u32) -> Result<Candidate, String> {
    let chips = unsafe { instance.enumerate_physical_devices() }.map_err(|error| format!("no chip list ({error})"))?;
    let mut best: Option<(u32, Candidate)> = None;
    let mut refused = "there is no Vulkan chip".to_string();
    for physical in chips {
        let properties = unsafe { instance.get_physical_device_properties(physical) };
        let spoken = properties.api_version.min(version);
        if spoken < OLDEST_VERSION {
            refused = "the chip's Vulkan is older than 1.2".to_string();
            continue;
        }
        let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
        let wanted = vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE;
        let Some(family) = families.iter().position(|family| family.queue_flags.contains(wanted)) else {
            refused = "the chip has no queue that both draws and computes".to_string();
            continue;
        };
        let offer = device_features::read(instance, physical, spoken);
        if let Some(missing) = offer.missing {
            refused = format!("the chip lacks {missing}");
            continue;
        }
        let score = rank(properties.device_type);
        if best.as_ref().is_none_or(|(known, _)| score > *known) {
            let candidate = Candidate {
                physical,
                family: family as u32,
                version: spoken,
                offer,
            };
            best = Some((score, candidate));
        }
    }
    best.map(|(_, candidate)| candidate).ok_or(refused)
}

/// Makes the device with every switch the chip offers and this way of drawing can use.
fn create(instance: &ash::Instance, chosen: &Candidate) -> Result<ash::Device, String> {
    let offer = &chosen.offer;
    let mut wanted = Wanted {
        core: offer.wanted.core,
        eleven: offer.wanted.eleven,
        twelve: offer.wanted.twelve,
        thirteen: offer.wanted.thirteen,
        maintenance: offer.wanted.maintenance,
        barycentric: offer.wanted.barycentric,
        interlock: offer.wanted.interlock,
        lines: offer.wanted.lines,
        divisor: offer.wanted.divisor,
        atomic_float: offer.wanted.atomic_float,
    };
    // Switches that cost speed for nothing used here.
    wanted.core.robust_buffer_access = vk::FALSE;
    wanted.eleven.p_next = std::ptr::null_mut();
    wanted.twelve.p_next = std::ptr::null_mut();
    wanted.thirteen.p_next = std::ptr::null_mut();
    wanted.maintenance.p_next = std::ptr::null_mut();
    wanted.barycentric.p_next = std::ptr::null_mut();
    wanted.interlock.p_next = std::ptr::null_mut();
    wanted.lines.p_next = std::ptr::null_mut();
    wanted.divisor.p_next = std::ptr::null_mut();
    wanted.atomic_float.p_next = std::ptr::null_mut();
    let has = |name: &std::ffi::CStr| offer.extensions.contains(&name);
    let priorities = [1.0];
    let queues = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(chosen.family)
        .queue_priorities(&priorities)];
    let names: Vec<*const std::ffi::c_char> = offer.extensions.iter().map(|name| name.as_ptr()).collect();
    let mut asked = vk::PhysicalDeviceFeatures2::default().features(wanted.core);
    asked = asked.push_next(&mut wanted.eleven).push_next(&mut wanted.twelve);
    if chosen.version >= vk::API_VERSION_1_3 {
        asked = asked.push_next(&mut wanted.thirteen);
    } else {
        asked = asked.push_next(&mut wanted.maintenance);
    }
    if has(ash::khr::fragment_shader_barycentric::NAME) {
        asked = asked.push_next(&mut wanted.barycentric);
    }
    if has(ash::ext::fragment_shader_interlock::NAME) {
        asked = asked.push_next(&mut wanted.interlock);
    }
    if has(ash::khr::line_rasterization::NAME) || has(ash::ext::line_rasterization::NAME) {
        asked = asked.push_next(&mut wanted.lines);
    }
    if has(ash::ext::vertex_attribute_divisor::NAME) {
        asked = asked.push_next(&mut wanted.divisor);
    }
    if has(ash::ext::shader_atomic_float::NAME) {
        asked = asked.push_next(&mut wanted.atomic_float);
    }
    let made = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queues)
        .enabled_extension_names(&names)
        .push_next(&mut asked);
    unsafe { instance.create_device(chosen.physical, &made, None) }.map_err(|error| format!("no device ({error})"))
}
