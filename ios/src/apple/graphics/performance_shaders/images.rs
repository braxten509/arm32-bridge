//! `MPSImageDescriptor`, `MPSImage` and `MPSTemporaryImage`: pictures with any number of feature channels.
//!
//! Used by the image and network kernels here. An image is a Metal texture, several slices deep when it
//! has more than four channels or holds several images. Uses `super::{picture, texels, kernel}`.
//!
//! Main parts, in order: what an image keeps, the classes, making textures, `surface` for the kernels,
//! reading and writing bytes, temporary images, and the functions over batches.

use super::kernel::{kernel_class, whole};
use super::picture::{Picture, Surface};
use super::texels::{read_part, write_part, Layout, Part};
use crate::apple::core_data::collections;
use crate::apple::graphics::metal::{MetalRange, MetalRegion};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::Whole;
use crate::apple::shared::object::{class_methods, methods, register_empty_protocol};
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

mod storage;
use storage::*;
pub(crate) use storage::{image_from_descriptor, note_read, surface, temporary_image};
mod methods;
use methods::*;
mod transfers;
use transfers::*;

/// `MTLTextureType2D` and `MTLTextureType2DArray`.
const FLAT_TEXTURE: usize = 2;
const ARRAY_TEXTURE: usize = 3;
/// `MPSImageFeatureChannelFormat`.
const UNORM8: usize = 1;
const UNORM16: usize = 2;
const FLOAT16: usize = 3;
const FLOAT32: usize = 4;
/// `MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite`.
const USAGE_READ_WRITE: usize = 3;
/// `MTLStorageModePrivate`.
const PRIVATE_STORAGE: usize = 2;
/// `MPSDataLayoutFeatureChannelsxHeightxWidth`.
const PLANAR: usize = 1;

/// What an image is made of.
#[derive(Clone, Copy, Default)]
struct Shape {
    width: usize,
    height: usize,
    channels: usize,
    images: usize,
    first_slice: usize,
    format: usize,
    temporary: bool,
}

static SHAPES: PerObject<Shape> = PerObject::new();

/// `MPSImageReadWriteParams`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct ChannelRange {
    first: usize,
    count: usize,
}

/// The pixel format an image of this channel format and channel count is stored in.
fn pixel_format(channel_format: usize, channels: usize) -> usize {
    let [one, two, four] = match channel_format {
        UNORM8 => [10, 30, 70],
        UNORM16 => [20, 60, 110],
        FLOAT16 => [25, 65, 115],
        _ => [55, 105, 125],
    };
    match channels {
        1 => one,
        2 => two,
        _ => four,
    }
}

fn channel_format_of(format: usize) -> usize {
    match Layout::of(format) {
        Some(Layout::Plain(part, _)) => match part {
            Part::Unorm8 | Part::Srgb8 | Part::Snorm8 | Part::Uint8 | Part::Sint8 => UNORM8,
            Part::Unorm16 | Part::Snorm16 | Part::Uint16 | Part::Sint16 => UNORM16,
            Part::Half => FLOAT16,
            _ => FLOAT32,
        },
        Some(Layout::SmallFloats | Layout::SharedExponent) => FLOAT16,
        _ => UNORM8,
    }
}

fn part_of(channel_format: usize) -> Part {
    match channel_format {
        UNORM8 => Part::Unorm8,
        UNORM16 => Part::Unorm16,
        FLOAT16 => Part::Half,
        _ => Part::Float,
    }
}

pub(super) fn register(registry: &mut Registry) {
    let descriptor = kernel_class(
        "MPSImageDescriptor",
        "NSObject",
        &[
            ("channelFormat", Whole(1)),
            ("width", Whole(1)),
            ("height", Whole(1)),
            ("featureChannels", Whole(1)),
            ("numberOfImages", Whole(1)),
            ("usage", Whole(USAGE_READ_WRITE as isize)),
            ("cpuCacheMode", Whole(0)),
            ("storageMode", Whole(PRIVATE_STORAGE as isize)),
        ],
    );
    methods(descriptor, &[("pixelFormat", descriptor_pixel_format as usize)]);
    class_methods(
        descriptor,
        &[
            (
                "imageDescriptorWithChannelFormat:width:height:featureChannels:",
                make_descriptor as usize,
            ),
            (
                "imageDescriptorWithChannelFormat:width:height:featureChannels:numberOfImages:usage:",
                make_descriptor_of as usize,
            ),
        ],
    );

    let image = kernel_class("MPSImage", "NSObject", &[]);
    methods(
        image,
        &[
            ("initWithDevice:imageDescriptor:", init_with_descriptor as usize),
            ("initWithTexture:featureChannels:", init_with_texture as usize),
            (
                "initWithParentImage:sliceRange:featureChannels:",
                init_with_parent as usize,
            ),
            ("device", image_device as usize),
            ("texture", texture as usize),
            ("width", width as usize),
            ("height", height as usize),
            ("featureChannels", channels as usize),
            ("numberOfImages", images_count as usize),
            ("textureType", texture_type as usize),
            ("pixelFormat", image_pixel_format as usize),
            ("precision", precision as usize),
            ("featureChannelFormat", image_channel_format as usize),
            ("usage", usage as usize),
            ("pixelSize", pixel_size as usize),
            ("resourceSize", resource_size as usize),
            ("label", label as usize),
            ("setLabel:", set_label as usize),
            ("parent", parent as usize),
            ("batchRepresentation", batch_representation as usize),
            ("batchRepresentationWithSubRange:", batch_of_range as usize),
            ("subImageWithFeatureChannelRange:", sub_image as usize),
            ("readBytes:dataLayout:imageIndex:", read_bytes as usize),
            (
                "readBytes:dataLayout:bytesPerRow:region:featureChannelInfo:imageIndex:",
                read_bytes_region as usize,
            ),
            ("writeBytes:dataLayout:imageIndex:", write_bytes as usize),
            (
                "writeBytes:dataLayout:bytesPerRow:region:featureChannelInfo:imageIndex:",
                write_bytes_region as usize,
            ),
            ("setPurgeableState:", purgeable_state as usize),
            ("synchronizeOnCommandBuffer:", nothing_with as usize),
        ],
    );
    class_methods(image, &[("defaultAllocator", default_allocator as usize)]);

    let temporary = kernel_class("MPSTemporaryImage", "MPSImage", &[]);
    methods(
        temporary,
        &[
            ("readCount", read_count as usize),
            ("setReadCount:", set_read_count as usize),
        ],
    );
    class_methods(
        temporary,
        &[
            (
                "temporaryImageWithCommandBuffer:imageDescriptor:",
                temporary_with_descriptor as usize,
            ),
            (
                "temporaryImageWithCommandBuffer:textureDescriptor:",
                temporary_with_texture_descriptor as usize,
            ),
            (
                "temporaryImageWithCommandBuffer:textureDescriptor:featureChannels:",
                temporary_with_channels as usize,
            ),
            (
                "prefetchStorageWithCommandBuffer:imageDescriptorList:",
                nothing_with_two as usize,
            ),
            ("defaultAllocator", temporary_allocator as usize),
        ],
    );

    // What `defaultAllocator` hands out, for permanent and for temporary images.
    register_empty_protocol("MPSImageAllocator");
    for (name, maker) in [
        ("MPSDefaultImageAllocator", allocate_lasting as usize),
        ("MPSTemporaryImageAllocator", allocate_temporary as usize),
    ] {
        let class = kernel_class(name, "NSObject", &[]);
        runtime::add_protocols(class, &[register_empty_protocol("MPSImageAllocator")]);
        methods(
            class,
            &[
                ("imageForCommandBuffer:imageDescriptor:kernel:", maker),
                (
                    "imageBatchForCommandBuffer:imageDescriptor:kernel:count:",
                    allocate_batch as usize,
                ),
            ],
        );
    }
    register_functions(registry);
    runtime::on_object_finished(|object| {
        SHAPES.forget(object);
    });
}
