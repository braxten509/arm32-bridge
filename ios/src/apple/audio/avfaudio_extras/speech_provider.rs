//! `AVSpeechSynthesisMarker`, `AVSpeechSynthesisProvider*`, and speech synthesizer extensions.
//!
//! Used by `super::register` to implement `AVSpeechSynthesisMarker`,
//! `AVSpeechSynthesisProviderVoice`, `AVSpeechSynthesisProviderRequest`,
//! `AVSpeechSynthesisProviderAudioUnit`, and missing speech synthesizer/utterance/voice selectors.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted,
//! done_blocks, handler_blocks, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: marker constants and `TextRange`, `register`, property helpers, and
//! speech marker/provider/synthesizer Objective-C methods.

use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
const PERMISSION_DENIED: usize = 1;
const MARKER_PHONEME: isize = 0;
const MARKER_WORD: isize = 1;
const MARKER_SENTENCE: isize = 2;
const MARKER_PARAGRAPH: isize = 3;
const MARKER_BOOKMARK: isize = 4;

#[repr(C)]
#[derive(Clone, Copy)]
struct TextRange {
    location: usize,
    length: usize,
}

/// Registers `AVSpeechSynthesisMarker`, speech provider classes, and speech synthesizer extensions.
pub(super) fn register() {
    register_speech_provider_and_markers();
}

fn register_speech_provider_and_markers() {
    let marker = define_class("AVSpeechSynthesisMarker", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        marker,
        &[
            (
                "initWithMarkerType:forTextRange:atByteSampleOffset:",
                marker_init_type as usize,
            ),
            ("initWithWordRange:atByteSampleOffset:", marker_init_word as usize),
            (
                "initWithSentenceRange:atByteSampleOffset:",
                marker_init_sentence as usize,
            ),
            (
                "initWithParagraphRange:atByteSampleOffset:",
                marker_init_paragraph as usize,
            ),
            (
                "initWithPhonemeString:atByteSampleOffset:",
                marker_init_phoneme as usize,
            ),
            (
                "initWithBookmarkName:atByteSampleOffset:",
                marker_init_bookmark as usize,
            ),
            ("mark", marker_mark as usize),
            ("setMark:", marker_set_mark as usize),
            ("byteSampleOffset", marker_byte_offset as usize),
            ("setByteSampleOffset:", marker_set_byte_offset as usize),
            ("textRange", marker_text_range as usize),
            ("setTextRange:", marker_set_text_range as usize),
            ("bookmarkName", marker_bookmark_name as usize),
            ("setBookmarkName:", marker_set_bookmark_name as usize),
            ("phoneme", marker_phoneme as usize),
            ("setPhoneme:", marker_set_phoneme as usize),
        ],
    );

    let provider_voice = define_class("AVSpeechSynthesisProviderVoice", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(provider_voice, &[("updateSpeechVoices", class_return_nothing as usize)]);
    methods(
        provider_voice,
        &[
            (
                "initWithName:identifier:primaryLanguages:supportedLanguages:",
                provider_voice_init as usize,
            ),
            ("name", provider_voice_name as usize),
            ("identifier", provider_voice_identifier as usize),
            ("primaryLanguages", provider_voice_primary_languages as usize),
            ("supportedLanguages", provider_voice_supported_languages as usize),
            ("voiceSize", provider_voice_size as usize),
            ("setVoiceSize:", provider_voice_set_size as usize),
            ("version", provider_voice_version as usize),
            ("setVersion:", provider_voice_set_version as usize),
            ("gender", provider_voice_gender as usize),
            ("setGender:", provider_voice_set_gender as usize),
            ("age", provider_voice_age as usize),
            ("setAge:", provider_voice_set_age as usize),
        ],
    );

    let provider_request = define_class("AVSpeechSynthesisProviderRequest", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        provider_request,
        &[
            ("initWithSSMLRepresentation:voice:", provider_request_init as usize),
            ("ssmlRepresentation", provider_request_ssml as usize),
            ("voice", provider_request_voice as usize),
        ],
    );

    let provider_unit = define_class(
        "AVSpeechSynthesisProviderAudioUnit",
        "AUAudioUnit",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        provider_unit,
        &[
            ("speechVoices", provider_unit_voices as usize),
            ("setSpeechVoices:", provider_unit_set_voices as usize),
            (
                "speechSynthesisOutputMetadataBlock",
                provider_unit_metadata_block as usize,
            ),
            (
                "setSpeechSynthesisOutputMetadataBlock:",
                provider_unit_set_metadata_block as usize,
            ),
            ("synthesizeSpeechRequest:", provider_unit_synthesize as usize),
            ("cancelSpeechRequest", provider_unit_cancel as usize),
        ],
    );

    let synthesizer = runtime::class_named("AVSpeechSynthesizer");
    if synthesizer != 0 {
        class_methods(
            synthesizer,
            &[
                (
                    "personalVoiceAuthorizationStatus",
                    synthesizer_personal_voice_status as usize,
                ),
                (
                    "requestPersonalVoiceAuthorizationWithCompletionHandler:",
                    synthesizer_request_personal_voice as usize,
                ),
            ],
        );
        methods(
            synthesizer,
            &[
                ("outputChannels", synthesizer_output_channels as usize),
                ("setOutputChannels:", synthesizer_set_output_channels as usize),
                ("mixToTelephonyUplink", synthesizer_mix_uplink as usize),
                ("setMixToTelephonyUplink:", synthesizer_set_mix_uplink as usize),
                ("writeUtterance:toBufferCallback:", synthesizer_write_utterance as usize),
                (
                    "writeUtterance:toBufferCallback:toMarkerCallback:",
                    synthesizer_write_utterance_markers as usize,
                ),
            ],
        );
    }

    let utterance = runtime::class_named("AVSpeechUtterance");
    if utterance != 0 {
        class_methods(
            utterance,
            &[("speechUtteranceWithSSMLRepresentation:", utterance_with_ssml as usize)],
        );
        methods(
            utterance,
            &[
                ("initWithSSMLRepresentation:", utterance_init_ssml as usize),
                (
                    "prefersAssistiveTechnologySettings",
                    utterance_prefers_assistive as usize,
                ),
                (
                    "setPrefersAssistiveTechnologySettings:",
                    utterance_set_prefers_assistive as usize,
                ),
            ],
        );
    }

    let voice = runtime::class_named("AVSpeechSynthesisVoice");
    if voice != 0 {
        methods(
            voice,
            &[
                ("voiceTraits", session_zero_usize as usize),
                ("gender", session_zero_isize as usize),
                ("audioFileSettings", voice_audio_file_settings as usize),
            ],
        );
    }
}

define_property!(marker_mark, marker_set_mark, "mark", isize, 0);
extern "C" fn marker_byte_offset(this: Id, _: Sel) -> usize {
    property_get(this, "byteSampleOffset").unwrap_or(0) as usize
}

extern "C" fn marker_set_byte_offset(this: Id, _: Sel, value: usize) {
    property_set(this, "byteSampleOffset", value as u64);
}
define_property!(marker_bookmark_name, marker_set_bookmark_name, "bookmarkName", copy, 0);
define_property!(marker_phoneme, marker_set_phoneme, "phoneme", copy, 0);
extern "C" fn provider_voice_size(this: Id, _: Sel) -> i64 {
    property_get(this, "voiceSize").unwrap_or(0) as i64
}

extern "C" fn provider_voice_set_size(this: Id, _: Sel, value: i64) {
    property_set(this, "voiceSize", value as u64);
}
define_property!(provider_voice_version, provider_voice_set_version, "version", copy, 0);
define_property!(provider_voice_gender, provider_voice_set_gender, "gender", isize, 0);
define_property!(provider_voice_age, provider_voice_set_age, "age", isize, 0);
define_property!(
    synthesizer_output_channels,
    synthesizer_set_output_channels,
    "outputChannels",
    id,
    0
);
define_property!(
    synthesizer_mix_uplink,
    synthesizer_set_mix_uplink,
    "mixToTelephonyUplink",
    bool,
    false
);
define_property!(
    utterance_prefers_assistive,
    utterance_set_prefers_assistive,
    "prefersAssistiveTechnologySettings",
    bool,
    false
);

extern "C" fn class_return_nothing(_: Class, _: Sel) {}

extern "C" fn session_zero_usize(_: Id, _: Sel) -> usize {
    0
}

extern "C" fn session_zero_isize(_: Id, _: Sel) -> isize {
    0
}

extern "C" fn marker_init_type(this: Id, _: Sel, mark: isize, range: TextRange, byte_offset: usize) -> Id {
    property_set(this, "mark", mark as u64);
    property_set(this, "rangeLocation", range.location as u64);
    property_set(this, "rangeLength", range.length as u64);
    property_set(this, "byteSampleOffset", byte_offset as u64);
    this
}

extern "C" fn marker_init_word(this: Id, selector: Sel, range: TextRange, byte_offset: usize) -> Id {
    marker_init_type(this, selector, MARKER_WORD, range, byte_offset)
}

extern "C" fn marker_init_sentence(this: Id, selector: Sel, range: TextRange, byte_offset: usize) -> Id {
    marker_init_type(this, selector, MARKER_SENTENCE, range, byte_offset)
}

extern "C" fn marker_init_paragraph(this: Id, selector: Sel, range: TextRange, byte_offset: usize) -> Id {
    marker_init_type(this, selector, MARKER_PARAGRAPH, range, byte_offset)
}

extern "C" fn marker_init_phoneme(this: Id, _: Sel, phoneme: Id, byte_offset: usize) -> Id {
    property_set(this, "mark", MARKER_PHONEME as u64);
    property_set_object(this, "phoneme", phoneme);
    property_set(this, "byteSampleOffset", byte_offset as u64);
    this
}

extern "C" fn marker_init_bookmark(this: Id, _: Sel, bookmark: Id, byte_offset: usize) -> Id {
    property_set(this, "mark", MARKER_BOOKMARK as u64);
    property_set_object(this, "bookmarkName", bookmark);
    property_set(this, "byteSampleOffset", byte_offset as u64);
    this
}

extern "C" fn marker_text_range(this: Id, _: Sel) -> TextRange {
    TextRange {
        location: property_get(this, "rangeLocation").unwrap_or(0) as usize,
        length: property_get(this, "rangeLength").unwrap_or(0) as usize,
    }
}

extern "C" fn marker_set_text_range(this: Id, _: Sel, range: TextRange) {
    property_set(this, "rangeLocation", range.location as u64);
    property_set(this, "rangeLength", range.length as u64);
}

extern "C" fn provider_voice_init(
    this: Id,
    _: Sel,
    name: Id,
    identifier: Id,
    primary_languages: Id,
    supported_languages: Id,
) -> Id {
    property_set_object(this, "name", name);
    property_set_object(this, "identifier", identifier);
    let primary = collections::array_from(&collections::array_items(primary_languages));
    property_set_object(this, "primaryLanguages", primary);
    counted::release(primary);
    let supported = collections::array_from(&collections::array_items(supported_languages));
    property_set_object(this, "supportedLanguages", supported);
    counted::release(supported);
    this
}

extern "C" fn provider_voice_name(this: Id, _: Sel) -> Id {
    property_get(this, "name").unwrap_or(0) as Id
}

extern "C" fn provider_voice_identifier(this: Id, _: Sel) -> Id {
    property_get(this, "identifier").unwrap_or(0) as Id
}

extern "C" fn provider_voice_primary_languages(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "primaryLanguages").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn provider_voice_supported_languages(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "supportedLanguages").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn provider_request_init(this: Id, _: Sel, ssml: Id, voice: Id) -> Id {
    property_set_object(this, "ssmlRepresentation", ssml);
    property_set_object(this, "voice", voice);
    this
}

extern "C" fn provider_request_ssml(this: Id, _: Sel) -> Id {
    property_get(this, "ssmlRepresentation").unwrap_or(0) as Id
}

extern "C" fn provider_request_voice(this: Id, _: Sel) -> Id {
    property_get(this, "voice").unwrap_or(0) as Id
}

extern "C" fn provider_unit_voices(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "speechVoices").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn provider_unit_set_voices(this: Id, _: Sel, voices: Id) {
    let stored = collections::array_from(&collections::array_items(voices));
    property_set_object(this, "speechVoices", stored);
    counted::release(stored);
}

extern "C" fn provider_unit_metadata_block(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, "speechSynthesisOutputMetadataBlock")
}

extern "C" fn provider_unit_set_metadata_block(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "speechSynthesisOutputMetadataBlock", block);
}

extern "C" fn provider_unit_synthesize(this: Id, _: Sel, request: Id) {
    property_set_object(this, "currentSpeechRequest", request);
}

extern "C" fn provider_unit_cancel(this: Id, _: Sel) {
    property_set_object(this, "currentSpeechRequest", 0);
}

extern "C" fn synthesizer_personal_voice_status(_: Class, _: Sel) -> usize {
    PERMISSION_DENIED
}

extern "C" fn synthesizer_request_personal_voice(_: Class, _: Sel, handler: usize) {
    done_blocks::tell_words(handler, [PERMISSION_DENIED, 0, 0], Vec::new());
}

extern "C" fn synthesizer_write_utterance(this: Id, selector: Sel, utterance: Id, buffer_callback: usize) {
    synthesizer_write_utterance_markers(this, selector, utterance, buffer_callback, 0);
}

extern "C" fn synthesizer_write_utterance_markers(
    _: Id,
    _: Sel,
    _utterance: Id,
    buffer_callback: usize,
    _marker_callback: usize,
) {
    if buffer_callback == 0 {
        return;
    }
    let format = runtime::send(
        runtime::alloc_instance(runtime::class_named("AVAudioFormat")),
        "initStandardFormatWithSampleRate:channels:",
        &[22_050.0f64.to_bits() as usize, 1],
    );
    let empty_buffer = runtime::send(
        runtime::alloc_instance(runtime::class_named("AVAudioPCMBuffer")),
        "initWithPCMFormat:frameCapacity:",
        &[format, 0],
    );
    counted::release(format);
    done_blocks::tell_words(buffer_callback, [empty_buffer, 0, 0], vec![empty_buffer]);
}

extern "C" fn utterance_with_ssml(class: Class, _: Sel, ssml: Id) -> Id {
    let allocated = runtime::send(class, "alloc", &[]);
    let initialized = runtime::send(allocated, "initWithSSMLRepresentation:", &[ssml]);
    if initialized == 0 {
        0
    } else {
        counted::autorelease(initialized)
    }
}

extern "C" fn utterance_init_ssml(this: Id, _: Sel, ssml: Id) -> Id {
    if ssml == 0 {
        return 0;
    }
    runtime::send(this, "initWithString:", &[ssml])
}

extern "C" fn voice_audio_file_settings(_: Id, _: Sel) -> Id {
    collections::dictionary_from(&[])
}
