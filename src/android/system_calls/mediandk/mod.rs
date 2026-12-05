//! Android `libmediandk.so` API 28 media, codec, extractor, muxer, DRM, and image-reader bridge.
//!
//! Used by `super::handler_for`, `super::phone_handles`, and `super::data_import` for all 147
//! API 28 `libmediandk.so` functions and 67 `AMEDIAFORMAT_KEY_*` data globals.
//!
//! Uses `crate::engine::runtime` and its Android submodules (`host`, `format`, `codec`,
//! `codec_async`, `codec_buffers`, `codec_crypto`, `data_source`, `extractor`, `muxer`, `drm`,
//! `drm_requests`, `drm_crypto`, `image_reader`, `image`).
//!
//! Main parts, in order: Android submodules, `NAMES` export list, `format_key_import` for
//! `AMEDIAFORMAT_KEY_*` string pointer globals, and `handler` dispatch.

#[cfg(target_os = "android")]
mod codec;
#[cfg(target_os = "android")]
mod codec_async;
#[cfg(target_os = "android")]
mod codec_buffers;
#[cfg(target_os = "android")]
mod codec_crypto;
#[cfg(target_os = "android")]
mod data_source;
#[cfg(target_os = "android")]
mod drm;
#[cfg(target_os = "android")]
mod drm_crypto;
#[cfg(target_os = "android")]
mod drm_requests;
#[cfg(target_os = "android")]
mod extractor;
#[cfg(target_os = "android")]
mod format;
#[cfg(target_os = "android")]
mod host;
#[cfg(target_os = "android")]
mod image;
#[cfg(target_os = "android")]
mod image_reader;
#[cfg(target_os = "android")]
mod muxer;

use crate::engine::runtime::{mem, shared, Handler};

/// All 147 Android API 28 `libmediandk.so` functions handled on the phone build.
pub const NAMES: &[&str] = &[
    "AImageReader_acquireLatestImage",
    "AImageReader_acquireLatestImageAsync",
    "AImageReader_acquireNextImage",
    "AImageReader_acquireNextImageAsync",
    "AImageReader_delete",
    "AImageReader_getFormat",
    "AImageReader_getHeight",
    "AImageReader_getMaxImages",
    "AImageReader_getWidth",
    "AImageReader_getWindow",
    "AImageReader_new",
    "AImageReader_newWithUsage",
    "AImageReader_setBufferRemovedListener",
    "AImageReader_setImageListener",
    "AImage_delete",
    "AImage_deleteAsync",
    "AImage_getCropRect",
    "AImage_getFormat",
    "AImage_getHardwareBuffer",
    "AImage_getHeight",
    "AImage_getNumberOfPlanes",
    "AImage_getPlaneData",
    "AImage_getPlanePixelStride",
    "AImage_getPlaneRowStride",
    "AImage_getTimestamp",
    "AImage_getWidth",
    "AMediaCodecActionCode_isRecoverable",
    "AMediaCodecActionCode_isTransient",
    "AMediaCodecCryptoInfo_delete",
    "AMediaCodecCryptoInfo_getClearBytes",
    "AMediaCodecCryptoInfo_getEncryptedBytes",
    "AMediaCodecCryptoInfo_getIV",
    "AMediaCodecCryptoInfo_getKey",
    "AMediaCodecCryptoInfo_getMode",
    "AMediaCodecCryptoInfo_getNumSubSamples",
    "AMediaCodecCryptoInfo_new",
    "AMediaCodecCryptoInfo_setPattern",
    "AMediaCodec_configure",
    "AMediaCodec_createCodecByName",
    "AMediaCodec_createDecoderByType",
    "AMediaCodec_createEncoderByType",
    "AMediaCodec_createInputSurface",
    "AMediaCodec_createPersistentInputSurface",
    "AMediaCodec_delete",
    "AMediaCodec_dequeueInputBuffer",
    "AMediaCodec_dequeueOutputBuffer",
    "AMediaCodec_flush",
    "AMediaCodec_getBufferFormat",
    "AMediaCodec_getInputBuffer",
    "AMediaCodec_getInputFormat",
    "AMediaCodec_getName",
    "AMediaCodec_getOutputBuffer",
    "AMediaCodec_getOutputFormat",
    "AMediaCodec_queueInputBuffer",
    "AMediaCodec_queueSecureInputBuffer",
    "AMediaCodec_releaseCrypto",
    "AMediaCodec_releaseName",
    "AMediaCodec_releaseOutputBuffer",
    "AMediaCodec_releaseOutputBufferAtTime",
    "AMediaCodec_setAsyncNotifyCallback",
    "AMediaCodec_setInputSurface",
    "AMediaCodec_setOutputSurface",
    "AMediaCodec_setParameters",
    "AMediaCodec_signalEndOfInputStream",
    "AMediaCodec_start",
    "AMediaCodec_stop",
    "AMediaCrypto_delete",
    "AMediaCrypto_isCryptoSchemeSupported",
    "AMediaCrypto_new",
    "AMediaCrypto_requiresSecureDecoderComponent",
    "AMediaDataSource_delete",
    "AMediaDataSource_new",
    "AMediaDataSource_setClose",
    "AMediaDataSource_setGetSize",
    "AMediaDataSource_setReadAt",
    "AMediaDataSource_setUserdata",
    "AMediaDrm_closeSession",
    "AMediaDrm_createByUUID",
    "AMediaDrm_decrypt",
    "AMediaDrm_encrypt",
    "AMediaDrm_getKeyRequest",
    "AMediaDrm_getPropertyByteArray",
    "AMediaDrm_getPropertyString",
    "AMediaDrm_getProvisionRequest",
    "AMediaDrm_getSecureStops",
    "AMediaDrm_isCryptoSchemeSupported",
    "AMediaDrm_openSession",
    "AMediaDrm_provideKeyResponse",
    "AMediaDrm_provideProvisionResponse",
    "AMediaDrm_queryKeyStatus",
    "AMediaDrm_release",
    "AMediaDrm_releaseSecureStops",
    "AMediaDrm_removeKeys",
    "AMediaDrm_restoreKeys",
    "AMediaDrm_setOnEventListener",
    "AMediaDrm_setPropertyByteArray",
    "AMediaDrm_setPropertyString",
    "AMediaDrm_sign",
    "AMediaDrm_verify",
    "AMediaExtractor_advance",
    "AMediaExtractor_delete",
    "AMediaExtractor_getCachedDuration",
    "AMediaExtractor_getFileFormat",
    "AMediaExtractor_getPsshInfo",
    "AMediaExtractor_getSampleCryptoInfo",
    "AMediaExtractor_getSampleFlags",
    "AMediaExtractor_getSampleFormat",
    "AMediaExtractor_getSampleSize",
    "AMediaExtractor_getSampleTime",
    "AMediaExtractor_getSampleTrackIndex",
    "AMediaExtractor_getTrackCount",
    "AMediaExtractor_getTrackFormat",
    "AMediaExtractor_new",
    "AMediaExtractor_readSampleData",
    "AMediaExtractor_seekTo",
    "AMediaExtractor_selectTrack",
    "AMediaExtractor_setDataSource",
    "AMediaExtractor_setDataSourceCustom",
    "AMediaExtractor_setDataSourceFd",
    "AMediaExtractor_unselectTrack",
    "AMediaFormat_delete",
    "AMediaFormat_getBuffer",
    "AMediaFormat_getDouble",
    "AMediaFormat_getFloat",
    "AMediaFormat_getInt32",
    "AMediaFormat_getInt64",
    "AMediaFormat_getRect",
    "AMediaFormat_getSize",
    "AMediaFormat_getString",
    "AMediaFormat_new",
    "AMediaFormat_setBuffer",
    "AMediaFormat_setDouble",
    "AMediaFormat_setFloat",
    "AMediaFormat_setInt32",
    "AMediaFormat_setInt64",
    "AMediaFormat_setRect",
    "AMediaFormat_setSize",
    "AMediaFormat_setString",
    "AMediaFormat_toString",
    "AMediaMuxer_addTrack",
    "AMediaMuxer_delete",
    "AMediaMuxer_new",
    "AMediaMuxer_setLocation",
    "AMediaMuxer_setOrientationHint",
    "AMediaMuxer_start",
    "AMediaMuxer_stop",
    "AMediaMuxer_writeSampleData",
];

/// Guest `const char*` slot for an `AMEDIAFORMAT_KEY_*` data import.
pub fn format_key_import(name: &str) -> u32 {
    let text = host_format_key_text(name).unwrap_or_else(|| fallback_key_text(name));
    let mut runtime = shared();
    let guest_string = runtime.misc_cstr(&text);
    let slot = runtime.misc_alloc(4, 4);
    mem().write_u32(slot, guest_string);
    slot
}

/// Dispatches all 147 Android API 28 `libmediandk.so` functions on Android builds.
pub fn handler(name: &str) -> Option<Handler> {
    #[cfg(target_os = "android")]
    {
        format::handler(name)
            .or_else(|| codec_crypto::handler(name))
            .or_else(|| codec::handler(name))
            .or_else(|| data_source::handler(name))
            .or_else(|| extractor::handler(name))
            .or_else(|| muxer::handler(name))
            .or_else(|| drm::handler(name))
            .or_else(|| image_reader::handler(name))
            .or_else(|| image::handler(name))
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = name;
        None
    }
}

fn host_format_key_text(name: &str) -> Option<String> {
    #[cfg(target_os = "android")]
    unsafe {
        let symbol = host::resolve_symbol(name)? as *const *const libc::c_char;
        if symbol.is_null() {
            return None;
        }
        let pointer = *symbol;
        if pointer.is_null() {
            return None;
        }
        Some(std::ffi::CStr::from_ptr(pointer).to_string_lossy().into_owned())
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = name;
        None
    }
}

fn fallback_key_text(name: &str) -> String {
    match name {
        "AMEDIAFORMAT_KEY_BIT_RATE" => "bitrate".to_string(),
        "AMEDIAFORMAT_KEY_DURATION" => "durationUs".to_string(),
        "AMEDIAFORMAT_KEY_CSD_0" => "csd-0".to_string(),
        "AMEDIAFORMAT_KEY_CSD_1" => "csd-1".to_string(),
        "AMEDIAFORMAT_KEY_CSD_2" => "csd-2".to_string(),
        "AMEDIAFORMAT_KEY_DISPLAY_CROP" => "crop".to_string(),
        "AMEDIAFORMAT_KEY_ROTATION" => "rotation-degrees".to_string(),
        "AMEDIAFORMAT_KEY_TIME_US" => "timeUs".to_string(),
        _ => name
            .strip_prefix("AMEDIAFORMAT_KEY_")
            .unwrap_or(name)
            .to_ascii_lowercase()
            .replace('_', "-"),
    }
}
