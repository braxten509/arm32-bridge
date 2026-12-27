//! `AVAssetWriter` pixel-buffer and metadata adaptors, pass descriptions, and `AVOutputSettingsAssistant`.
//!
//! Used by `super::mod` to connect pixel-buffer pools, timed metadata groups, and preset output
//! dictionaries to `super::inputs`. Uses `super::{inputs, metadata}`, `crate::apple::media::core_video`,
//! `crate::apple::core_data`, `crate::apple::shared`, and `crate::loader::symbols`.
//!
//! Main parts, in order: state structs and preset list, `register`, pixel-buffer adaptor handlers,
//! metadata adaptor handlers, pass description handlers, and `AVOutputSettingsAssistant` handlers.

use std::sync::Mutex;

use super::inputs;
use super::metadata;
use super::sound_track::{AUDIO_FORMAT_AAC, DEFAULT_AUDIO_CHANNELS, DEFAULT_AUDIO_RATE};
use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::{self, CmTime, CmTimeRange};
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols;

const DEFAULT_AUDIO_BIT_RATE: i64 = 128_000;

const PRESET_NAMES: &[&str] = &[
    "AVOutputSettingsPreset640x480",
    "AVOutputSettingsPreset960x540",
    "AVOutputSettingsPreset1280x720",
    "AVOutputSettingsPreset1920x1080",
    "AVOutputSettingsPreset3840x2160",
    "AVOutputSettingsPresetHEVC1920x1080",
    "AVOutputSettingsPresetHEVC3840x2160",
];

struct PixelAdaptorState {
    input: Id,
    attributes: Id,
    pool: Id,
}

impl Drop for PixelAdaptorState {
    fn drop(&mut self) {
        counted::release(self.input);
        counted::release(self.attributes);
        counted::release(self.pool);
    }
}

struct MetadataAdaptorState {
    input: Id,
}

impl Drop for MetadataAdaptorState {
    fn drop(&mut self) {
        counted::release(self.input);
    }
}

struct AssistantState {
    preset: String,
    source_audio_format: Id,
    source_video_format: Id,
    average_frame_duration: CmTime,
    minimum_frame_duration: CmTime,
}

impl Drop for AssistantState {
    fn drop(&mut self) {
        core_video::released(self.source_audio_format);
        core_video::released(self.source_video_format);
    }
}

static PIXEL_ADAPTORS: Kind<Mutex<PixelAdaptorState>> = Kind::new("AVAssetWriterInputPixelBufferAdaptor");
static METADATA_ADAPTORS: Kind<MetadataAdaptorState> = Kind::new("AVAssetWriterInputMetadataAdaptor");
static PASS_DESCRIPTIONS: Kind<Vec<CmTimeRange>> = Kind::new("AVAssetWriterInputPassDescription");
static ASSISTANTS: Kind<Mutex<AssistantState>> = Kind::new("AVOutputSettingsAssistant");

/// Registers the pixel-buffer and metadata adaptors, pass descriptions, and `AVOutputSettingsAssistant`.
pub(super) fn register() {
    PIXEL_ADAPTORS.define();
    let pixel = PIXEL_ADAPTORS.class();
    class_methods(
        pixel,
        &[(
            "assetWriterInputPixelBufferAdaptorWithAssetWriterInput:sourcePixelBufferAttributes:",
            pixel_adaptor_make as usize,
        )],
    );
    methods(
        pixel,
        &[
            (
                "initWithAssetWriterInput:sourcePixelBufferAttributes:",
                pixel_adaptor_init as usize,
            ),
            ("assetWriterInput", pixel_adaptor_input as usize),
            ("sourcePixelBufferAttributes", pixel_adaptor_attributes as usize),
            ("pixelBufferPool", pixel_adaptor_pool as usize),
            ("appendPixelBuffer:withPresentationTime:", pixel_adaptor_append as usize),
        ],
    );

    METADATA_ADAPTORS.define();
    let metadata_class = METADATA_ADAPTORS.class();
    class_methods(
        metadata_class,
        &[(
            "assetWriterInputMetadataAdaptorWithAssetWriterInput:",
            metadata_adaptor_make as usize,
        )],
    );
    methods(
        metadata_class,
        &[
            ("initWithAssetWriterInput:", metadata_adaptor_init as usize),
            ("assetWriterInput", metadata_adaptor_input as usize),
            ("appendTimedMetadataGroup:", metadata_adaptor_append as usize),
        ],
    );

    PASS_DESCRIPTIONS.define();
    methods(
        PASS_DESCRIPTIONS.class(),
        &[("sourceTimeRanges", pass_source_ranges as usize)],
    );

    ASSISTANTS.define();
    let assistant = ASSISTANTS.class();
    class_methods(
        assistant,
        &[
            ("availableOutputSettingsPresets", assistant_presets as usize),
            ("outputSettingsAssistantWithPreset:", assistant_with_preset as usize),
        ],
    );
    methods(
        assistant,
        &[
            ("audioSettings", assistant_audio_settings as usize),
            ("videoSettings", assistant_video_settings as usize),
            ("outputFileType", assistant_file_type as usize),
            ("sourceAudioFormat", assistant_source_audio as usize),
            ("setSourceAudioFormat:", assistant_set_source_audio as usize),
            ("sourceVideoFormat", assistant_source_video as usize),
            ("setSourceVideoFormat:", assistant_set_source_video as usize),
            (
                "sourceVideoAverageFrameDuration",
                assistant_average_frame_duration as usize,
            ),
            (
                "setSourceVideoAverageFrameDuration:",
                assistant_set_average_frame_duration as usize,
            ),
            ("sourceVideoMinFrameDuration", assistant_min_frame_duration as usize),
            (
                "setSourceVideoMinFrameDuration:",
                assistant_set_min_frame_duration as usize,
            ),
        ],
    );
}

extern "C" fn pixel_adaptor_make(class: Class, _: Sel, input: Id, attributes: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(pixel_adaptor_init(instance, 0, input, attributes))
}

extern "C" fn pixel_adaptor_init(this: Id, _: Sel, input: Id, attributes: Id) -> Id {
    if input == 0 {
        return 0;
    }
    let copied = if attributes != 0 {
        runtime::send(attributes, "copy", &[])
    } else {
        0
    };
    PIXEL_ADAPTORS.adopt(
        this,
        Mutex::new(PixelAdaptorState {
            input: counted::retain(input),
            attributes: copied,
            pool: 0,
        }),
    )
}

extern "C" fn pixel_adaptor_input(this: Id, _: Sel) -> Id {
    PIXEL_ADAPTORS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).input
    })
}

extern "C" fn pixel_adaptor_attributes(this: Id, _: Sel) -> Id {
    PIXEL_ADAPTORS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).attributes
    })
}

extern "C" fn pixel_adaptor_pool(this: Id, _: Sel) -> Id {
    let Some(lock) = PIXEL_ADAPTORS.value(this) else {
        return 0;
    };
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.pool != 0 {
        return state.pool;
    }
    let Some((address, _)) = symbols::lookup("CVPixelBufferPoolCreate") else {
        return 0;
    };
    let create: extern "C" fn(usize, Id, Id, *mut Id) -> i32 = unsafe { std::mem::transmute(address) };
    let buffer_attributes = if state.attributes != 0 {
        counted::retain(state.attributes)
    } else {
        let (width, height) = inputs::dimensions_of(state.input);
        collections::dictionary_from(&[
            (string::hand_out("Width"), collections::number_int(width as i64)),
            (string::hand_out("Height"), collections::number_int(height as i64)),
            (
                string::hand_out("PixelFormatType"),
                collections::number_int(i64::from(core_video::FORMAT_BGRA)),
            ),
        ])
    };
    let mut pool: Id = 0;
    let status = create(0, 0, buffer_attributes, &mut pool);
    counted::release(buffer_attributes);
    if status == 0 {
        state.pool = pool;
    }
    state.pool
}

extern "C" fn pixel_adaptor_append(this: Id, _: Sel, pixel_buffer: Id, presentation_time: CmTime) -> bool {
    if pixel_buffer == 0 {
        return false;
    }
    let Some(adaptor_lock) = PIXEL_ADAPTORS.value(this) else {
        return false;
    };
    let input = adaptor_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .input;
    inputs::append_pixel_buffer(input, pixel_buffer, presentation_time)
}

extern "C" fn metadata_adaptor_make(class: Class, _: Sel, input: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(metadata_adaptor_init(instance, 0, input))
}

extern "C" fn metadata_adaptor_init(this: Id, _: Sel, input: Id) -> Id {
    if input == 0 {
        return 0;
    }
    METADATA_ADAPTORS.adopt(
        this,
        MetadataAdaptorState {
            input: counted::retain(input),
        },
    )
}

extern "C" fn metadata_adaptor_input(this: Id, _: Sel) -> Id {
    METADATA_ADAPTORS.value(this).map_or(0, |state| state.input)
}

extern "C" fn metadata_adaptor_append(this: Id, _: Sel, group: Id) -> bool {
    if group == 0 {
        return false;
    }
    let Some(adaptor) = METADATA_ADAPTORS.value(this) else {
        return false;
    };
    let (bytes, range) = metadata::encode_timed_group(group);
    inputs::append_raw_packet(adaptor.input, &bytes, range.start, range.duration)
}

extern "C" fn pass_source_ranges(this: Id, _: Sel) -> Id {
    let Some(ranges) = PASS_DESCRIPTIONS.value(this) else {
        return collections::array_autoreleased(&[]);
    };
    let values: Vec<Id> = ranges
        .iter()
        .map(|range| {
            runtime::send(
                runtime::class_named("NSValue"),
                "valueWithCMTimeRange:",
                &[range as *const CmTimeRange as usize],
            )
        })
        .collect();
    collections::array_autoreleased(&values)
}

extern "C" fn assistant_presets(_: Class, _: Sel) -> Id {
    let items: Vec<Id> = PRESET_NAMES.iter().map(|name| string::make(name)).collect();
    let array = collections::array_autoreleased(&items);
    for item in items {
        counted::release(item);
    }
    array
}

extern "C" fn assistant_with_preset(class: Class, _: Sel, preset: Id) -> Id {
    let name = string::get(preset);
    if name.is_empty() {
        return 0;
    }
    let instance = runtime::alloc_instance(class);
    let state = AssistantState {
        preset: name,
        source_audio_format: 0,
        source_video_format: 0,
        average_frame_duration: CmTime::new(1, 30),
        minimum_frame_duration: CmTime::new(1, 30),
    };
    counted::autorelease(ASSISTANTS.adopt(instance, Mutex::new(state)))
}

extern "C" fn assistant_audio_settings(_this: Id, _: Sel) -> Id {
    let dictionary = collections::dictionary_from(&[
        (
            string::hand_out("AVFormatIDKey"),
            collections::number_int(i64::from(AUDIO_FORMAT_AAC)),
        ),
        (
            string::hand_out("AVSampleRateKey"),
            collections::number_float(f64::from(DEFAULT_AUDIO_RATE)),
        ),
        (
            string::hand_out("AVNumberOfChannelsKey"),
            collections::number_int(i64::from(DEFAULT_AUDIO_CHANNELS)),
        ),
        (
            string::hand_out("AVEncoderBitRateKey"),
            collections::number_int(DEFAULT_AUDIO_BIT_RATE),
        ),
    ]);
    counted::autorelease(dictionary)
}

extern "C" fn assistant_video_settings(this: Id, _: Sel) -> Id {
    let preset = ASSISTANTS
        .value(this)
        .map(|lock| {
            lock.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .preset
                .clone()
        })
        .unwrap_or_default();
    let hevc = preset.contains("HEVC");
    let (width, height, bit_rate) = if preset.contains("3840x2160") {
        (3840i64, 2160i64, 20_000_000i64)
    } else if preset.contains("1920x1080") {
        (1920, 1080, 10_000_000)
    } else if preset.contains("1280x720") {
        (1280, 720, 5_000_000)
    } else if preset.contains("960x540") {
        (960, 540, 3_500_000)
    } else {
        (640, 480, 2_000_000)
    };
    let compression =
        collections::dictionary_from(&[(string::hand_out("AverageBitRate"), collections::number_int(bit_rate))]);
    let dictionary = collections::dictionary_from(&[
        (
            string::hand_out("AVVideoCodecKey"),
            string::hand_out(if hevc { "hvc1" } else { "avc1" }),
        ),
        (string::hand_out("AVVideoWidthKey"), collections::number_int(width)),
        (string::hand_out("AVVideoHeightKey"), collections::number_int(height)),
        (string::hand_out("AVVideoCompressionPropertiesKey"), compression),
    ]);
    counted::release(compression);
    counted::autorelease(dictionary)
}

extern "C" fn assistant_file_type(_this: Id, _: Sel) -> Id {
    counted::autorelease(string::make("com.apple.quicktime-movie"))
}

extern "C" fn assistant_source_audio(this: Id, _: Sel) -> Id {
    ASSISTANTS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .source_audio_format
    })
}

extern "C" fn assistant_set_source_audio(this: Id, _: Sel, format: Id) {
    if let Some(lock) = ASSISTANTS.value(this) {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        core_video::retained(format);
        let old = std::mem::replace(&mut state.source_audio_format, format);
        core_video::released(old);
    }
}

extern "C" fn assistant_source_video(this: Id, _: Sel) -> Id {
    ASSISTANTS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .source_video_format
    })
}

extern "C" fn assistant_set_source_video(this: Id, _: Sel, format: Id) {
    if let Some(lock) = ASSISTANTS.value(this) {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        core_video::retained(format);
        let old = std::mem::replace(&mut state.source_video_format, format);
        core_video::released(old);
    }
}

extern "C" fn assistant_average_frame_duration(this: Id, _: Sel) -> CmTime {
    ASSISTANTS.value(this).map_or(CmTime::INVALID, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .average_frame_duration
    })
}

extern "C" fn assistant_set_average_frame_duration(this: Id, _: Sel, duration: CmTime) {
    if let Some(lock) = ASSISTANTS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .average_frame_duration = duration;
    }
}

extern "C" fn assistant_min_frame_duration(this: Id, _: Sel) -> CmTime {
    ASSISTANTS.value(this).map_or(CmTime::INVALID, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .minimum_frame_duration
    })
}

extern "C" fn assistant_set_min_frame_duration(this: Id, _: Sel, duration: CmTime) {
    if let Some(lock) = ASSISTANTS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .minimum_frame_duration = duration;
    }
}
