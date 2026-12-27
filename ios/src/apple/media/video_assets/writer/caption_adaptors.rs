//! Caption conformer, conversion validator, and `AVAssetWriter`/`AVAssetReader` caption adaptors.
//!
//! Used by `super::mod` to write `AVCaption` and `AVCaptionGroup` items into timed-text tracks
//! (`tx3g`) and read them back via `AVAssetReaderOutputCaptionAdaptor`.
//!
//! Uses `super::{captions, inputs}`, `crate::apple::media::{core_video, video_toolbox}`,
//! `crate::apple::core_data::collections`, and `crate::apple::shared`.
//!
//! Main parts, in order: validator constants and adaptor state types, `register`, conformer and
//! validator handlers, writer caption adaptor handlers, and reader caption adaptor handlers.

use std::sync::Mutex;

use super::captions;
use super::inputs;
use crate::apple::core_data::collections;
use crate::apple::media::core_video::{self, CmTime, CmTimeRange};
use crate::apple::media::video_toolbox::sample_buffers::read_sample_packet;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole as Number};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::leak;

const VALIDATOR_COMPLETED: isize = 2;
const VALIDATOR_STOPPED: isize = 3;

struct WriterCaptionAdaptor {
    input: Id,
}

impl Drop for WriterCaptionAdaptor {
    fn drop(&mut self) {
        counted::release(self.input);
    }
}

struct ReaderCaptionAdaptor {
    track_output: Id,
    validation_delegate: Id,
    previous_texts: Vec<String>,
}

impl Drop for ReaderCaptionAdaptor {
    fn drop(&mut self) {
        counted::release(self.track_output);
    }
}

static WRITER_ADAPTORS: Kind<WriterCaptionAdaptor> = Kind::new("AVAssetWriterInputCaptionAdaptor");
static READER_ADAPTORS: Kind<Mutex<ReaderCaptionAdaptor>> = Kind::new("AVAssetReaderOutputCaptionAdaptor");

const CONVERSION_CLASSES: &[Described] = &[
    Described {
        name: "AVCaptionFormatConformer",
        properties: &[
            ("conversionSettings", Copied),
            ("conformsCaptionsToTimeRange", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "AVCaptionConversionValidator",
        properties: &[
            ("captions", Copied),
            ("conversionSettings", Copied),
            ("warnings", Copied),
            ("status", Number(0)),
        ],
        ..BARE
    },
    Described {
        name: "AVCaptionConversionWarning",
        properties: &[("warningType", Copied), ("adjustment", Strong)],
        ..BARE
    },
    Described {
        name: "AVCaptionConversionAdjustment",
        properties: &[("adjustmentType", Copied)],
        ..BARE
    },
    Described {
        name: "AVCaptionConversionTimeRangeAdjustment",
        parent: "AVCaptionConversionAdjustment",
        ..BARE
    },
];

/// Registers caption conformer, validator, and both writer and reader caption adaptors.
pub(super) fn register() {
    describe(CONVERSION_CLASSES);

    let conformer = runtime::class_named("AVCaptionFormatConformer");
    class_methods(
        conformer,
        &[("captionFormatConformerWithConversionSettings:", conformer_make as usize)],
    );
    methods(
        conformer,
        &[
            ("initWithConversionSettings:", conformer_init as usize),
            ("conformedCaptionForCaption:error:", conformer_conform as usize),
        ],
    );

    let validator = runtime::class_named("AVCaptionConversionValidator");
    class_methods(
        validator,
        &[(
            "captionConversionValidatorWithCaptions:timeRange:conversionSettings:",
            validator_make as usize,
        )],
    );
    methods(
        validator,
        &[
            (
                "initWithCaptions:timeRange:conversionSettings:",
                validator_init as usize,
            ),
            ("timeRange", captions::group_time_range as usize),
            (
                "validateCaptionConversionWithWarningHandler:",
                validator_validate as usize,
            ),
            ("stopValidating", validator_stop as usize),
        ],
    );

    let adjustment = runtime::class_named("AVCaptionConversionTimeRangeAdjustment");
    methods(
        adjustment,
        &[
            ("startTimeOffset", adjustment_zero as usize),
            ("durationOffset", adjustment_zero as usize),
        ],
    );

    WRITER_ADAPTORS.define();
    let writer_adaptor = WRITER_ADAPTORS.class();
    class_methods(
        writer_adaptor,
        &[(
            "assetWriterInputCaptionAdaptorWithAssetWriterInput:",
            writer_adaptor_make as usize,
        )],
    );
    methods(
        writer_adaptor,
        &[
            ("initWithAssetWriterInput:", writer_adaptor_init as usize),
            ("assetWriterInput", writer_adaptor_input as usize),
            ("appendCaption:", writer_adaptor_append_caption as usize),
            ("appendCaptionGroup:", writer_adaptor_append_group as usize),
        ],
    );

    READER_ADAPTORS.define();
    let reader_adaptor = READER_ADAPTORS.class();
    class_methods(
        reader_adaptor,
        &[(
            "assetReaderOutputCaptionAdaptorWithAssetReaderTrackOutput:",
            reader_adaptor_make as usize,
        )],
    );
    methods(
        reader_adaptor,
        &[
            ("initWithAssetReaderTrackOutput:", reader_adaptor_init as usize),
            ("assetReaderTrackOutput", reader_adaptor_output as usize),
            ("nextCaptionGroup", reader_adaptor_next_group as usize),
            (
                "captionsNotPresentInPreviousGroupsInCaptionGroup:",
                reader_adaptor_new_captions as usize,
            ),
            ("validationDelegate", reader_adaptor_delegate as usize),
            ("setValidationDelegate:", reader_adaptor_set_delegate as usize),
        ],
    );
}

extern "C" fn conformer_make(class: Class, _: Sel, settings: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(conformer_init(instance, 0, settings))
}

extern "C" fn conformer_init(this: Id, _: Sel, settings: Id) -> Id {
    runtime::send(this, "setConversionSettings:", &[settings]);
    this
}

extern "C" fn conformer_conform(_this: Id, _: Sel, caption: Id, error: *mut Id) -> Id {
    if !error.is_null() {
        unsafe { *error = 0 };
    }
    if caption == 0 {
        return 0;
    }
    counted::autorelease(captions::copy_caption_object(caption))
}

extern "C" fn validator_make(class: Class, _: Sel, captions: Id, range: CmTimeRange, settings: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(validator_init(instance, 0, captions, range, settings))
}

extern "C" fn validator_init(this: Id, _: Sel, list: Id, range: CmTimeRange, settings: Id) -> Id {
    let copied = collections::array_from(&collections::array_items(list));
    property_set_object(this, "captions", copied);
    counted::release(copied);
    property_set(this, captions::KEY_RANGE, leak(range) as u64);
    runtime::send(this, "setConversionSettings:", &[settings]);
    let empty = collections::array_from(&[]);
    property_set_object(this, "warnings", empty);
    counted::release(empty);
    this
}

extern "C" fn validator_validate(this: Id, _: Sel, _handler: usize) {
    runtime::send(this, "setStatus:", &[VALIDATOR_COMPLETED as usize]);
    done_blocks::run(0, || {});
}

extern "C" fn validator_stop(this: Id, _: Sel) {
    runtime::send(this, "setStatus:", &[VALIDATOR_STOPPED as usize]);
}

extern "C" fn adjustment_zero(_this: Id, _: Sel) -> CmTime {
    CmTime::new(0, 1)
}

extern "C" fn writer_adaptor_make(class: Class, _: Sel, input: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(writer_adaptor_init(instance, 0, input))
}

extern "C" fn writer_adaptor_init(this: Id, _: Sel, input: Id) -> Id {
    if input == 0 {
        return 0;
    }
    WRITER_ADAPTORS.adopt(
        this,
        WriterCaptionAdaptor {
            input: counted::retain(input),
        },
    )
}

extern "C" fn writer_adaptor_input(this: Id, _: Sel) -> Id {
    WRITER_ADAPTORS.value(this).map_or(0, |adaptor| adaptor.input)
}

fn encode_tx3g_text(text: &str) -> Vec<u8> {
    let raw = text.as_bytes();
    let length = raw.len().min(usize::from(u16::MAX));
    let mut packet = Vec::with_capacity(2 + length);
    packet.extend_from_slice(&(length as u16).to_be_bytes());
    packet.extend_from_slice(&raw[..length]);
    packet
}

extern "C" fn writer_adaptor_append_caption(this: Id, _: Sel, caption: Id) {
    let Some(adaptor) = WRITER_ADAPTORS.value(this) else {
        return;
    };
    if caption == 0 {
        return;
    }
    let text = captions::text_of(caption);
    let range = captions::range_of(caption);
    let packet = encode_tx3g_text(&text);
    let _ = inputs::append_raw_packet(adaptor.input, &packet, range.start, range.duration);
}

extern "C" fn writer_adaptor_append_group(this: Id, _: Sel, group: Id) {
    let Some(adaptor) = WRITER_ADAPTORS.value(this) else {
        return;
    };
    if group == 0 {
        return;
    }
    let list = collections::array_items(runtime::send(group, "captions", &[]));
    let joined: Vec<String> = list
        .into_iter()
        .map(captions::text_of)
        .filter(|text| !text.is_empty())
        .collect();
    let range = captions::group_range_of(group);
    let packet = encode_tx3g_text(&joined.join("\n"));
    let _ = inputs::append_raw_packet(adaptor.input, &packet, range.start, range.duration);
}

extern "C" fn reader_adaptor_make(class: Class, _: Sel, output: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(reader_adaptor_init(instance, 0, output))
}

extern "C" fn reader_adaptor_init(this: Id, _: Sel, output: Id) -> Id {
    if output == 0 {
        return 0;
    }
    READER_ADAPTORS.adopt(
        this,
        Mutex::new(ReaderCaptionAdaptor {
            track_output: counted::retain(output),
            validation_delegate: 0,
            previous_texts: Vec::new(),
        }),
    )
}

extern "C" fn reader_adaptor_output(this: Id, _: Sel) -> Id {
    READER_ADAPTORS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .track_output
    })
}

extern "C" fn reader_adaptor_next_group(this: Id, _: Sel) -> Id {
    let Some(lock) = READER_ADAPTORS.value(this) else {
        return 0;
    };
    let output = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .track_output;
    let sample = runtime::send(output, "copyNextSampleBuffer", &[]);
    if sample == 0 {
        return 0;
    }
    let Some((bytes, presentation_time, duration, _)) = read_sample_packet(sample) else {
        core_video::released(sample);
        return 0;
    };
    core_video::released(sample);
    let text = if bytes.len() >= 2 {
        let length = u16::from_be_bytes([bytes[0], bytes[1]]) as usize;
        let payload = bytes.get(2..2 + length).unwrap_or(&bytes[2..]);
        String::from_utf8_lossy(payload).into_owned()
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let range = CmTimeRange {
        start: presentation_time,
        duration,
    };
    let list = if text.is_empty() {
        collections::array_from(&[])
    } else {
        let caption = captions::make_caption(&text, range);
        let array = collections::array_from(&[caption]);
        counted::release(caption);
        array
    };
    let group = captions::make_group(list, range);
    counted::release(list);
    counted::autorelease(group)
}

extern "C" fn reader_adaptor_new_captions(this: Id, _: Sel, group: Id) -> Id {
    let Some(lock) = READER_ADAPTORS.value(this) else {
        return collections::array_autoreleased(&[]);
    };
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let list = collections::array_items(runtime::send(group, "captions", &[]));
    let mut novel = Vec::new();
    let mut current_texts = Vec::new();
    for caption in list {
        let text = captions::text_of(caption);
        if !state.previous_texts.contains(&text) {
            novel.push(caption);
        }
        current_texts.push(text);
    }
    state.previous_texts = current_texts;
    collections::array_autoreleased(&novel)
}

extern "C" fn reader_adaptor_delegate(this: Id, _: Sel) -> Id {
    READER_ADAPTORS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .validation_delegate
    })
}

extern "C" fn reader_adaptor_set_delegate(this: Id, _: Sel, delegate: Id) {
    if let Some(lock) = READER_ADAPTORS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .validation_delegate = delegate;
    }
}
