//! `NLLanguageRecognizer` Objective-C class implementation for language detection, hints, and constraints.
//!
//! Used by `super::register` and Swift's `NaturalLanguage` predictions overlay. Uses `super::engine`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted, object,
//! type_ids}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, per-recognizer state storage, and class/instance methods.

use super::autoreleased_string;
use super::engine::detect_languages;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{Class, Id, Sel};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

#[derive(Default)]
struct RecognizerState {
    accumulated: String,
    hints: HashMap<String, f64>,
    constraints: Vec<String>,
}

fn recognizer_states() -> &'static Mutex<HashMap<Id, RecognizerState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, RecognizerState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `NLLanguageRecognizer` and its selectors.
pub(super) fn register() {
    let class = define_class("NLLanguageRecognizer", "NSObject", 8);
    class_methods(
        class,
        &[("dominantLanguageForString:", dominant_language_for_string as usize)],
    );
    methods(
        class,
        &[
            ("init", init as usize),
            ("processString:", process_string as usize),
            ("reset", reset as usize),
            ("dominantLanguage", dominant_language as usize),
            ("languageHints", language_hints as usize),
            ("setLanguageHints:", set_language_hints as usize),
            ("languageConstraints", language_constraints as usize),
            ("setLanguageConstraints:", set_language_constraints as usize),
            (
                "languageHypothesesWithMaximum:",
                language_hypotheses_with_maximum as usize,
            ),
        ],
    );
    type_ids::bind_counted_class(class);
}

fn ensure_tracked(this: Id) {
    if !counted::is_tracked(this) {
        counted::track(this, |gone| {
            recognizer_states().lock().unwrap().remove(&gone);
        });
    }
}

extern "C" fn dominant_language_for_string(_: Class, _: Sel, text_object: Id) -> Id {
    if text_object == 0 {
        return 0;
    }
    let ranked = detect_languages(&string::get(text_object), &HashMap::new(), &[]);
    ranked.first().map_or(0, |(code, _)| autoreleased_string(code))
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    ensure_tracked(this);
    recognizer_states()
        .lock()
        .unwrap()
        .insert(this, RecognizerState::default());
    this
}

extern "C" fn process_string(this: Id, _: Sel, text_object: Id) {
    if text_object == 0 {
        return;
    }
    ensure_tracked(this);
    let chunk = string::get(text_object);
    let mut states = recognizer_states().lock().unwrap();
    let entry = states.entry(this).or_default();
    if !entry.accumulated.is_empty() && !chunk.is_empty() {
        entry.accumulated.push(' ');
    }
    entry.accumulated.push_str(&chunk);
}

extern "C" fn reset(this: Id, _: Sel) {
    if let Some(entry) = recognizer_states().lock().unwrap().get_mut(&this) {
        entry.accumulated.clear();
    }
}

extern "C" fn dominant_language(this: Id, _: Sel) -> Id {
    let ranked = {
        let states = recognizer_states().lock().unwrap();
        let Some(state) = states.get(&this) else {
            return 0;
        };
        detect_languages(&state.accumulated, &state.hints, &state.constraints)
    };
    ranked.first().map_or(0, |(code, _)| autoreleased_string(code))
}

extern "C" fn language_hints(this: Id, _: Sel) -> Id {
    let hints = recognizer_states()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.hints.clone())
        .unwrap_or_default();
    let pairs: Vec<(Id, Id)> = hints
        .into_iter()
        .map(|(language, weight)| {
            (
                autoreleased_string(&language),
                counted::autorelease(collections::number_float(weight)),
            )
        })
        .collect();
    counted::autorelease(collections::dictionary_from(&pairs))
}

extern "C" fn set_language_hints(this: Id, _: Sel, dictionary: Id) {
    ensure_tracked(this);
    let mut parsed = HashMap::new();
    if dictionary != 0 && collections::is_dictionary(dictionary) {
        for (key, value) in collections::dictionary_pairs(dictionary) {
            let language = string::get(key);
            let weight = if collections::is_number(value) {
                collections::number_as_f64(value)
            } else {
                0.0
            };
            if !language.is_empty() && weight.is_finite() {
                parsed.insert(language, weight);
            }
        }
    }
    recognizer_states().lock().unwrap().entry(this).or_default().hints = parsed;
}

extern "C" fn language_constraints(this: Id, _: Sel) -> Id {
    let constraints = recognizer_states()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.constraints.clone())
        .unwrap_or_default();
    let items: Vec<Id> = constraints.iter().map(|code| autoreleased_string(code)).collect();
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn set_language_constraints(this: Id, _: Sel, array: Id) {
    ensure_tracked(this);
    let list: Vec<String> = if array == 0 {
        Vec::new()
    } else {
        collections::array_items(array).into_iter().map(string::get).collect()
    };
    recognizer_states().lock().unwrap().entry(this).or_default().constraints = list;
}

extern "C" fn language_hypotheses_with_maximum(this: Id, _: Sel, maximum: usize) -> Id {
    if maximum == 0 {
        return counted::autorelease(collections::dictionary_from(&[]));
    }
    let ranked = {
        let states = recognizer_states().lock().unwrap();
        let Some(state) = states.get(&this) else {
            return counted::autorelease(collections::dictionary_from(&[]));
        };
        detect_languages(&state.accumulated, &state.hints, &state.constraints)
    };
    let pairs: Vec<(Id, Id)> = ranked
        .into_iter()
        .take(maximum)
        .map(|(language, score)| {
            (
                autoreleased_string(&language),
                counted::autorelease(collections::number_float(score)),
            )
        })
        .collect();
    counted::autorelease(collections::dictionary_from(&pairs))
}
