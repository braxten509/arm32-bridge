//! The Android NDK `AMediaCodec` and `AMediaFormat` entry points, loaded from `libmediandk.so`.
//!
//! Used by `super::{mediacodec, encoder, sound_encoder}` on Android, so that the bridge starts on devices and builds that
//! lack a symbol instead of failing to link. Uses only `dlopen` and `dlsym`.
//!
//! Main parts, in order: `MediaCodecBufferInfo`, the `MediaNdkApi` function table, and `load_api`.

use std::ffi::{c_char, c_void, CStr};
use std::sync::OnceLock;

static MEDIA_NDK: OnceLock<Option<MediaNdkApi>> = OnceLock::new();

/// `AMediaCodecBufferInfo` C layout.
#[repr(C)]
#[derive(Default)]
pub(super) struct MediaCodecBufferInfo {
    pub(super) offset: i32,
    pub(super) size: i32,
    pub(super) presentation_time_us: i64,
    pub(super) flags: u32,
}

/// `AMediaFormat_getRect`, which Android added in API level 28.
pub(super) type FormatGetRect =
    unsafe extern "C" fn(*mut c_void, *const c_char, *mut i32, *mut i32, *mut i32, *mut i32) -> bool;

/// Function pointers resolved from `libmediandk.so`.
pub(super) struct MediaNdkApi {
    pub(super) create_decoder_by_type: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    pub(super) create_encoder_by_type: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    /// `AMediaCodec_setParameters`, which Android added in API level 26.
    pub(super) set_parameters: Option<unsafe extern "C" fn(*mut c_void, *const c_void) -> i32>,
    pub(super) delete_codec: unsafe extern "C" fn(*mut c_void) -> i32,
    pub(super) configure: unsafe extern "C" fn(*mut c_void, *const c_void, *mut c_void, *mut c_void, u32) -> i32,
    pub(super) start: unsafe extern "C" fn(*mut c_void) -> i32,
    pub(super) stop: unsafe extern "C" fn(*mut c_void) -> i32,
    pub(super) flush: unsafe extern "C" fn(*mut c_void) -> i32,
    pub(super) dequeue_input_buffer: unsafe extern "C" fn(*mut c_void, i64) -> isize,
    pub(super) get_input_buffer: unsafe extern "C" fn(*mut c_void, usize, *mut usize) -> *mut u8,
    pub(super) queue_input_buffer: unsafe extern "C" fn(*mut c_void, usize, libc::off_t, usize, u64, u32) -> i32,
    pub(super) dequeue_output_buffer: unsafe extern "C" fn(*mut c_void, *mut MediaCodecBufferInfo, i64) -> isize,
    pub(super) get_output_buffer: unsafe extern "C" fn(*mut c_void, usize, *mut usize) -> *mut u8,
    pub(super) release_output_buffer: unsafe extern "C" fn(*mut c_void, usize, bool) -> i32,
    pub(super) get_output_format: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    pub(super) format_new: unsafe extern "C" fn() -> *mut c_void,
    pub(super) format_delete: unsafe extern "C" fn(*mut c_void) -> i32,
    pub(super) format_set_string: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char),
    pub(super) format_set_int32: unsafe extern "C" fn(*mut c_void, *const c_char, i32),
    pub(super) format_set_buffer: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_void, usize),
    pub(super) format_get_int32: unsafe extern "C" fn(*mut c_void, *const c_char, *mut i32) -> bool,
    pub(super) format_get_rect: Option<FormatGetRect>,
}

/// Opens `libmediandk.so` once; `None` when the library or a needed symbol is missing.
pub(super) fn load_api() -> Option<&'static MediaNdkApi> {
    MEDIA_NDK.get_or_init(|| unsafe { open_library() }).as_ref()
}

unsafe fn open_library() -> Option<MediaNdkApi> {
    let library = libc::dlopen(c"libmediandk.so".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
    if library.is_null() {
        return None;
    }
    let resolve = |name: &CStr| -> Option<*mut c_void> {
        let symbol = libc::dlsym(library, name.as_ptr());
        (!symbol.is_null()).then_some(symbol)
    };
    macro_rules! load {
        ($name:literal) => {
            std::mem::transmute::<*mut c_void, _>(resolve($name)?)
        };
    }
    Some(MediaNdkApi {
        create_decoder_by_type: load!(c"AMediaCodec_createDecoderByType"),
        create_encoder_by_type: load!(c"AMediaCodec_createEncoderByType"),
        set_parameters: resolve(c"AMediaCodec_setParameters").map(|symbol| {
            std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void, *const c_void) -> i32>(symbol)
        }),
        delete_codec: load!(c"AMediaCodec_delete"),
        configure: load!(c"AMediaCodec_configure"),
        start: load!(c"AMediaCodec_start"),
        stop: load!(c"AMediaCodec_stop"),
        flush: load!(c"AMediaCodec_flush"),
        dequeue_input_buffer: load!(c"AMediaCodec_dequeueInputBuffer"),
        get_input_buffer: load!(c"AMediaCodec_getInputBuffer"),
        queue_input_buffer: load!(c"AMediaCodec_queueInputBuffer"),
        dequeue_output_buffer: load!(c"AMediaCodec_dequeueOutputBuffer"),
        get_output_buffer: load!(c"AMediaCodec_getOutputBuffer"),
        release_output_buffer: load!(c"AMediaCodec_releaseOutputBuffer"),
        get_output_format: load!(c"AMediaCodec_getOutputFormat"),
        format_new: load!(c"AMediaFormat_new"),
        format_delete: load!(c"AMediaFormat_delete"),
        format_set_string: load!(c"AMediaFormat_setString"),
        format_set_int32: load!(c"AMediaFormat_setInt32"),
        format_set_buffer: load!(c"AMediaFormat_setBuffer"),
        format_get_int32: load!(c"AMediaFormat_getInt32"),
        format_get_rect: resolve(c"AMediaFormat_getRect")
            .map(|symbol| std::mem::transmute::<*mut c_void, FormatGetRect>(symbol)),
    })
}
