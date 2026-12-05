//! OpenMAX AL COM interface tables, `XA_IID_*` catalog, vtable caller, and callback trampolines.
//!
//! Used by `super::openmaxal` to build guest vtables (`xa:<Interface>.<Method>`), invoke host
//! interface methods without holding the guest lock, and forward host audio/video callbacks back
//! into 32-bit guest functions. Uses `crate::engine::{log, memory, runtime}`.
//!
//! Main parts, in order: `INTERFACES` vtable descriptors, `KNOWN_INTERFACE_TYPES`,
//! `ALL_INTERFACE_ID_NAMES` (all 41 API 28 exports), `call_host`/`call_host_void`, and host
//! callback trampolines.

use crate::engine::log;
use crate::engine::memory::layout;
use crate::engine::runtime::{self, mem};

pub(super) const XA_RESULT_SUCCESS: u32 = 0;
pub(super) const XA_RESULT_PARAMETER_INVALID: u32 = 2;
pub(super) const XA_RESULT_FEATURE_UNSUPPORTED: u32 = 12;

/// Method names and argument kinds (after `self`): `u` scalar, `p` guest pointer, `*` custom.
pub(super) const INTERFACES: &[(&str, &[(&str, &str)])] = &[
    (
        "Object",
        &[
            ("Realize", "u"),
            ("Resume", "u"),
            ("GetState", "p"),
            ("GetInterface", "*"),
            ("RegisterCallback", "*"),
            ("AbortAsyncOperation", "*"),
            ("Destroy", "*"),
            ("SetPriority", "uu"),
            ("GetPriority", "pp"),
            ("SetLossOfControlInterfaces", "*"),
        ],
    ),
    (
        "Engine",
        &[
            ("CreateCameraDevice", "*"),
            ("CreateRadioDevice", "*"),
            ("CreateLEDDevice", "*"),
            ("CreateVibraDevice", "*"),
            ("CreateMediaPlayer", "*"),
            ("CreateMediaRecorder", "*"),
            ("CreateOutputMix", "*"),
            ("CreateMetadataExtractor", "*"),
            ("CreateExtensionObject", "*"),
            ("GetImplementationInfo", "*"),
            ("QuerySupportedProfiles", "p"),
            ("QueryNumSupportedInterfaces", "up"),
            ("QuerySupportedInterfaces", "*"),
            ("QueryNumSupportedExtensions", "p"),
            ("QuerySupportedExtension", "upp"),
            ("IsExtensionSupported", "pp"),
            ("QueryLEDCapabilities", "ppp"),
            ("QueryVibraCapabilities", "ppp"),
        ],
    ),
    (
        "Play",
        &[
            ("SetPlayState", "u"),
            ("GetPlayState", "p"),
            ("GetDuration", "p"),
            ("GetPosition", "p"),
            ("RegisterCallback", "*"),
            ("SetCallbackEventsMask", "u"),
            ("GetCallbackEventsMask", "p"),
            ("SetMarkerPosition", "u"),
            ("ClearMarkerPosition", ""),
            ("GetMarkerPosition", "p"),
            ("SetPositionUpdatePeriod", "u"),
            ("GetPositionUpdatePeriod", "p"),
        ],
    ),
    ("Seek", &[("SetPosition", "uu"), ("SetLoop", "uuu"), ("GetLoop", "ppp")]),
    (
        "Volume",
        &[
            ("SetVolumeLevel", "u"),
            ("GetVolumeLevel", "p"),
            ("GetMaxVolumeLevel", "p"),
            ("SetMute", "u"),
            ("GetMute", "p"),
            ("EnableStereoPosition", "u"),
            ("IsEnabledStereoPosition", "p"),
            ("SetStereoPosition", "u"),
            ("GetStereoPosition", "p"),
        ],
    ),
    (
        "PrefetchStatus",
        &[
            ("GetPrefetchStatus", "p"),
            ("GetFillLevel", "p"),
            ("RegisterCallback", "*"),
            ("SetCallbackEventsMask", "u"),
            ("GetCallbackEventsMask", "p"),
            ("SetFillUpdatePeriod", "u"),
            ("GetFillUpdatePeriod", "p"),
        ],
    ),
    (
        "PlaybackRate",
        &[
            ("SetRate", "u"),
            ("GetRate", "p"),
            ("SetPropertyConstraints", "u"),
            ("GetProperties", "p"),
            ("GetCapabilitiesOfRate", "up"),
            ("GetRateRange", "upppp"),
        ],
    ),
    (
        "OutputMix",
        &[
            ("GetDestinationOutputDeviceIDs", "pp"),
            ("RegisterDeviceChangeCallback", "*"),
            ("ReRoute", "up"),
        ],
    ),
    (
        "StreamInformation",
        &[
            ("QueryMediaContainerInformation", "p"),
            ("QueryStreamType", "up"),
            ("QueryStreamInformation", "up"),
            ("QueryStreamName", "upp"),
            ("RegisterStreamChangeCallback", "*"),
            ("QueryActiveStreams", "pp"),
            ("SetActiveStream", "uuu"),
        ],
    ),
    (
        "AndroidBufferQueue",
        &[
            ("RegisterCallback", "*"),
            ("Clear", ""),
            ("Enqueue", "*"),
            ("GetState", "p"),
            ("SetCallbackEventsMask", "u"),
            ("GetCallbackEventsMask", "p"),
        ],
    ),
    (
        "MetadataExtraction",
        &[
            ("GetItemCount", "p"),
            ("GetKeySize", "up"),
            ("GetKey", "uup"),
            ("GetValueSize", "up"),
            ("GetValue", "uup"),
            ("AddKeyFilter", "upupuu"),
            ("ClearKeyFilter", ""),
        ],
    ),
    (
        "DynamicInterfaceManagement",
        &[
            ("AddInterface", "*"),
            ("RemoveInterface", "*"),
            ("ResumeInterface", "*"),
            ("RegisterCallback", "*"),
        ],
    ),
    (
        "ConfigExtension",
        &[("SetConfiguration", "pup"), ("GetConfiguration", "ppp")],
    ),
];

/// Maps known `XA_IID_*` globals to their bridged COM interface table name.
pub(super) const KNOWN_INTERFACE_TYPES: &[(&str, &str)] = &[
    ("XA_IID_OBJECT", "Object"),
    ("XA_IID_ENGINE", "Engine"),
    ("XA_IID_PLAY", "Play"),
    ("XA_IID_SEEK", "Seek"),
    ("XA_IID_VOLUME", "Volume"),
    ("XA_IID_PREFETCHSTATUS", "PrefetchStatus"),
    ("XA_IID_PLAYBACKRATE", "PlaybackRate"),
    ("XA_IID_OUTPUTMIX", "OutputMix"),
    ("XA_IID_STREAMINFORMATION", "StreamInformation"),
    ("XA_IID_ANDROIDBUFFERQUEUESOURCE", "AndroidBufferQueue"),
    ("XA_IID_METADATAEXTRACTION", "MetadataExtraction"),
    ("XA_IID_DYNAMICINTERFACEMANAGEMENT", "DynamicInterfaceManagement"),
    ("XA_IID_CONFIGEXTENSION", "ConfigExtension"),
];

/// All 41 Android API 28 `XA_IID_*` data symbols exported by `libOpenMAXAL.so`.
pub(super) const ALL_INTERFACE_ID_NAMES: &[&str] = &[
    "XA_IID_ANDROIDBUFFERQUEUESOURCE",
    "XA_IID_AUDIODECODERCAPABILITIES",
    "XA_IID_AUDIOENCODER",
    "XA_IID_AUDIOENCODERCAPABILITIES",
    "XA_IID_AUDIOIODEVICECAPABILITIES",
    "XA_IID_CAMERA",
    "XA_IID_CAMERACAPABILITIES",
    "XA_IID_CONFIGEXTENSION",
    "XA_IID_DEVICEVOLUME",
    "XA_IID_DYNAMICINTERFACEMANAGEMENT",
    "XA_IID_DYNAMICSOURCE",
    "XA_IID_ENGINE",
    "XA_IID_EQUALIZER",
    "XA_IID_IMAGECONTROLS",
    "XA_IID_IMAGEDECODERCAPABILITIES",
    "XA_IID_IMAGEEFFECTS",
    "XA_IID_IMAGEENCODER",
    "XA_IID_IMAGEENCODERCAPABILITIES",
    "XA_IID_LED",
    "XA_IID_METADATAEXTRACTION",
    "XA_IID_METADATAINSERTION",
    "XA_IID_METADATATRAVERSAL",
    "XA_IID_NULL",
    "XA_IID_OBJECT",
    "XA_IID_OUTPUTMIX",
    "XA_IID_PLAY",
    "XA_IID_PLAYBACKRATE",
    "XA_IID_PREFETCHSTATUS",
    "XA_IID_RADIO",
    "XA_IID_RDS",
    "XA_IID_RECORD",
    "XA_IID_SEEK",
    "XA_IID_SNAPSHOT",
    "XA_IID_STREAMINFORMATION",
    "XA_IID_THREADSYNC",
    "XA_IID_VIBRA",
    "XA_IID_VIDEODECODERCAPABILITIES",
    "XA_IID_VIDEOENCODER",
    "XA_IID_VIDEOENCODERCAPABILITIES",
    "XA_IID_VIDEOPOSTPROCESSING",
    "XA_IID_VOLUME",
];

/// Calls a void-returning entry `index` (`AbortAsyncOperation`, `Destroy`) without the guest lock.
pub(super) fn call_host_void(interface: usize, index: usize) {
    let table = unsafe { *(interface as *const *const usize) };
    let function = unsafe { *table.add(index) };
    let this = interface as u64;
    runtime::without_gil(|| unsafe {
        std::mem::transmute::<usize, extern "C" fn(u64)>(function)(this);
    });
}

/// Calls entry `index` of a host OpenMAX AL interface vtable without holding the guest lock.
pub(super) fn call_host(interface: usize, index: usize, args: &[u64]) -> u32 {
    let table = unsafe { *(interface as *const *const usize) };
    let function = unsafe { *table.add(index) };
    let this = interface as u64;
    runtime::without_gil(|| unsafe {
        match args.len() {
            0 => std::mem::transmute::<usize, extern "C" fn(u64) -> u32>(function)(this),
            1 => std::mem::transmute::<usize, extern "C" fn(u64, u64) -> u32>(function)(this, args[0]),
            2 => std::mem::transmute::<usize, extern "C" fn(u64, u64, u64) -> u32>(function)(this, args[0], args[1]),
            3 => std::mem::transmute::<usize, extern "C" fn(u64, u64, u64, u64) -> u32>(function)(
                this, args[0], args[1], args[2],
            ),
            4 => std::mem::transmute::<usize, extern "C" fn(u64, u64, u64, u64, u64) -> u32>(function)(
                this, args[0], args[1], args[2], args[3],
            ),
            5 => std::mem::transmute::<usize, extern "C" fn(u64, u64, u64, u64, u64, u64) -> u32>(function)(
                this, args[0], args[1], args[2], args[3], args[4],
            ),
            6 => std::mem::transmute::<usize, extern "C" fn(u64, u64, u64, u64, u64, u64, u64) -> u32>(function)(
                this, args[0], args[1], args[2], args[3], args[4], args[5],
            ),
            7 => std::mem::transmute::<usize, extern "C" fn(u64, u64, u64, u64, u64, u64, u64, u64) -> u32>(function)(
                this, args[0], args[1], args[2], args[3], args[4], args[5], args[6],
            ),
            8 => std::mem::transmute::<usize, extern "C" fn(u64, u64, u64, u64, u64, u64, u64, u64, u64) -> u32>(
                function,
            )(
                this, args[0], args[1], args[2], args[3], args[4], args[5], args[6], args[7],
            ),
            9 => std::mem::transmute::<usize, extern "C" fn(u64, u64, u64, u64, u64, u64, u64, u64, u64, u64) -> u32>(
                function,
            )(
                this, args[0], args[1], args[2], args[3], args[4], args[5], args[6], args[7], args[8],
            ),
            _ => std::mem::transmute::<
                usize,
                extern "C" fn(u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64) -> u32,
            >(function)(
                this, args[0], args[1], args[2], args[3], args[4], args[5], args[6], args[7], args[8], args[9],
            ),
        }
    })
}

pub(super) struct CallbackRecord {
    pub(super) function: u32,
    pub(super) context: u32,
    pub(super) interface: u32,
}

fn try_host_to_guest(pointer: *const u8) -> u32 {
    if pointer.is_null() {
        return 0;
    }
    let memory = mem();
    let base = memory.host(0) as usize;
    let raw = pointer as usize;
    let Some(offset) = raw.checked_sub(base) else {
        return 0;
    };
    let Ok(guest) = u32::try_from(offset) else {
        return 0;
    };
    if layout().mapped(guest, u64::from(guest) + 1) {
        guest
    } else {
        0
    }
}

fn run_callback(record: &CallbackRecord, extra: &[u32]) -> u32 {
    let _lock = runtime::hold_gil();
    let uc = runtime::engine();
    let mut args = vec![record.interface, record.context];
    args.extend_from_slice(extra);
    match runtime::call_guest(uc, record.function, &args) {
        Ok(value) => value as u32,
        Err(error) => {
            log::line(&format!("[bridge] OpenMAX AL callback failed: {error}"));
            XA_RESULT_PARAMETER_INVALID
        }
    }
}

pub(super) extern "C" fn event_callback(_caller: usize, context: *mut CallbackRecord, event: u32) {
    if !context.is_null() {
        let _ = run_callback(unsafe { &*context }, &[event]);
    }
}

pub(super) extern "C" fn object_callback(
    _caller: usize,
    context: *mut CallbackRecord,
    event: u32,
    result: u32,
    parameter: u32,
    interface_pointer: usize,
) {
    if context.is_null() {
        return;
    }
    let guest_interface = super::openmaxal::find_guest_for_host(interface_pointer);
    let _ = run_callback(unsafe { &*context }, &[event, result, parameter, guest_interface]);
}

pub(super) extern "C" fn stream_change_callback(
    _caller: usize,
    event_id: u32,
    stream_index: u32,
    event_data: *const u8,
    context: *mut CallbackRecord,
) {
    if context.is_null() {
        return;
    }
    let _lock = runtime::hold_gil();
    let guest_data = try_host_to_guest(event_data);
    let uc = runtime::engine();
    let record = unsafe { &*context };
    if let Err(error) = runtime::call_guest(
        uc,
        record.function,
        &[record.interface, event_id, stream_index, guest_data, record.context],
    ) {
        log::line(&format!("[bridge] OpenMAX AL stream callback failed: {error}"));
    }
}

pub(super) extern "C" fn android_buffer_queue_callback(
    _caller: usize,
    callback_context: *mut CallbackRecord,
    buffer_context: usize,
    buffer_data: *const u8,
    data_size: u32,
    data_used: u32,
    items: *const u8,
    items_length: u32,
) -> u32 {
    if callback_context.is_null() {
        return XA_RESULT_PARAMETER_INVALID;
    }
    let _lock = runtime::hold_gil();
    let record = unsafe { &*callback_context };
    let guest_data = try_host_to_guest(buffer_data);
    let guest_items = if items.is_null() || items_length == 0 {
        0
    } else {
        let allocated = runtime::heap().malloc(items_length);
        if allocated != 0 {
            let slice = unsafe { std::slice::from_raw_parts(items, items_length as usize) };
            mem().write_bytes(allocated, slice);
        }
        allocated
    };
    let uc = runtime::engine();
    let result = match runtime::call_guest(
        uc,
        record.function,
        &[
            record.interface,
            record.context,
            buffer_context as u32,
            guest_data,
            data_size,
            data_used,
            guest_items,
            items_length,
        ],
    ) {
        Ok(value) => value as u32,
        Err(error) => {
            log::line(&format!("[bridge] OpenMAX AL buffer queue callback failed: {error}"));
            XA_RESULT_PARAMETER_INVALID
        }
    };
    if guest_items != 0 {
        runtime::heap().free(guest_items);
    }
    result
}
