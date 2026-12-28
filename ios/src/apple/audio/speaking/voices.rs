//! `AVSpeechSynthesisVoice`: the voices the phone has, as an iPhone names and describes its own.
//!
//! Used by `super`. Uses `super` for the phone, `services::phone_services` for its list of voices,
//! `shared::described` for the class and `NSLocale` for the game's language.
//!
//! Only voices that are installed and speak without a network are listed. Where the phone lists none,
//! a voice asked for by one of an iPhone's languages is made with that language alone.
//!
//! Main parts, in order: what a voice is, `register`, the list, finding by language, and the methods.

use std::sync::Mutex;

use crate::apple::core_data::{collections, string};
use crate::apple::services::phone_services;
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// What our voices' identifiers start with; Android's own name follows.
const IDENTIFIER_START: &str = "android.voice.";
/// The languages an iPhone has voices for; of one language the first is the usual one.
const IPHONE_LANGUAGES: [&str; 45] = [
    "ar-001", "bg-BG", "ca-ES", "cs-CZ", "da-DK", "de-DE", "el-GR", "en-US", "en-AU", "en-GB", "en-IE", "en-IN",
    "en-ZA", "es-ES", "es-MX", "fi-FI", "fr-FR", "fr-CA", "he-IL", "hi-IN", "hr-HR", "hu-HU", "id-ID", "it-IT",
    "ja-JP", "ko-KR", "ms-MY", "nb-NO", "nl-NL", "nl-BE", "pl-PL", "pt-BR", "pt-PT", "ro-RO", "ru-RU", "sk-SK",
    "sl-SI", "sv-SE", "ta-IN", "th-TH", "tr-TR", "uk-UA", "vi-VN", "zh-CN", "zh-TW",
];

/// One voice of the phone.
#[derive(Clone)]
struct Voice {
    name: String,
    language: String,
    /// `AVSpeechSynthesisVoiceQuality`: 1 default, 2 enhanced.
    quality: u64,
    /// `AVSpeechSynthesisVoiceGender`: 0 unspecified, 1 male, 2 female.
    gender: u64,
    /// The one the phone speaks this language with when nobody chooses.
    is_usual: bool,
}

/// The phone's voices once it listed any, and the objects made for them.
static LIST: Mutex<Vec<Voice>> = Mutex::new(Vec::new());
static OBJECTS: Mutex<Vec<(String, Id)>> = Mutex::new(Vec::new());

pub(super) fn register() {
    describe(&[Described {
        name: "AVSpeechSynthesisVoice",
        properties: &[
            ("language", Kind::Copied),
            ("identifier", Kind::Copied),
            ("name", Kind::Copied),
            ("quality", Kind::Whole(1)),
            ("gender", Kind::Whole(0)),
        ],
        ..BARE
    }]);
    let class = runtime::class_named("AVSpeechSynthesisVoice");
    methods(
        class,
        &[
            ("audioFileSettings", audio_file_settings as usize),
            ("description", description as usize),
        ],
    );
    class_methods(
        class,
        &[
            ("speechVoices", speech_voices as usize),
            ("voiceWithLanguage:", voice_with_language as usize),
            ("voiceWithIdentifier:", voice_with_identifier as usize),
            ("currentLanguageCode", current_language_code as usize),
        ],
    );
}

/// The language the game speaks, as "en-US".
pub(super) fn current_language() -> String {
    let locale = runtime::class_named("NSLocale");
    let preferred = runtime::send(locale, "preferredLanguages", &[]);
    let first = collections::array_items(preferred).first().copied();
    let mut language = first.map(string::get).unwrap_or_default().replace('_', "-");
    if language.is_empty() {
        language = "en-US".to_string();
    }
    // A language without a country takes the country the phone is set to.
    if !language.contains('-') {
        let current = runtime::send(locale, "currentLocale", &[]);
        let region = runtime::send(current, "objectForKey:", &[string::hand_out("kCFLocaleCountryCodeKey")]);
        if region != 0 {
            language = format!("{language}-{}", string::get(region));
        }
    }
    language
}

fn list() -> Vec<Voice> {
    let known = LIST.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    if !known.is_empty() {
        return known;
    }
    if !super::has_phone() {
        return Vec::new();
    }
    // Lines of name, language, quality, gender and whether it is the usual one, between tabs.
    let told = phone_services::ask_now(super::SERVICE, "voices", &[]).unwrap_or_default();
    let mut voices: Vec<Voice> = told
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            Some(Voice {
                name: fields.next().filter(|name| !name.is_empty())?.to_string(),
                language: fields.next()?.to_string(),
                quality: fields.next()?.parse().unwrap_or(1),
                gender: fields.next()?.parse().unwrap_or(0),
                is_usual: fields.next()? == "1",
            })
        })
        .collect();
    voices.sort_by(|first, second| (&first.language, &first.name).cmp(&(&second.language, &second.name)));
    *LIST.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = voices.clone();
    voices
}

/// The one object of a voice, which lives as long as the program.
fn object_of(voice: &Voice) -> Id {
    let mut objects = OBJECTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(&(_, object)) = objects.iter().find(|(name, _)| *name == voice.name) {
        return object;
    }
    drop(objects);
    let object = runtime::alloc_instance(runtime::class_named("AVSpeechSynthesisVoice"));
    let identifier = format!("{IDENTIFIER_START}{}", voice.name);
    for (key, value) in [
        ("language", &voice.language),
        ("identifier", &identifier),
        ("name", &voice.name),
    ] {
        let text = string::make(value);
        property_set_object(object, key, text);
        counted::release(text);
    }
    property_set(object, "quality", voice.quality);
    property_set(object, "gender", voice.gender);
    objects = OBJECTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    objects.push((voice.name.clone(), object));
    object
}

/// The best voice for a language such as "en-US", or "en" for any country.
fn best_for<'list>(voices: &'list [Voice], language: &str) -> Option<&'list Voice> {
    let wanted = language.replace('_', "-").to_ascii_lowercase();
    if wanted.is_empty() {
        return None;
    }
    let current = current_language().to_ascii_lowercase();
    voices
        .iter()
        .filter(|voice| {
            let spoken = voice.language.to_ascii_lowercase();
            spoken == wanted || (!wanted.contains('-') && spoken.split('-').next() == Some(wanted.as_str()))
        })
        // The game's own country first, then the phone's usual voice, then the finer one.
        .max_by_key(|voice| {
            let is_current = voice.language.to_ascii_lowercase() == current;
            (is_current, voice.is_usual, voice.quality)
        })
}

/// What the phone calls the voice an utterance asks for, and its language; empty without a choice.
pub(super) fn chosen(voice: Id) -> (String, String) {
    let text = |key: &'static str| match property_get(voice, key).unwrap_or(0) as Id {
        0 => String::new(),
        value => string::get(value),
    };
    if voice == 0 {
        return (String::new(), current_language());
    }
    let identifier = text("identifier");
    let name = identifier.strip_prefix(IDENTIFIER_START).unwrap_or_default();
    (name.to_string(), text("language"))
}

extern "C" fn speech_voices(_: Class, _: Sel) -> Id {
    let objects: Vec<Id> = list().iter().map(object_of).collect();
    collections::array_autoreleased(&objects)
}

/// The iPhone language that serves "en-US", "EN_us" or "en"; `None` for one it has no voice for.
fn iphone_language(wanted: &str) -> Option<&'static str> {
    let wanted = wanted.replace('_', "-").to_ascii_lowercase();
    if wanted.is_empty() {
        return None;
    }
    let of_it = |language: &&str| {
        let language = language.to_ascii_lowercase();
        language == wanted || (!wanted.contains('-') && language.split('-').next() == Some(wanted.as_str()))
    };
    let current = current_language();
    let here = IPHONE_LANGUAGES
        .iter()
        .find(|language| of_it(language) && language.eq_ignore_ascii_case(&current));
    here.or_else(|| IPHONE_LANGUAGES.iter().find(|language| of_it(language)))
        .copied()
}

/// The voice for a language, or for the game's own with `None`; 0 where there is none.
fn voice_for(language: Option<String>) -> Id {
    let voices = list();
    let wanted = language.unwrap_or_else(current_language);
    if !voices.is_empty() {
        return best_for(&voices, &wanted).map_or(0, object_of);
    }
    let Some(language) = iphone_language(&wanted) else {
        return 0;
    };
    let voice = runtime::alloc_instance(runtime::class_named("AVSpeechSynthesisVoice"));
    let text = string::make(language);
    property_set_object(voice, "language", text);
    counted::release(text);
    counted::autorelease(voice)
}

extern "C" fn voice_with_language(_: Class, _: Sel, language: Id) -> Id {
    voice_for((language != 0).then(|| string::get(language)))
}

/// As on an iPhone, an identifier nobody has gives the voice of the game's language.
extern "C" fn voice_with_identifier(_: Class, _: Sel, identifier: Id) -> Id {
    if identifier == 0 {
        return 0;
    }
    let identifier = string::get(identifier);
    let named = identifier
        .strip_prefix(IDENTIFIER_START)
        .and_then(|name| list().iter().find(|voice| voice.name == name).map(object_of));
    named.unwrap_or_else(|| voice_for(None))
}

/// What an iPhone's voices hand out: one channel of floats at 22050 frames a second.
extern "C" fn audio_file_settings(_: Id, _: Sel) -> Id {
    let numbers = [
        ("AVFormatIDKey", i64::from(u32::from_be_bytes(*b"lpcm"))),
        ("AVLinearPCMBitDepthKey", 32),
        ("AVLinearPCMIsBigEndianKey", 0),
        ("AVLinearPCMIsFloatKey", 1),
        ("AVLinearPCMIsNonInterleaved", 1),
        ("AVNumberOfChannelsKey", 1),
        ("AVSampleRateKey", 22_050),
    ];
    let pairs: Vec<(Id, Id)> = numbers
        .iter()
        .map(|&(key, number)| {
            (
                string::hand_out(key),
                counted::autorelease(collections::number_int(number)),
            )
        })
        .collect();
    counted::autorelease(collections::dictionary_from(&pairs))
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let text = |key: &'static str| match property_get(this, key).unwrap_or(0) as Id {
        0 => String::new(),
        value => string::get(value),
    };
    let quality = match property_get(this, "quality") {
        Some(2) => "Enhanced",
        Some(3) => "Premium",
        _ => "Default",
    };
    let told = format!(
        "[AVSpeechSynthesisVoice {this:#x}] Language: {}, Name: {}, Quality: {quality} [{}]",
        text("language"),
        text("name"),
        text("identifier")
    );
    counted::autorelease(string::make(&told))
}

extern "C" fn current_language_code(_: Class, _: Sel) -> Id {
    counted::autorelease(string::make(&current_language()))
}
