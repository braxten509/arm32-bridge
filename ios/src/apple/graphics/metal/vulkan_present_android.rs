//! Shares a presented picture with OpenGL ES through Android hardware buffers, waiting properly.
//!
//! Used by `super::vulkan_present`. Uses `super::{gles_backend, gles_context}`, `libandroid` and the EGL
//! extensions for hardware buffers and native fences, all looked up while running.
//!
//! Each frame is copied on the chip into one of three buffers that both drivers see. Vulkan signals a
//! sync file that OpenGL ES waits for on the chip, or the processor waits where EGL takes none.
//!
//! A fence of OpenGL ES tells when a buffer is free again: until then it is not written, and a picture
//! is dropped when none comes free. Where sharing is missing, `present` answers `false` and the frame
//! goes through memory.
//!
//! Main parts, in order: the EGL and Android functions, `Shared`, `present`, taking a free buffer
//! and making one.

use std::ffi::c_void;

use ash::vk;

use super::backend::{own_backend, MetalBackend, PresentRequest, TextureSpec};
use super::gles_backend::{GlesState, GlesTexture};
use super::gles_context::EglContextGuard;
use super::gles_present::ReplayAttempt;
use super::gles_symbols::glDeleteTextures;
use super::vulkan_backend::{complain, said, State, VulkanBackend};
use crate::apple::graphics::eagl::ReplayOutcome;
use crate::apple::graphics::opengl;
use crate::apple::graphics::vulkan::recorder::{barrier, Trash};

const BUFFERS: usize = 3;
/// `AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM` and the uses a shared picture has.
const BUFFER_FORMAT: u32 = 1;
const BUFFER_USE: u64 = 0x100 | 0x200;
const EGL_NATIVE_BUFFER_ANDROID: u32 = 0x3140;
const EGL_IMAGE_PRESERVED: i32 = 0x30D2;
const EGL_SYNC_NATIVE_FENCE_ANDROID: u32 = 0x3144;
const EGL_SYNC_NATIVE_FENCE_FD_ANDROID: i32 = 0x3145;
const EGL_NONE: i32 = 0x3038;
const GL_TEXTURE_TWO_DIMENSIONAL: u32 = 0x0DE1;
const GL_RGBA8: u32 = 0x8058;
const GL_SYNC_GPU_COMMANDS_COMPLETE: u32 = 0x9117;
const GL_SYNC_FLUSH_COMMANDS_BIT: u32 = 1;
const FENCE_WAIT_NANOSECONDS: u64 = 1_000_000_000;
const GL_TIMEOUT_EXPIRED: u32 = 0x911B;
const GL_WAIT_FAILED: u32 = 0x911D;

#[repr(C)]
struct BufferDescription {
    width: u32,
    height: u32,
    layers: u32,
    format: u32,
    usage: u64,
    stride: u32,
    reserved: u32,
    also_reserved: u64,
}

/// The functions the sharing needs, none of them linked.
#[derive(Clone, Copy)]
struct Functions {
    allocate: unsafe extern "C" fn(*const BufferDescription, *mut *mut c_void) -> i32,
    release: unsafe extern "C" fn(*mut c_void),
    client_buffer: unsafe extern "C" fn(*const c_void) -> *mut c_void,
    create_image: unsafe extern "C" fn(usize, usize, u32, *mut c_void, *const i32) -> *mut c_void,
    destroy_image: unsafe extern "C" fn(usize, *mut c_void) -> u32,
    image_to_texture: unsafe extern "C" fn(u32, *mut c_void),
    create_sync: unsafe extern "C" fn(usize, u32, *const i32) -> *mut c_void,
    wait_sync: unsafe extern "C" fn(usize, *mut c_void, i32) -> i32,
    destroy_sync: unsafe extern "C" fn(usize, *mut c_void) -> u32,
    fence: unsafe extern "C" fn(u32, u32) -> usize,
    client_wait: unsafe extern "C" fn(usize, u32, u64) -> u32,
    delete_fence: unsafe extern "C" fn(usize),
}

impl Functions {
    fn find() -> Option<Self> {
        // SAFETY: the names are NUL-terminated, and the functions have the signatures Android and
        // Khronos document for them.
        unsafe {
            let library = libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW);
            if library.is_null() {
                return None;
            }
            let allocate = libc::dlsym(library, c"AHardwareBuffer_allocate".as_ptr());
            let release = libc::dlsym(library, c"AHardwareBuffer_release".as_ptr());
            if allocate.is_null() || release.is_null() {
                return None;
            }
            macro_rules! extension {
                ($name:literal) => {
                    std::mem::transmute(opengl::extension_function($name)?)
                };
            }
            Some(Self {
                allocate: std::mem::transmute::<*mut c_void, _>(allocate),
                release: std::mem::transmute::<*mut c_void, _>(release),
                client_buffer: extension!("eglGetNativeClientBufferANDROID"),
                create_image: extension!("eglCreateImageKHR"),
                destroy_image: extension!("eglDestroyImageKHR"),
                image_to_texture: extension!("glEGLImageTargetTexture2DOES"),
                create_sync: extension!("eglCreateSyncKHR"),
                wait_sync: extension!("eglWaitSyncKHR"),
                destroy_sync: extension!("eglDestroySyncKHR"),
                fence: extension!("glFenceSync"),
                client_wait: extension!("glClientWaitSync"),
                delete_fence: extension!("glDeleteSync"),
            })
        }
    }
}

/// One hardware buffer, as each driver knows it.
struct Frame {
    buffer: *mut c_void,
    image: vk::Image,
    memory: vk::DeviceMemory,
    egl_image: *mut c_void,
    gl_name: u32,
    texture: u64,
    /// Set after OpenGL ES has drawn from it.
    fence: usize,
}

#[derive(Default)]
pub(super) struct Shared {
    frames: Vec<Frame>,
    size: (u32, u32),
    next: usize,
    /// Texture handle of the most recently presented shared buffer.
    latest_texture: Option<u64>,
    functions: Option<Functions>,
    /// Sharing was tried and did not work.
    broken: bool,
}

// SAFETY: the addresses are handles of the drivers, used only behind the presenter's lock.
unsafe impl Send for Shared {}

/// The picture to show.
struct Source {
    image: vk::Image,
    format: vk::Format,
    width: u32,
    height: u32,
}

/// Result of trying to present a Vulkan frame through an Android hardware buffer.
pub(super) enum ShareOutcome {
    Shown,
    Dropped,
    Unavailable,
}

impl Shared {
    /// Shows the frame through a shared buffer; `Unavailable` when hardware-buffer sharing cannot run.
    pub(super) fn present(&mut self, backend: &VulkanBackend, request: &PresentRequest) -> ShareOutcome {
        if self.broken || !backend.device.features.android_memory {
            return ShareOutcome::Unavailable;
        }
        if self.functions.is_none() {
            self.functions = Functions::find();
        }
        let Some(functions) = self.functions else {
            self.broken = true;
            return ShareOutcome::Unavailable;
        };
        match self.share(backend, functions, request) {
            Ok(true) => ShareOutcome::Shown,
            Ok(false) => ShareOutcome::Dropped,
            Err(message) => {
                complain("pictures cannot be shared with OpenGL ES, so they are copied", &message);
                self.broken = true;
                ShareOutcome::Unavailable
            }
        }
    }

    fn share(
        &mut self,
        backend: &VulkanBackend,
        functions: Functions,
        request: &PresentRequest,
    ) -> Result<bool, String> {
        let source = {
            let state = backend.state();
            let found = state.textures.get(&request.texture_handle).and_then(|texture| {
                let picture = state.pictures.get(&texture.picture)?;
                Some(Source {
                    image: picture.image,
                    format: texture.format,
                    width: picture.width,
                    height: picture.height,
                })
            });
            let Some(source) = found else {
                return Ok(false);
            };
            source
        };
        if self.size != (source.width, source.height) {
            self.release(backend, functions);
            self.size = (source.width, source.height);
        }
        let Some(index) = self.free_frame(backend, functions)? else {
            // OpenGL ES still reads all of them: this picture is dropped.
            return Ok(false);
        };
        self.next = index + 1;
        let frame = &mut self.frames[index];
        let ready = copy_to(&mut backend.state(), &source, frame.image)?;
        match ready {
            Ready::File { file, number } => {
                if !with_gles(|state| wait_on_chip(functions, state, file))? {
                    backend.wait_mark(number);
                }
            }
            Ready::Number(number) => backend.wait_mark(number),
        }
        let shown = own_backend().present_texture(&PresentRequest {
            texture_handle: frame.texture,
            ..*request
        });
        let presented_texture = frame.texture;
        frame.fence = place_fence(functions, 0)?;
        self.latest_texture = Some(presented_texture);
        Ok(shown)
    }

    /// Reports whether `texture` is one of this ring's shared hardware-buffer textures.
    pub(super) fn owns_texture(&self, texture: u64) -> bool {
        self.frames.iter().any(|frame| frame.texture == texture)
    }

    /// Replays the newest shared hardware buffer under the presenter lock and refreshes its fence.
    ///
    /// Skips replay (returning `Failed` so the caller requests a redraw) if `texture` is no longer
    /// the most recently presented buffer.
    pub(super) fn replay_last_frame(&mut self, texture: u64, expected_generation: u64) -> ReplayOutcome {
        if self.latest_texture != Some(texture) {
            return ReplayOutcome::Failed;
        }
        let Some(functions) = self.functions else {
            return ReplayOutcome::Failed;
        };
        let Some(frame) = self.frames.iter_mut().find(|frame| frame.texture == texture) else {
            return ReplayOutcome::Failed;
        };
        let attempt = own_backend().replay_last_frame(expected_generation);
        if matches!(attempt, ReplayAttempt::Drawn(_)) {
            if let Ok(fence) = place_fence(functions, frame.fence) {
                frame.fence = fence;
            }
        }
        attempt.outcome()
    }

    /// A buffer OpenGL ES is done with, the longest unused first, a new one while there are fewer
    /// than all; `None` when all stay busy.
    fn free_frame(&mut self, backend: &VulkanBackend, functions: Functions) -> Result<Option<usize>, String> {
        let count = self.frames.len();
        for step in 0..count {
            let index = (self.next + step) % count;
            if released(functions, &mut self.frames[index], 0)? {
                return Ok(Some(index));
            }
        }
        if count < BUFFERS {
            let frame = make_frame(backend, functions, self.size.0, self.size.1)?;
            self.frames.push(frame);
            return Ok(Some(count));
        }
        let oldest = self.next % count;
        let free = released(functions, &mut self.frames[oldest], FENCE_WAIT_NANOSECONDS)?;
        Ok(free.then_some(oldest))
    }

    fn release(&mut self, backend: &VulkanBackend, functions: Functions) {
        self.latest_texture = None;
        if self.frames.is_empty() {
            return;
        }
        backend.wait_until_done();
        for frame in self.frames.drain(..) {
            let gone = with_gles(|state| {
                if state
                    .last_presented
                    .is_some_and(|request| request.texture_handle == frame.texture)
                {
                    state.last_presented = None;
                }
                state.textures.remove(&frame.texture);
                // SAFETY: OpenGL ES deletes the texture only once it has drawn from it.
                unsafe {
                    glDeleteTextures(1, &frame.gl_name);
                    if frame.fence != 0 {
                        (functions.delete_fence)(frame.fence);
                    }
                    (functions.destroy_image)(state.egl.display, frame.egl_image);
                }
            });
            if let Err(message) = gone {
                complain("a shared picture was not let go", &message);
            }
            // SAFETY: the chip is done with the picture, and nothing shows the buffer any more.
            unsafe {
                backend.device.logical.destroy_image(frame.image, None);
                backend.device.logical.free_memory(frame.memory, None);
                (functions.release)(frame.buffer);
            }
        }
    }
}

/// Places a fresh OpenGL ES fence (replacing `previous` if non-zero) so Vulkan waits until read completes.
fn place_fence(functions: Functions, previous: usize) -> Result<usize, String> {
    with_gles(|_| {
        // SAFETY: the OpenGL ES context is current; `previous` was created on this context.
        unsafe {
            if previous != 0 {
                (functions.delete_fence)(previous);
            }
            let fence = (functions.fence)(GL_SYNC_GPU_COMMANDS_COMPLETE, 0);
            if fence == 0 {
                // Without a fence only finishing tells that the buffer is free.
                opengl::glFinish();
            }
            fence
        }
    })
}

/// Whether OpenGL ES is done reading the buffer, waiting up to `nanoseconds` for it.
fn released(functions: Functions, frame: &mut Frame, nanoseconds: u64) -> Result<bool, String> {
    let fence = frame.fence;
    if fence == 0 {
        return Ok(true);
    }
    let done = with_gles(|_| {
        // SAFETY: the fence was made in this context and is not yet deleted.
        unsafe {
            let outcome = (functions.client_wait)(fence, GL_SYNC_FLUSH_COMMANDS_BIT, nanoseconds);
            if outcome == GL_TIMEOUT_EXPIRED {
                return false;
            }
            if outcome == GL_WAIT_FAILED {
                opengl::glFinish();
            }
            (functions.delete_fence)(fence);
        }
        true
    })?;
    if done {
        frame.fence = 0;
    }
    Ok(done)
}

/// Has OpenGL ES wait on the chip for the sync file; `false` when the processor has to instead.
fn wait_on_chip(functions: Functions, state: &mut GlesState, file: i32) -> bool {
    let attributes = [EGL_SYNC_NATIVE_FENCE_FD_ANDROID, file, EGL_NONE];
    let display = state.egl.display;
    // SAFETY: EGL takes the file over when it makes the sync, and only then.
    unsafe {
        let sync = (functions.create_sync)(display, EGL_SYNC_NATIVE_FENCE_ANDROID, attributes.as_ptr());
        if sync.is_null() {
            libc::close(file);
            return false;
        }
        let waits = (functions.wait_sync)(display, sync, 0) != 0;
        (functions.destroy_sync)(display, sync);
        waits
    }
}

/// Runs `work` with the OpenGL ES way's own context current.
fn with_gles<Output>(work: impl FnOnce(&mut GlesState) -> Output) -> Result<Output, String> {
    own_backend().with_state(|state| {
        let _guard = EglContextGuard::enter(state).ok_or_else(|| "no OpenGL ES context".to_string())?;
        Ok(work(state))
    })
}

fn make_frame(backend: &VulkanBackend, functions: Functions, width: u32, height: u32) -> Result<Frame, String> {
    let device = &backend.device;
    let extension = device
        .android_memory
        .as_ref()
        .ok_or_else(|| "the chip takes no hardware buffers".to_string())?;
    let description = BufferDescription {
        width,
        height,
        layers: 1,
        format: BUFFER_FORMAT,
        usage: BUFFER_USE,
        stride: 0,
        reserved: 0,
        also_reserved: 0,
    };
    let mut buffer = std::ptr::null_mut();
    // SAFETY: the description is complete and the answer has somewhere to go.
    if unsafe { (functions.allocate)(&description, &mut buffer) } != 0 || buffer.is_null() {
        return Err("Android gave no hardware buffer".to_string());
    }
    let mut properties = vk::AndroidHardwareBufferPropertiesANDROID::default();
    unsafe { extension.get_android_hardware_buffer_properties(buffer, &mut properties) }.map_err(said)?;
    let handles = vk::ExternalMemoryHandleTypeFlags::ANDROID_HARDWARE_BUFFER_ANDROID;
    let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(handles);
    let made = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(vk::Format::R8G8B8A8_UNORM)
        .extent(vk::Extent3D {
            width,
            height,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED)
        .push_next(&mut external);
    let image = unsafe { device.logical.create_image(&made, None) }.map_err(said)?;
    let mut imported = vk::ImportAndroidHardwareBufferInfoANDROID {
        buffer,
        ..Default::default()
    };
    let mut own = vk::MemoryDedicatedAllocateInfo::default().image(image);
    let asked = vk::MemoryAllocateInfo::default()
        .allocation_size(properties.allocation_size)
        .memory_type_index(properties.memory_type_bits.trailing_zeros())
        .push_next(&mut imported)
        .push_next(&mut own);
    let memory = unsafe { device.logical.allocate_memory(&asked, None) }.map_err(said)?;
    unsafe { device.logical.bind_image_memory(image, memory, 0) }.map_err(said)?;
    let (egl_image, gl_name, texture) = with_gles(|state| {
        let attributes = [EGL_IMAGE_PRESERVED, 1, EGL_NONE];
        // SAFETY: the buffer is alive, and the new texture takes the image's picture.
        unsafe {
            let client = (functions.client_buffer)(buffer);
            let egl_image = (functions.create_image)(
                state.egl.display,
                0,
                EGL_NATIVE_BUFFER_ANDROID,
                client,
                attributes.as_ptr(),
            );
            let mut gl_name = 0;
            opengl::glGenTextures(1, &mut gl_name);
            opengl::glBindTexture(GL_TEXTURE_TWO_DIMENSIONAL, gl_name);
            (functions.image_to_texture)(GL_TEXTURE_TWO_DIMENSIONAL, egl_image);
            opengl::glBindTexture(GL_TEXTURE_TWO_DIMENSIONAL, 0);
            let texture = state.alloc_handle();
            let shown = GlesTexture {
                gl_name,
                target: GL_TEXTURE_TWO_DIMENSIONAL,
                original_internal: GL_RGBA8,
                stored_internal: GL_RGBA8,
                // The bytes are already as the screen wants them.
                srgb: false,
                bgra: false,
                smoothable: true,
                levels: 1,
                spec: TextureSpec::default(),
            };
            state.textures.insert(texture, shown);
            (egl_image, gl_name, texture)
        }
    })?;
    if egl_image.is_null() {
        return Err("EGL made no image of the hardware buffer".to_string());
    }
    Ok(Frame {
        buffer,
        image,
        memory,
        egl_image,
        gl_name,
        texture,
        fence: 0,
    })
}

/// How OpenGL ES learns that the copy is done.
enum Ready {
    /// A sync file it can wait for on the chip, and the number of the submission that signals it.
    File { file: i32, number: u64 },
    /// The number of the submission, for the processor to wait for.
    Number(u64),
}

/// Copies the picture into the shared one and hands the work over.
fn copy_to(state: &mut State, source: &Source, shared: vk::Image) -> Result<Ready, String> {
    let device = std::sync::Arc::clone(&state.device);
    let layers = vk::ImageSubresourceLayers {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        mip_level: 0,
        base_array_layer: 0,
        layer_count: 1,
    };
    let extent = vk::Extent3D {
        width: source.width,
        height: source.height,
        depth: 1,
    };
    // A blit from an sRGB picture would make its values linear: copy the bytes aside as they are first.
    let plain = match source.format {
        vk::Format::R8G8B8A8_SRGB => Some(vk::Format::R8G8B8A8_UNORM),
        vk::Format::B8G8R8A8_SRGB => Some(vk::Format::B8G8R8A8_UNORM),
        _ => None,
    };
    let mut from = source.image;
    if let Some(format) = plain {
        let made = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(extent)
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST);
        let (aside, allocation) = state
            .allocator
            .image(&device, &made, crate::apple::graphics::vulkan::memory::Kind::Chip)
            .map_err(said)?;
        let commands = state.commands()?;
        move_in(&device.logical, commands, aside);
        let region = [vk::ImageCopy {
            src_subresource: layers,
            src_offset: vk::Offset3D::default(),
            dst_subresource: layers,
            dst_offset: vk::Offset3D::default(),
            extent,
        }];
        barrier(&device, commands);
        unsafe {
            device.logical.cmd_copy_image(
                commands,
                source.image,
                vk::ImageLayout::GENERAL,
                aside,
                vk::ImageLayout::GENERAL,
                &region,
            );
        }
        state.discard(Trash::Image(aside, allocation));
        from = aside;
    }
    let commands = state.commands()?;
    move_in(&device.logical, commands, shared);
    let corner = vk::Offset3D {
        x: source.width as i32,
        y: source.height as i32,
        z: 1,
    };
    let blit = [vk::ImageBlit {
        src_subresource: layers,
        src_offsets: [vk::Offset3D::default(), corner],
        dst_subresource: layers,
        dst_offsets: [vk::Offset3D::default(), corner],
    }];
    barrier(&device, commands);
    unsafe {
        device.logical.cmd_blit_image(
            commands,
            from,
            vk::ImageLayout::GENERAL,
            shared,
            vk::ImageLayout::GENERAL,
            &blit,
            vk::Filter::NEAREST,
        );
    }
    // Hands the picture to the other driver.
    let outside = if device.features.foreign_queue {
        vk::QUEUE_FAMILY_FOREIGN_EXT
    } else {
        vk::QUEUE_FAMILY_EXTERNAL
    };
    let released = [vk::ImageMemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
        .old_layout(vk::ImageLayout::GENERAL)
        .new_layout(vk::ImageLayout::GENERAL)
        .src_queue_family_index(device.family)
        .dst_queue_family_index(outside)
        .image(shared)
        .subresource_range(whole())];
    unsafe {
        device.logical.cmd_pipeline_barrier(
            commands,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::BOTTOM_OF_PIPE,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &released,
        );
    }
    let Some(files) = device.semaphore_files.as_ref() else {
        state.submit(None)?;
        return Ok(Ready::Number(state.timeline.submitted));
    };
    let handles = vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD;
    let mut exported = vk::ExportSemaphoreCreateInfo::default().handle_types(handles);
    let made = vk::SemaphoreCreateInfo::default().push_next(&mut exported);
    let semaphore = unsafe { device.logical.create_semaphore(&made, None) }.map_err(said)?;
    let handed = state.submit(Some(semaphore));
    let file = handed.and_then(|()| {
        let asked = vk::SemaphoreGetFdInfoKHR::default()
            .semaphore(semaphore)
            .handle_type(handles);
        unsafe { files.get_semaphore_fd(&asked) }.map_err(said)
    });
    state.discard(Trash::Semaphore(semaphore));
    let number = state.timeline.submitted;
    // A file of -1 says the work is already done.
    Ok(match file? {
        file if file >= 0 => Ready::File { file, number },
        _ => Ready::Number(number),
    })
}

fn whole() -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    }
}

/// Takes a picture into use, dropping whatever it held.
fn move_in(logical: &ash::Device, commands: vk::CommandBuffer, image: vk::Image) {
    let moved = [vk::ImageMemoryBarrier::default()
        .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
        .old_layout(vk::ImageLayout::UNDEFINED)
        .new_layout(vk::ImageLayout::GENERAL)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image)
        .subresource_range(whole())];
    unsafe {
        logical.cmd_pipeline_barrier(
            commands,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &moved,
        );
    }
}
