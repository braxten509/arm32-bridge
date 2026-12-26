//! What the Metal device and its textures say about extras that this layer does not have.
//!
//! Games ask before they use one, and a plain "no" sends them down their usual path.
//!
//! Used by `super::register`. Uses `crate::apple::shared::object` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register` and the answers.

use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `MTLReadWriteTextureTierNone`: a shader can't both read and write a picture here.
const NO_READ_WRITE_PICTURES: usize = 0;
const THREADGROUP_MEMORY_BYTES: usize = 32 * 1024;
/// Rows of a picture that lies in a buffer, and that buffer's start, as on phones up to the A12.
const ROW_ALIGNMENT_BYTES: usize = 64;

/// Adds the answers to `MTLDevice` and `MTLTexture`.
pub(super) fn register() {
    let device = runtime::class_named("MTLDevice");
    for question in [
        "areProgrammableSamplePositionsSupported",
        "programmableSamplePositionsSupported",
        "areRasterOrderGroupsSupported",
        "rasterOrderGroupsSupported",
        "areBarycentricCoordsSupported",
        "supportsShaderBarycentricCoordinates",
        "supportsQueryTextureLOD",
        "supportsBCTextureCompression",
        "supportsPullModelInterpolation",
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
            ("supportsVertexAmplificationCount:", supports_amplification as usize),
            ("counterSets", nothing as usize),
            ("readWriteTextureSupport", read_write_support as usize),
            ("maxThreadgroupMemoryLength", threadgroup_memory as usize),
            ("minimumLinearTextureAlignmentForPixelFormat:", row_alignment as usize),
            ("minimumTextureBufferAlignmentForPixelFormat:", row_alignment as usize),
        ],
    );
    methods(
        runtime::class_named("MTLTexture"),
        &[
            ("heap", nothing as usize),
            ("heapOffset", nothing as usize),
            ("rootResource", nothing as usize),
            ("iosurface", nothing as usize),
            ("iosurfacePlane", nothing as usize),
            ("isShareable", no as usize),
            ("isSparse", no as usize),
            ("isAliasable", no as usize),
            ("makeAliasable", keep_apart as usize),
        ],
    );
}

extern "C" fn no(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn nothing(_this: Id, _: Sel) -> Id {
    0
}

/// A texture may let a later one use its memory; here every texture keeps its own.
extern "C" fn keep_apart(_this: Id, _: Sel) {}

extern "C" fn supports_amplification(_this: Id, _: Sel, count: usize) -> bool {
    count == 1
}

extern "C" fn read_write_support(_this: Id, _: Sel) -> usize {
    NO_READ_WRITE_PICTURES
}

extern "C" fn threadgroup_memory(_this: Id, _: Sel) -> usize {
    THREADGROUP_MEMORY_BYTES
}

extern "C" fn row_alignment(_this: Id, _: Sel, _format: usize) -> usize {
    ROW_ALIGNMENT_BYTES
}
