//! Reading and writing an image's bytes, temporaries and the C functions.
//!
//! Used by `super` (`images`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

/// The game's bytes for part of one image.
pub(super) struct Bytes {
    pub(super) pointer: *mut u8,
    pub(super) planar: bool,
    pub(super) row: usize,
    pub(super) left: usize,
    pub(super) top: usize,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) first_channel: usize,
    pub(super) channel_count: usize,
}

impl Bytes {
    /// Where the number of a channel of a pixel (both counted from the region's start) lies.
    pub(super) fn place(&self, part: Part, x: usize, y: usize, channel: usize) -> *mut u8 {
        let size = part.bytes();
        let offset = if self.planar {
            channel * self.height * self.row + y * self.row + x * size
        } else {
            y * self.row + (x * self.channel_count + channel) * size
        };
        // SAFETY: the game's memory covers the region it names.
        unsafe { self.pointer.add(offset) }
    }
}

pub(super) fn whole_image(this: Id, pointer: *mut u8, layout: usize) -> Bytes {
    let shape = shape(this);
    let size = part_of(channel_format_of(shape.format)).bytes();
    let planar = layout == PLANAR;
    Bytes {
        pointer,
        planar,
        row: shape.width * size * if planar { 1 } else { shape.channels },
        left: 0,
        top: 0,
        width: shape.width,
        height: shape.height,
        first_channel: 0,
        channel_count: shape.channels,
    }
}

pub(super) fn part_image(
    this: Id,
    pointer: *mut u8,
    layout: usize,
    row: usize,
    region: MetalRegion,
    channels: *const ChannelRange,
) -> Bytes {
    let mut bytes = whole_image(this, pointer, layout);
    bytes.left = region.origin.x;
    bytes.top = region.origin.y;
    bytes.width = region.size.width;
    bytes.height = region.size.height;
    if !channels.is_null() {
        // SAFETY: the caller's range of channels.
        let range = unsafe { *channels };
        bytes.first_channel = range.first;
        bytes.channel_count = range.count;
    }
    bytes.row = row;
    bytes
}

pub(super) fn one_image(this: Id, image: usize) -> Option<Surface> {
    let mut surface = surface(this)?;
    surface.first_slice += image.min(surface.images - 1) * surface.slices_per_image();
    surface.images = 1;
    Some(surface)
}

pub(super) fn read_into(this: Id, bytes: &Bytes, image: usize) {
    let Some(surface) = one_image(this, image) else {
        return;
    };
    if bytes.pointer.is_null() {
        return;
    }
    let part = part_of(channel_format_of(surface.format));
    let picture = surface.read_part(bytes.left, bytes.top, bytes.width, bytes.height);
    for y in 0..picture.height {
        for x in 0..picture.width {
            for channel in 0..bytes.channel_count {
                let at = bytes.first_channel + channel;
                let value = if at < picture.channels {
                    picture.get(0, x, y, at)
                } else {
                    0.0
                };
                let mut stored = [0u8; 4];
                write_part(part, value, &mut stored);
                // SAFETY: `place` lies in the game's memory.
                unsafe {
                    std::ptr::copy_nonoverlapping(stored.as_ptr(), bytes.place(part, x, y, channel), part.bytes());
                }
            }
        }
    }
}

pub(super) fn write_from(this: Id, bytes: &Bytes, image: usize) {
    let Some(surface) = one_image(this, image) else {
        return;
    };
    if bytes.pointer.is_null() {
        return;
    }
    let part = part_of(channel_format_of(surface.format));
    let all_channels = bytes.first_channel == 0 && bytes.channel_count >= surface.channels;
    let mut picture = if all_channels {
        Picture::new(bytes.width, bytes.height, surface.channels, 1)
    } else {
        // Channels left alone keep what they hold.
        surface.read_part(bytes.left, bytes.top, bytes.width, bytes.height)
    };
    for y in 0..picture.height {
        for x in 0..picture.width {
            for channel in 0..bytes.channel_count {
                let at = bytes.first_channel + channel;
                if at >= picture.channels {
                    break;
                }
                let mut stored = [0u8; 4];
                // SAFETY: `place` lies in the game's memory.
                unsafe {
                    std::ptr::copy_nonoverlapping(bytes.place(part, x, y, channel), stored.as_mut_ptr(), part.bytes());
                }
                picture.set(0, x, y, at, read_part(part, &stored));
            }
        }
    }
    surface.write(&picture, bytes.left, bytes.top);
}

pub(super) extern "C" fn read_bytes(this: Id, _: Sel, pointer: *mut u8, layout: usize, image: usize) {
    read_into(this, &whole_image(this, pointer, layout), image);
}

pub(super) extern "C" fn write_bytes(this: Id, _: Sel, pointer: *mut u8, layout: usize, image: usize) {
    write_from(this, &whole_image(this, pointer, layout), image);
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn read_bytes_region(
    this: Id,
    _: Sel,
    pointer: *mut u8,
    layout: usize,
    row: usize,
    region: MetalRegion,
    channels: *const ChannelRange,
    image: usize,
) {
    read_into(this, &part_image(this, pointer, layout, row, region, channels), image);
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn write_bytes_region(
    this: Id,
    _: Sel,
    pointer: *mut u8,
    layout: usize,
    row: usize,
    region: MetalRegion,
    channels: *const ChannelRange,
    image: usize,
) {
    write_from(this, &part_image(this, pointer, layout, row, region, channels), image);
}

pub(super) extern "C" fn read_count(this: Id, _: Sel) -> usize {
    whole(this, "readCount", 1)
}

pub(super) extern "C" fn set_read_count(this: Id, _: Sel, count: usize) {
    property_set(this, "readCount", count as u64);
}

pub(super) extern "C" fn temporary_with_descriptor(_: Class, _: Sel, command_buffer: Id, descriptor: Id) -> Id {
    image_from_descriptor(command_buffer_device(command_buffer), descriptor, true)
}

pub(super) fn temporary_of_texture_descriptor(command_buffer: Id, descriptor: Id, channels: usize) -> Id {
    let device = command_buffer_device(command_buffer);
    let texture = runtime::send(device, "newTextureWithDescriptor:", &[descriptor]);
    if texture == 0 {
        return 0;
    }
    let image = runtime::alloc_instance(runtime::class_named("MPSTemporaryImage"));
    init_with_texture(image, 0, texture, channels);
    SHAPES.with(image, |shape| shape.temporary = true);
    property_set(image, "readCount", 1);
    counted::release(texture);
    counted::autorelease(image)
}

pub(super) extern "C" fn temporary_with_texture_descriptor(_: Class, _: Sel, command_buffer: Id, descriptor: Id) -> Id {
    let format = runtime::send(descriptor, "pixelFormat", &[]);
    let channels = match Layout::of(format) {
        Some(Layout::Plain(_, count)) => count,
        _ => 4,
    };
    temporary_of_texture_descriptor(command_buffer, descriptor, channels)
}

pub(super) extern "C" fn temporary_with_channels(
    _: Class,
    _: Sel,
    command_buffer: Id,
    descriptor: Id,
    channels: usize,
) -> Id {
    temporary_of_texture_descriptor(command_buffer, descriptor, channels)
}

pub(super) fn shared_object(name: &str) -> Id {
    crate::apple::shared::described::shared(runtime::class_named(name))
}

pub(super) extern "C" fn default_allocator(_: Class, _: Sel) -> Id {
    shared_object("MPSDefaultImageAllocator")
}

pub(super) extern "C" fn temporary_allocator(_: Class, _: Sel) -> Id {
    shared_object("MPSTemporaryImageAllocator")
}

pub(super) extern "C" fn allocate_lasting(_: Id, _: Sel, command_buffer: Id, descriptor: Id, _kernel: Id) -> Id {
    image_from_descriptor(command_buffer_device(command_buffer), descriptor, false)
}

pub(super) extern "C" fn allocate_temporary(_: Id, _: Sel, command_buffer: Id, descriptor: Id, _kernel: Id) -> Id {
    image_from_descriptor(command_buffer_device(command_buffer), descriptor, true)
}

pub(super) extern "C" fn allocate_batch(
    this: Id,
    _: Sel,
    command_buffer: Id,
    descriptor: Id,
    kernel: Id,
    count: usize,
) -> Id {
    let images: Vec<Id> = (0..count)
        .map(|_| {
            runtime::send(
                this,
                "imageForCommandBuffer:imageDescriptor:kernel:",
                &[command_buffer, descriptor, kernel],
            )
        })
        .collect();
    counted::autorelease(collections::array_from(&images))
}

pub(super) fn register_functions(registry: &mut Registry) {
    registry.function("MPSImageBatchIncrementReadCount", batch_increment_read_count as usize);
    registry.function("MPSImageBatchSynchronize", batch_synchronize as usize);
    registry.function("MPSImageBatchResourceSize", batch_resource_size as usize);
    registry.function("MPSImageBatchIterate", batch_iterate as usize);
    registry.function("MPSGetImageType", image_type as usize);
}

pub(super) extern "C" fn batch_increment_read_count(images: Id, amount: isize) -> usize {
    let mut count = 0;
    for image in collections::array_items(images) {
        if shape(image).temporary {
            let now = whole(image, "readCount", 1).saturating_add_signed(amount);
            property_set(image, "readCount", now as u64);
            count = count.max(now);
        }
    }
    count
}

/// The textures already hold what was written, for the processor too.
pub(super) extern "C" fn batch_synchronize(_images: Id, _command_buffer: Id) {}

pub(super) extern "C" fn batch_resource_size(images: Id) -> usize {
    collections::array_items(images)
        .into_iter()
        .map(|image| resource_size(image, 0))
        .sum()
}

/// Calls `iterator(image, index)` for each image until one answers other than 0.
pub(super) extern "C" fn batch_iterate(images: Id, iterator: usize) -> isize {
    if iterator == 0 {
        return 0;
    }
    // SAFETY: a block begins with the object's header, its flags, and then what it runs.
    let invoke = unsafe { (*(iterator as *const crate::apple_system::mach::BlockHeader)).invoke };
    // SAFETY: the block takes an image and its place and answers a status.
    let call: extern "C" fn(usize, Id, usize) -> isize = unsafe { std::mem::transmute(invoke) };
    for (index, image) in collections::array_items(images).into_iter().enumerate() {
        let status = call(iterator, image, index);
        if status != 0 {
            return status;
        }
    }
    0
}

/// `MPSImageType`: bit 0 for more than four channels, bit 1 for several images, bit 2 for no alpha.
pub(super) extern "C" fn image_type(image: Id) -> usize {
    let found = shape(image);
    usize::from(found.channels > 4)
        | (usize::from(found.images > 1) << 1)
        | (usize::from(!found.channels.is_multiple_of(4)) << 2)
}
