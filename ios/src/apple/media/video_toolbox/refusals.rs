//! `VideoToolbox` parts this layer has no encoder or converter for, which say so instead of giving nothing.
//!
//! Used by `super::register`. A session that can't be made answers with Apple's error and a nil
//! object, so a game takes its way for phones without it. Uses `crate::loader::symbols`.
//!
//! Main parts, in order: Apple's status codes, `register`, and the answers.

use super::session::VT_INVALID_SESSION;
use crate::apple::media::core_video::CmTimeRange;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const COULD_NOT_CREATE_INSTANCE: i32 = -12907;
const COULD_NOT_FIND_ENCODER: i32 = -12908;

/// Registers the refusing functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("VTCompressionSessionCreate", no_encoder as usize);
    registry.function("VTPixelTransferSessionCreate", no_second_argument as usize);
    registry.function("VTPixelRotationSessionCreate", no_second_argument as usize);
    registry.function("VTFrameSiloCreate", no_silo as usize);
    registry.function("VTMultiPassStorageCreate", no_silo as usize);
    registry.function("VTMotionEstimationSessionCreate", no_motion as usize);
    registry.function("VTCopyVideoEncoderList", no_encoders as usize);
    for name in [
        "VTCompressionSessionPrepareToEncodeFrames",
        "VTCompressionSessionEncodeFrame",
        "VTCompressionSessionEncodeFrameWithOutputHandler",
        "VTCompressionSessionCompleteFrames",
        "VTCompressionSessionBeginPass",
        "VTCompressionSessionEndPass",
        "VTPixelTransferSessionTransferImage",
        "VTPixelRotationSessionRotateImage",
        "VTMotionEstimationSessionEstimateMotionVectors",
        "VTMotionEstimationSessionCompleteFrames",
        "VTFrameSiloAddSampleBuffer",
        "VTMultiPassStorageClose",
        "VTSessionCopySerializableProperties",
        "VTSessionCopySupportedPropertyDictionary",
    ] {
        registry.function(name, invalid_session as usize);
    }
}

fn refuse(out: *mut Id, status: i32) -> i32 {
    if !out.is_null() {
        unsafe { *out = 0 };
    }
    status
}

/// `VTCompressionSessionCreate`: ten arguments, the last one the session's place.
#[allow(clippy::too_many_arguments)]
extern "C" fn no_encoder(
    _allocator: usize,
    _width: i32,
    _height: i32,
    _codec: u32,
    _encoder: Id,
    _source: Id,
    _data_allocator: usize,
    _callback: usize,
    _context: usize,
    out: *mut Id,
) -> i32 {
    crate::log!("VideoToolbox: no video encoder");
    refuse(out, COULD_NOT_FIND_ENCODER)
}

extern "C" fn no_second_argument(_allocator: usize, out: *mut Id) -> i32 {
    refuse(out, COULD_NOT_CREATE_INSTANCE)
}

/// Both take a file, a time range by address, options, and the place.
extern "C" fn no_silo(_allocator: usize, _file: Id, _range: CmTimeRange, _options: Id, out: *mut Id) -> i32 {
    refuse(out, COULD_NOT_CREATE_INSTANCE)
}

extern "C" fn no_motion(_allocator: usize, _options: Id, _width: u32, _height: u32, out: *mut Id) -> i32 {
    refuse(out, COULD_NOT_CREATE_INSTANCE)
}

extern "C" fn no_encoders(_options: Id, out: *mut Id) -> i32 {
    refuse(out, COULD_NOT_FIND_ENCODER)
}

extern "C" fn invalid_session(_session: Id) -> i32 {
    VT_INVALID_SESSION
}
