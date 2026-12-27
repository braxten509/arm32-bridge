//! The shape an image keeps and the texture behind it.
//!
//! Used by `super` (`images`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) fn shape(image: Id) -> Shape {
    SHAPES.read(image, |shape| *shape).unwrap_or_default()
}

/// Where the kernels find an image's numbers.
pub(crate) fn surface(image: Id) -> Option<Surface> {
    let shape = SHAPES.read(image, |shape| *shape)?;
    let texture = property_get(image, "texture")? as Id;
    Some(Surface {
        texture,
        width: shape.width,
        height: shape.height,
        channels: shape.channels,
        images: shape.images,
        first_slice: shape.first_slice,
        level: 0,
        format: shape.format,
    })
}

/// Counts one reading of a temporary image.
pub(crate) fn note_read(image: Id) {
    if shape(image).temporary {
        let left = whole(image, "readCount", 1).saturating_sub(1);
        property_set(image, "readCount", left as u64);
    }
}

/// Makes the texture that holds `shape`, or 0 when the device has none of that size.
pub(super) fn make_texture(device: Id, shape: &Shape, usage: usize) -> Id {
    let slices = shape.channels.div_ceil(4).max(1) * shape.images.max(1);
    let descriptor = runtime::send(
        runtime::send(runtime::class_named("MTLTextureDescriptor"), "alloc", &[]),
        "init",
        &[],
    );
    let kind = if slices > 1 { ARRAY_TEXTURE } else { FLAT_TEXTURE };
    for (setter, value) in [
        ("setTextureType:", kind),
        ("setPixelFormat:", shape.format),
        ("setWidth:", shape.width),
        ("setHeight:", shape.height),
        ("setArrayLength:", slices),
        ("setUsage:", usage),
        ("setStorageMode:", PRIVATE_STORAGE),
    ] {
        runtime::send(descriptor, setter, &[value]);
    }
    let texture = runtime::send(device, "newTextureWithDescriptor:", &[descriptor]);
    counted::release(descriptor);
    texture
}

pub(super) fn descriptor_shape(descriptor: Id) -> (Shape, usize) {
    let channel_format = whole(descriptor, "channelFormat", UNORM8);
    let channels = whole(descriptor, "featureChannels", 1).max(1);
    let shape = Shape {
        width: whole(descriptor, "width", 1).max(1),
        height: whole(descriptor, "height", 1).max(1),
        channels,
        images: whole(descriptor, "numberOfImages", 1).max(1),
        first_slice: 0,
        format: pixel_format(channel_format, channels),
        temporary: false,
    };
    (shape, whole(descriptor, "usage", USAGE_READ_WRITE))
}

pub(super) fn keep(this: Id, device: Id, shape: Shape, texture: Id, usage: usize) {
    SHAPES.set(this, shape);
    property_set_object(this, "device", device);
    property_set_object(this, "texture", texture);
    property_set(this, "usage", usage as u64);
    if shape.temporary {
        property_set(this, "readCount", 1);
    }
}

pub(super) fn fill_from_descriptor(this: Id, device: Id, descriptor: Id, temporary: bool) -> bool {
    let (mut shape, usage) = descriptor_shape(descriptor);
    shape.temporary = temporary;
    let texture = make_texture(device, &shape, usage);
    if texture == 0 {
        return false;
    }
    keep(this, device, shape, texture, usage);
    counted::release(texture);
    true
}

/// An autoreleased image made as `descriptor` says.
pub(crate) fn image_from_descriptor(device: Id, descriptor: Id, temporary: bool) -> Id {
    let class = if temporary { "MPSTemporaryImage" } else { "MPSImage" };
    let image = runtime::alloc_instance(runtime::class_named(class));
    counted::track(image, |_| {});
    if !fill_from_descriptor(image, device, descriptor, temporary) {
        counted::release(image);
        return 0;
    }
    counted::autorelease(image)
}

/// An autoreleased temporary image of this size, for the steps between a graph's kernels.
pub(crate) fn temporary_image(
    device: Id,
    width: usize,
    height: usize,
    channels: usize,
    images: usize,
    channel_format: usize,
) -> Id {
    let descriptor = make_descriptor_of(0, 0, channel_format, width, height, channels, images, USAGE_READ_WRITE);
    image_from_descriptor(device, descriptor, true)
}
