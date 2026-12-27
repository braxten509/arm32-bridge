//! The methods of image descriptors, images and batches.
//!
//! Used by `super` (`images`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) fn command_buffer_device(command_buffer: Id) -> Id {
    let plain = crate::apple::graphics::metal::plain_command_buffer(command_buffer);
    runtime::send(plain, "device", &[])
}

pub(super) extern "C" fn make_descriptor(
    class: Class,
    selector: Sel,
    channel_format: usize,
    width: usize,
    height: usize,
    channels: usize,
) -> Id {
    make_descriptor_of(
        class,
        selector,
        channel_format,
        width,
        height,
        channels,
        1,
        USAGE_READ_WRITE,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn make_descriptor_of(
    _: Class,
    _: Sel,
    channel_format: usize,
    width: usize,
    height: usize,
    channels: usize,
    images: usize,
    usage: usize,
) -> Id {
    let descriptor = runtime::alloc_instance(runtime::class_named("MPSImageDescriptor"));
    counted::track(descriptor, |_| {});
    for (key, value) in [
        ("channelFormat", channel_format),
        ("width", width),
        ("height", height),
        ("featureChannels", channels),
        ("numberOfImages", images),
        ("usage", usage),
    ] {
        property_set(descriptor, key, value as u64);
    }
    counted::autorelease(descriptor)
}

pub(super) extern "C" fn descriptor_pixel_format(this: Id, _: Sel) -> usize {
    descriptor_shape(this).0.format
}

pub(super) extern "C" fn init_with_descriptor(this: Id, _: Sel, device: Id, descriptor: Id) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    if fill_from_descriptor(this, device, descriptor, false) {
        return this;
    }
    counted::release(this);
    0
}

pub(super) extern "C" fn init_with_texture(this: Id, _: Sel, texture: Id, channels: usize) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    let Some(surface) = Surface::of_texture(texture) else {
        counted::release(this);
        return 0;
    };
    let slices = runtime::send(texture, "arrayLength", &[]).max(1);
    let shape = Shape {
        width: surface.width,
        height: surface.height,
        channels: channels.max(1),
        images: (slices / channels.max(1).div_ceil(4)).max(1),
        first_slice: 0,
        format: surface.format,
        temporary: false,
    };
    let device = runtime::send(texture, "device", &[]);
    let usage = runtime::send(texture, "usage", &[]);
    keep(this, device, shape, texture, usage);
    this
}

pub(super) extern "C" fn init_with_parent(this: Id, _: Sel, parent: Id, slices: MetalRange, channels: usize) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    let mut part = shape(parent);
    part.first_slice += slices.location;
    part.channels = channels.max(1);
    part.images = (slices.length / part.channels.div_ceil(4)).max(1);
    let texture = property_get(parent, "texture").unwrap_or(0) as Id;
    keep(this, image_device(parent, 0), part, texture, usage(parent, 0));
    property_set_object(this, "parent", parent);
    this
}

pub(super) extern "C" fn image_device(this: Id, _: Sel) -> Id {
    property_get(this, "device").unwrap_or(0) as Id
}

pub(super) extern "C" fn texture(this: Id, _: Sel) -> Id {
    property_get(this, "texture").unwrap_or(0) as Id
}

pub(super) extern "C" fn parent(this: Id, _: Sel) -> Id {
    property_get(this, "parent").unwrap_or(0) as Id
}

pub(super) extern "C" fn width(this: Id, _: Sel) -> usize {
    shape(this).width
}

pub(super) extern "C" fn height(this: Id, _: Sel) -> usize {
    shape(this).height
}

pub(super) extern "C" fn channels(this: Id, _: Sel) -> usize {
    shape(this).channels
}

pub(super) extern "C" fn images_count(this: Id, _: Sel) -> usize {
    shape(this).images
}

pub(super) extern "C" fn texture_type(this: Id, _: Sel) -> usize {
    let shape = shape(this);
    if shape.channels.div_ceil(4) * shape.images > 1 {
        ARRAY_TEXTURE
    } else {
        FLAT_TEXTURE
    }
}

pub(super) extern "C" fn image_pixel_format(this: Id, _: Sel) -> usize {
    shape(this).format
}

pub(super) extern "C" fn image_channel_format(this: Id, _: Sel) -> usize {
    channel_format_of(shape(this).format)
}

/// The bits one channel takes.
pub(super) extern "C" fn precision(this: Id, _: Sel) -> usize {
    part_of(channel_format_of(shape(this).format)).bytes() * 8
}

pub(super) extern "C" fn usage(this: Id, _: Sel) -> usize {
    property_get(this, "usage").unwrap_or(USAGE_READ_WRITE as u64) as usize
}

pub(super) extern "C" fn pixel_size(this: Id, _: Sel) -> usize {
    let shape = shape(this);
    Layout::of(shape.format).map_or(0, Layout::bytes) * shape.channels.div_ceil(4)
}

pub(super) extern "C" fn resource_size(this: Id, _: Sel) -> usize {
    let found = shape(this);
    pixel_size(this, 0) * found.width * found.height * found.images
}

pub(super) extern "C" fn label(this: Id, _: Sel) -> Id {
    property_get(this, "label").unwrap_or(0) as Id
}

pub(super) extern "C" fn set_label(this: Id, _: Sel, text: Id) {
    property_set_object(this, "label", text);
    let texture = texture(this, 0);
    if texture != 0 {
        runtime::send(texture, "setLabel:", &[text]);
    }
}

pub(super) extern "C" fn purgeable_state(_: Id, _: Sel, _state: usize) -> usize {
    // `MPSPurgeableStateNonVolatile`: what is written stays.
    2
}

pub(super) extern "C" fn nothing_with(_: Id, _: Sel, _first: usize) {}
pub(super) extern "C" fn nothing_with_two(_: Class, _: Sel, _first: usize, _second: usize) {}

/// A view of `this` that begins at image `first` and holds `count` images.
pub(super) fn image_view(this: Id, first: usize, count: usize) -> Id {
    let mut part = shape(this);
    part.first_slice += first * part.channels.div_ceil(4);
    part.images = count;
    part.temporary = false;
    let view = runtime::alloc_instance(runtime::class_named("MPSImage"));
    counted::track(view, |_| {});
    keep(view, image_device(this, 0), part, texture(this, 0), usage(this, 0));
    property_set_object(view, "parent", this);
    counted::autorelease(view)
}

pub(super) fn batch(this: Id, first: usize, count: usize) -> Id {
    let all = shape(this).images;
    let views: Vec<Id> = (first..(first + count).min(all))
        .map(|index| image_view(this, index, 1))
        .collect();
    counted::autorelease(collections::array_from(&views))
}

pub(super) extern "C" fn batch_representation(this: Id, _: Sel) -> Id {
    batch(this, 0, shape(this).images)
}

pub(super) extern "C" fn batch_of_range(this: Id, _: Sel, range: MetalRange) -> Id {
    batch(this, range.location, range.length)
}

pub(super) extern "C" fn sub_image(this: Id, _: Sel, range: MetalRange) -> Id {
    let whole_shape = shape(this);
    let part = Shape {
        channels: range.length.max(1),
        first_slice: whole_shape.first_slice + range.location / 4,
        temporary: false,
        ..whole_shape
    };
    let view = runtime::alloc_instance(runtime::class_named("MPSImage"));
    counted::track(view, |_| {});
    keep(view, image_device(this, 0), part, texture(this, 0), usage(this, 0));
    property_set_object(view, "parent", this);
    counted::autorelease(view)
}
