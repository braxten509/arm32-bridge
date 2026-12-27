//! `AVAssetWriterInputTaggedPixelBufferGroupAdaptor`: appends `CMTaggedBufferGroup` frames to a writer.
//!
//! Used by `super::mod` so apps and Swift's `TaggedPixelBufferGroupReceiver` can feed tagged
//! monoscopic or multiview pixel buffer groups into an `AVAssetWriterInput`.
//!
//! Uses `super::inputs`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::media::{core_media, core_video}`, `crate::apple::shared`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `TaggedAdaptorState`, `register`, and Objective-C adaptor handlers.

use std::sync::Mutex;

use super::inputs;
use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::CmTime;
use crate::apple::media::{core_media, core_video};
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols;

struct TaggedAdaptorState {
    input: Id,
    attributes: Id,
    pool: Id,
}

impl Drop for TaggedAdaptorState {
    fn drop(&mut self) {
        counted::release(self.input);
        counted::release(self.attributes);
        counted::release(self.pool);
    }
}

static TAGGED_ADAPTORS: Kind<Mutex<TaggedAdaptorState>> = Kind::new("AVAssetWriterInputTaggedPixelBufferGroupAdaptor");

/// Registers `AVAssetWriterInputTaggedPixelBufferGroupAdaptor`.
pub(super) fn register() {
    TAGGED_ADAPTORS.define();
    let adaptor = TAGGED_ADAPTORS.class();
    class_methods(
        adaptor,
        &[(
            "assetWriterInputTaggedPixelBufferGroupAdaptorWithAssetWriterInput:sourcePixelBufferAttributes:",
            tagged_adaptor_make as usize,
        )],
    );
    methods(
        adaptor,
        &[
            (
                "initWithAssetWriterInput:sourcePixelBufferAttributes:",
                tagged_adaptor_init as usize,
            ),
            ("assetWriterInput", tagged_adaptor_input as usize),
            ("sourcePixelBufferAttributes", tagged_adaptor_attributes as usize),
            ("pixelBufferPool", tagged_adaptor_pool as usize),
            (
                "appendTaggedPixelBufferGroup:withPresentationTime:",
                tagged_adaptor_append as usize,
            ),
        ],
    );
}

extern "C" fn tagged_adaptor_make(class: Class, _: Sel, input: Id, attributes: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(tagged_adaptor_init(instance, 0, input, attributes))
}

extern "C" fn tagged_adaptor_init(this: Id, _: Sel, input: Id, attributes: Id) -> Id {
    if input == 0 {
        collections::raise_named(
            "NSInvalidArgumentException",
            "*** -[AVAssetWriterInputTaggedPixelBufferGroupAdaptor initWithAssetWriterInput:sourcePixelBufferAttributes:] invalid parameter not satisfying: input != nil".to_string(),
        );
        return 0;
    }
    let settings = runtime::send(input, "outputSettings", &[]);
    let compression = if settings != 0 {
        collections::dictionary_named(settings, "AVVideoCompressionPropertiesKey")
    } else {
        0
    };
    let layer_ids = if compression != 0 {
        collections::dictionary_named(compression, "MVHEVCVideoLayerIDs")
    } else {
        0
    };
    if layer_ids == 0 {
        collections::raise_named(
            "NSInvalidArgumentException",
            "*** -[AVAssetWriterInputTaggedPixelBufferGroupAdaptor initWithAssetWriterInput:sourcePixelBufferAttributes:] Cannot create a new tagged buffer group adaptor with missing value for kVTCompressionPropertyKey_MVHEVCVideoLayerIDs key in the writer input's outputSettings".to_string(),
        );
        return 0;
    }
    let copied = if attributes != 0 {
        runtime::send(attributes, "copy", &[])
    } else {
        0
    };
    TAGGED_ADAPTORS.adopt(
        this,
        Mutex::new(TaggedAdaptorState {
            input: counted::retain(input),
            attributes: copied,
            pool: 0,
        }),
    )
}

extern "C" fn tagged_adaptor_input(this: Id, _: Sel) -> Id {
    TAGGED_ADAPTORS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).input
    })
}

extern "C" fn tagged_adaptor_attributes(this: Id, _: Sel) -> Id {
    TAGGED_ADAPTORS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).attributes
    })
}

extern "C" fn tagged_adaptor_pool(this: Id, _: Sel) -> Id {
    let Some(lock) = TAGGED_ADAPTORS.value(this) else {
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
            (string::make("Width"), collections::number_int(width as i64)),
            (string::make("Height"), collections::number_int(height as i64)),
            (
                string::make("PixelFormatType"),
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

extern "C" fn tagged_adaptor_append(this: Id, _: Sel, tagged_group: Id, presentation_time: CmTime) -> bool {
    if tagged_group == 0 {
        return false;
    }
    let Some(lock) = TAGGED_ADAPTORS.value(this) else {
        return false;
    };
    let input = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).input;
    let pixel_buffer = core_media::tagged_group_first_pixels(tagged_group);
    if pixel_buffer == 0 {
        return false;
    }
    inputs::append_pixel_buffer(input, pixel_buffer, presentation_time)
}
