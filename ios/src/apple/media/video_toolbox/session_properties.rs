//! `VTSession` property calls and the `kVT*` key constants of decompression sessions.
//!
//! Used by `super::session` at registration. Uses that module's session table,
//! `super::decoder::VideoDecoder`, `crate::apple::core_data::{collections, string}`, and
//! `crate::apple::shared::counted`.
//!
//! Main parts, in order: `register`, then the set, set-many and copy property handlers.

use super::decoder::VideoDecoder;
use super::session::{session_of, VT_INVALID_SESSION, VT_PARAMETER_ERROR};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};

const VT_PROPERTY_NOT_SUPPORTED: i32 = -12900;

/// Registers `VTSessionSetProperty`, its companions, and the `kVT*` string constants.
pub(super) fn register(registry: &mut Registry) {
    registry.function("VTSessionSetProperty", session_set_property as usize);
    registry.function("VTSessionSetProperties", session_set_properties as usize);
    registry.function("VTSessionCopyProperty", session_copy_property as usize);

    for (name, value) in [
        ("kVTDecompressionPropertyKey_RealTime", "RealTime"),
        ("kVTDecompressionPropertyKey_ThreadCount", "ThreadCount"),
        ("kVTDecompressionPropertyKey_FieldMode", "FieldMode"),
        ("kVTDecompressionPropertyKey_DeinterlaceMode", "DeinterlaceMode"),
        (
            "kVTDecompressionPropertyKey_ReducedResolutionDecode",
            "ReducedResolutionDecode",
        ),
        ("kVTDecompressionPropertyKey_PixelBufferPool", "PixelBufferPool"),
        (
            "kVTDecompressionPropertyKey_PixelBufferPoolIsShared",
            "PixelBufferPoolIsShared",
        ),
        (
            "kVTDecompressionPropertyKey_OutputPoolRequestedMinimumBufferCount",
            "OutputPoolRequestedMinimumBufferCount",
        ),
        (
            "kVTDecompressionPropertyKey_NumberOfFramesBeingDecoded",
            "NumberOfFramesBeingDecoded",
        ),
        (
            "kVTDecompressionPropertyKey_MinOutputPresentationTimeStampOfFramesBeingDecoded",
            "MinOutputPresentationTimeStampOfFramesBeingDecoded",
        ),
        (
            "kVTDecompressionPropertyKey_MaxOutputPresentationTimeStampOfFramesBeingDecoded",
            "MaxOutputPresentationTimeStampOfFramesBeingDecoded",
        ),
        (
            "kVTDecompressionPropertyKey_ContentHasInterframeDependencies",
            "ContentHasInterframeDependencies",
        ),
        (
            "kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder",
            "UsingHardwareAcceleratedVideoDecoder",
        ),
        (
            "kVTDecompressionPropertyKey_HardwareAccelerationRegionIndex",
            "HardwareAccelerationRegionIndex",
        ),
        (
            "kVTDecompressionPropertyKey_PixelTransferProperties",
            "PixelTransferProperties",
        ),
        ("kVTDecompressionPropertyKey_OnlyTheseFrames", "OnlyTheseFrames"),
        (
            "kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder",
            "EnableHardwareAcceleratedVideoDecoder",
        ),
        (
            "kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder",
            "RequireHardwareAcceleratedVideoDecoder",
        ),
        (
            "kVTVideoDecoderSpecification_PreferredDecoderGPURegistryID",
            "PreferredDecoderGPURegistryID",
        ),
        ("kVTPropertyTypeKey", "PropertyType"),
        ("kVTPropertyReadWriteStatusKey", "ReadWriteStatus"),
        ("kVTPropertyShouldBeSerializedKey", "ShouldBeSerialized"),
        ("kVTPropertySupportedValueMinimumKey", "SupportedValueMinimum"),
        ("kVTPropertySupportedValueMaximumKey", "SupportedValueMaximum"),
        ("kVTPropertySupportedValueListKey", "SupportedValueList"),
    ] {
        if registry.get(name).is_none() {
            registry.data(name, leak(string::make(value)));
        }
    }
}

extern "C" fn session_set_property(session_id: Id, property_key: Id, property_value: Id) -> i32 {
    if property_key == 0 || !string::is_string(property_key) {
        return VT_PARAMETER_ERROR;
    }
    let Some(session) = session_of(session_id) else {
        return VT_INVALID_SESSION;
    };
    let key = string::get(property_key);
    let mut guard = session.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.invalidated {
        return VT_INVALID_SESSION;
    }
    let previous = if property_value != 0 {
        counted::retain(property_value);
        guard.properties.insert(key, property_value)
    } else {
        guard.properties.remove(&key)
    };
    drop(guard);
    // Released without the lock: ending an object may call back into this session.
    if let Some(previous) = previous {
        counted::release(previous);
    }
    0
}

extern "C" fn session_set_properties(session_id: Id, property_dictionary: Id) -> i32 {
    if property_dictionary == 0 || !collections::is_dictionary(property_dictionary) {
        return VT_PARAMETER_ERROR;
    }
    for (key, value) in collections::dictionary_pairs(property_dictionary) {
        let status = session_set_property(session_id, key, value);
        if status != 0 {
            return status;
        }
    }
    0
}

extern "C" fn session_copy_property(
    session_id: Id,
    property_key: Id,
    _allocator: Id,
    property_value_out: *mut Id,
) -> i32 {
    if property_key == 0 || !string::is_string(property_key) || property_value_out.is_null() {
        return VT_PARAMETER_ERROR;
    }
    unsafe { *property_value_out = 0 };
    let Some(session) = session_of(session_id) else {
        return VT_INVALID_SESSION;
    };
    let key = string::get(property_key);
    let guard = session.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.invalidated {
        return VT_INVALID_SESSION;
    }
    if let Some(&value) = guard.properties.get(&key) {
        if value != 0 {
            counted::retain(value);
        }
        unsafe { *property_value_out = value };
        return 0;
    }
    match key.as_str() {
        "UsingHardwareAcceleratedVideoDecoder" => {
            let hardware = guard.decoder.as_ref().is_some_and(VideoDecoder::using_hardware);
            let value = collections::number_bool(hardware);
            counted::retain(value);
            unsafe { *property_value_out = value };
            0
        }
        "RealTime" => {
            let value = collections::number_bool(false);
            counted::retain(value);
            unsafe { *property_value_out = value };
            0
        }
        "ThreadCount" => {
            let value = collections::number_int(1);
            counted::retain(value);
            unsafe { *property_value_out = value };
            0
        }
        _ => VT_PROPERTY_NOT_SUPPORTED,
    }
}
