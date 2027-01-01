//! What the Metal device and its textures say about extras that this layer does not have.
//!
//! Games ask before they use one, and a plain "no" sends them down their usual path.
//!
//! Used by `super::register`. Uses `crate::apple::shared::object` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register` and the answers.

use super::backend::chip_features;
use super::texture_descriptor::texture_descriptor_spec;
use super::textures::create_texture_with_spec;
use super::MetalRegion;
use crate::apple::graphics::io_surface;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `MTLReadWriteTextureTierNone`: a shader can't both read and write a picture here.
const NO_READ_WRITE_PICTURES: usize = 0;
/// `MTLReadWriteTextureTier2`.
const READ_WRITE_PICTURES_SECOND_TIER: usize = 2;
const THREADGROUP_MEMORY_BYTES: usize = 32 * 1024;
/// Rows of a picture that lies in a buffer, and that buffer's start, as on phones up to the A12.
const ROW_ALIGNMENT_BYTES: usize = 64;

/// Adds the answers to `MTLDevice` and `MTLTexture`.
pub(super) fn register() {
    let device = runtime::class_named("MTLDevice");
    for question in [
        "supportsDynamicLibraries",
        "supportsRenderDynamicLibraries",
        "supportsRaytracing",
        "supportsRaytracingFromRender",
        "supportsFunctionPointers",
        "supportsFunctionPointersFromRender",
        "supportsPrimitiveMotionBlur",
        "isDepth24Stencil8PixelFormatSupported",
        "supportsRasterizationRateMapWithLayerCount:",
        "supportsCounterSampling:",
    ] {
        methods(device, &[(question, no as usize)]);
    }
    methods(
        device,
        &[
            ("areProgrammableSamplePositionsSupported", sample_positions as usize),
            ("programmableSamplePositionsSupported", sample_positions as usize),
            ("areRasterOrderGroupsSupported", raster_order as usize),
            ("rasterOrderGroupsSupported", raster_order as usize),
            ("areBarycentricCoordsSupported", barycentric as usize),
            ("supportsShaderBarycentricCoordinates", barycentric as usize),
            ("supportsQueryTextureLOD", query_texture_level as usize),
            ("supportsBCTextureCompression", block_compression as usize),
            ("supportsPullModelInterpolation", pull_model as usize),
            ("supportsVertexAmplificationCount:", supports_amplification as usize),
            ("counterSets", nothing as usize),
            ("readWriteTextureSupport", read_write_support as usize),
            ("maxThreadgroupMemoryLength", threadgroup_memory as usize),
            ("minimumLinearTextureAlignmentForPixelFormat:", row_alignment as usize),
            ("minimumTextureBufferAlignmentForPixelFormat:", row_alignment as usize),
            ("location", device_location as usize),
            ("locationNumber", device_zero as usize),
            ("maxTransferRate", device_zero as usize),
            ("newSharedTextureWithDescriptor:", device_new_shared_texture as usize),
            (
                "newTextureWithDescriptor:iosurface:plane:",
                device_new_texture_with_surface as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("MTLTexture"),
        &[
            ("heap", resource_heap as usize),
            ("heapOffset", resource_heap_offset as usize),
            ("rootResource", nothing as usize),
            ("iosurface", texture_surface as usize),
            ("iosurfacePlane", texture_surface_plane as usize),
            ("isShareable", texture_is_shareable as usize),
            ("isSparse", no as usize),
            ("isAliasable", resource_is_aliasable as usize),
            ("makeAliasable", resource_make_aliasable as usize),
        ],
    );
    methods(
        runtime::class_named("MTLBuffer"),
        &[
            ("heap", resource_heap as usize),
            ("heapOffset", resource_heap_offset as usize),
            ("isAliasable", resource_is_aliasable as usize),
            ("makeAliasable", resource_make_aliasable as usize),
        ],
    );
}

/// Associates a heap-allocated texture or buffer with its owning `MTLHeap` and byte offset.
pub(super) fn set_resource_heap(resource: Id, heap: Id, offset: usize) {
    if resource == 0 || heap == 0 {
        return;
    }
    property_set_object(resource, "heap", heap);
    property_set(resource, "heapOffset", offset as u64);
    property_set(resource, "isAliasable", 0);
}

extern "C" fn resource_heap(this: Id, _: Sel) -> Id {
    property_get(this, "heap").unwrap_or(0) as Id
}

extern "C" fn resource_heap_offset(this: Id, _: Sel) -> usize {
    property_get(this, "heapOffset").unwrap_or(0) as usize
}

extern "C" fn resource_is_aliasable(this: Id, _: Sel) -> bool {
    property_get(this, "isAliasable").unwrap_or(0) != 0
}

extern "C" fn resource_make_aliasable(this: Id, _: Sel) {
    if resource_heap(this, 0) != 0 {
        property_set(this, "isAliasable", 1);
    }
}

extern "C" fn no(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn nothing(_this: Id, _: Sel) -> Id {
    0
}

/// Two views at once over Vulkan's multiview; over OpenGL ES, one.
extern "C" fn supports_amplification(_this: Id, _: Sel, count: usize) -> bool {
    count == 1 || (count == 2 && chip_features().is_some_and(|features| features.multiview))
}

/// Over Vulkan, a chip that reads and writes pictures without naming their format does so as tier 2.
extern "C" fn read_write_support(_this: Id, _: Sel) -> usize {
    if chip_features().is_some_and(|features| features.image_without_format) {
        READ_WRITE_PICTURES_SECOND_TIER
    } else {
        NO_READ_WRITE_PICTURES
    }
}

// These answer yes only over Vulkan, by what the chip has; over OpenGL ES, no.

/// Metal places 2 and 4 samples; both must be the chip's to place.
extern "C" fn sample_positions(_this: Id, _: Sel) -> bool {
    chip_features().is_some_and(|features| features.sample_locations && features.sample_location_counts & 6 == 6)
}

extern "C" fn raster_order(_this: Id, _: Sel) -> bool {
    chip_features().is_some_and(|features| features.interlock)
}

extern "C" fn barycentric(_this: Id, _: Sel) -> bool {
    chip_features().is_some_and(|features| features.barycentric)
}

/// Every Vulkan chip says in a shader which level of a texture it would sample.
extern "C" fn query_texture_level(_this: Id, _: Sel) -> bool {
    chip_features().is_some()
}

extern "C" fn block_compression(_this: Id, _: Sel) -> bool {
    chip_features().is_some_and(|features| features.bc_textures)
}

extern "C" fn pull_model(_this: Id, _: Sel) -> bool {
    chip_features().is_some_and(|features| features.sample_shading)
}

extern "C" fn threadgroup_memory(_this: Id, _: Sel) -> usize {
    THREADGROUP_MEMORY_BYTES
}

extern "C" fn row_alignment(_this: Id, _: Sel, _format: usize) -> usize {
    ROW_ALIGNMENT_BYTES
}

/// `MTLDeviceLocationBuiltIn` (0): Apple Silicon integrated GPU.
extern "C" fn device_location(_this: Id, _: Sel) -> usize {
    0
}

extern "C" fn device_zero(_this: Id, _: Sel) -> usize {
    0
}

extern "C" fn device_new_shared_texture(this: Id, _: Sel, descriptor: Id) -> Id {
    runtime::send(this, "newTextureWithDescriptor:", &[descriptor])
}

extern "C" fn device_new_texture_with_surface(this: Id, _: Sel, descriptor: Id, surface: Id, plane: usize) -> Id {
    if descriptor == 0 || surface == 0 {
        return 0;
    }
    let Some((bytes, width, height, bytes_per_row)) = io_surface::read_plane(surface, plane) else {
        return 0;
    };
    let mut spec = texture_descriptor_spec(descriptor);
    if spec.width == 0 {
        spec.width = width;
    }
    if spec.height == 0 {
        spec.height = height;
    }
    let copy_width = width.min(spec.width);
    let copy_height = height.min(spec.height);
    let texture = create_texture_with_spec(this, spec, false);
    if texture == 0 {
        return 0;
    }
    property_set_object(texture, "iosurface", surface);
    property_set(texture, "iosurfacePlane", plane as u64);
    let selector = runtime::sel("replaceRegion:mipmapLevel:withBytes:bytesPerRow:");
    if let Some(implementation) = runtime::imp_for(texture, selector) {
        let upload: extern "C" fn(Id, Sel, MetalRegion, usize, *const u8, usize) =
            unsafe { std::mem::transmute(implementation) };
        let region = MetalRegion {
            origin: super::MetalOrigin { x: 0, y: 0, z: 0 },
            size: super::MetalSize {
                width: copy_width,
                height: copy_height,
                depth: 1,
            },
        };
        upload(texture, selector, region, 0, bytes.as_ptr(), bytes_per_row);
    }
    texture
}

extern "C" fn texture_surface(this: Id, _: Sel) -> Id {
    property_get(this, "iosurface").unwrap_or(0) as Id
}

extern "C" fn texture_surface_plane(this: Id, _: Sel) -> usize {
    property_get(this, "iosurfacePlane").unwrap_or(0) as usize
}

extern "C" fn texture_is_shareable(this: Id, _: Sel) -> bool {
    texture_surface(this, 0) != 0
}
