//! `NSLinguisticTagger` Foundation class backed by the Natural Language tokenization and tagging engine.
//!
//! Used by `super::register`. Uses `super::engine`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, object, type_ids}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, per-instance state, class convenience methods, and instance
//! tagging and enumeration methods.

use super::engine::{
    detect_languages, detect_script, should_omit, tag_for_token, token_range_at, token_range_for, tokenize,
    utf16_length, UNIT_SENTENCE, UNIT_WORD,
};
use super::{autoreleased_string, block_invoke_pointer, TextRange};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

#[derive(Default)]
struct LinguisticState {
    schemes: Vec<String>,
    text_object: Id,
    text: String,
    orthographies: Vec<(TextRange, Id)>,
}

fn linguistic_states() -> &'static Mutex<HashMap<Id, LinguisticState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, LinguisticState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `NSLinguisticTagger` class and instance selectors.
pub(super) fn register() {
    let class = define_class("NSLinguisticTagger", "NSObject", 8);
    class_methods(
        class,
        &[
            ("availableTagSchemesForUnit:language:", available_for_unit as usize),
            ("availableTagSchemesForLanguage:", available_for_language as usize),
            ("dominantLanguageForString:", dominant_language_for_string as usize),
            (
                "tagForString:atIndex:unit:scheme:orthography:tokenRange:",
                class_tag_for_string as usize,
            ),
            (
                "tagsForString:range:unit:scheme:options:orthography:tokenRanges:",
                class_tags_for_string as usize,
            ),
            (
                "enumerateTagsForString:range:unit:scheme:options:orthography:usingBlock:",
                class_enumerate_tags as usize,
            ),
        ],
    );
    methods(
        class,
        &[
            ("initWithTagSchemes:options:", init_with_schemes as usize),
            ("tagSchemes", tag_schemes as usize),
            ("string", get_string as usize),
            ("setString:", set_string as usize),
            ("dominantLanguage", dominant_language as usize),
            ("orthographyAtIndex:effectiveRange:", orthography_at_index as usize),
            ("setOrthography:range:", set_orthography_range as usize),
            ("sentenceRangeForRange:", sentence_range_for_range as usize),
            ("tokenRangeAtIndex:unit:", token_range_at_index as usize),
            ("tagAtIndex:unit:scheme:tokenRange:", tag_at_index_unit as usize),
            (
                "tagAtIndex:scheme:tokenRange:sentenceRange:",
                tag_at_index_sentence as usize,
            ),
            (
                "tagsInRange:unit:scheme:options:tokenRanges:",
                tags_in_range_unit as usize,
            ),
            (
                "tagsInRange:scheme:options:orthography:tokenRanges:",
                tags_in_range_legacy as usize,
            ),
            (
                "enumerateTagsInRange:unit:scheme:options:usingBlock:",
                enumerate_tags_unit as usize,
            ),
            (
                "enumerateTagsInRange:scheme:options:usingBlock:",
                enumerate_tags_legacy as usize,
            ),
            (
                "possibleTagsAtIndex:scheme:tokenRange:sentenceRange:scores:",
                possible_tags as usize,
            ),
        ],
    );
    type_ids::bind_counted_class(class);
}

fn ensure_tracked(this: Id) {
    if !counted::is_tracked(this) {
        counted::track(this, |gone| {
            if let Some(state) = linguistic_states().lock().unwrap().remove(&gone) {
                if state.text_object != 0 {
                    counted::release(state.text_object);
                }
                for (_, orthography) in state.orthographies {
                    counted::release(orthography);
                }
            }
        });
    }
}

fn default_orthography(text: &str) -> Id {
    let script = detect_script(text);
    let language = detect_languages(text, &HashMap::new(), &[])
        .into_iter()
        .next()
        .map_or_else(|| "und".to_string(), |(code, _)| code);
    let languages = counted::autorelease(collections::array_from(&[autoreleased_string(&language)]));
    let map = counted::autorelease(collections::dictionary_from(&[(
        autoreleased_string(script),
        languages,
    )]));
    runtime::send(
        runtime::class_named("NSOrthography"),
        "orthographyWithDominantScript:languageMap:",
        &[autoreleased_string(script), map],
    )
}

extern "C" fn available_for_unit(_: Class, _: Sel, unit: isize, language: Id) -> Id {
    let code = if language == 0 {
        String::new()
    } else {
        string::get(language).to_lowercase()
    };
    let base = code.split(['-', '_']).next().unwrap_or("");
    let names: Vec<&'static str> = if unit == UNIT_WORD {
        let mut list = vec!["TokenType", "Language", "Script"];
        if matches!(base, "en" | "fr" | "de" | "es" | "it" | "pt" | "ru" | "tr") {
            list.extend_from_slice(&["LexicalClass", "NameType", "NameTypeOrLexicalClass", "Lemma"]);
        }
        list
    } else if unit == UNIT_SENTENCE {
        vec!["TokenType", "Language", "Script"]
    } else {
        vec!["Language", "Script"]
    };
    let items: Vec<Id> = names.into_iter().map(autoreleased_string).collect();
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn available_for_language(class: Class, selector: Sel, language: Id) -> Id {
    available_for_unit(class, selector, UNIT_WORD, language)
}

extern "C" fn dominant_language_for_string(_: Class, _: Sel, text_object: Id) -> Id {
    if text_object == 0 {
        return 0;
    }
    let ranked = detect_languages(&string::get(text_object), &HashMap::new(), &[]);
    ranked.first().map_or(0, |(code, _)| autoreleased_string(code))
}

extern "C" fn class_tag_for_string(
    _: Class,
    _: Sel,
    text_object: Id,
    index: usize,
    unit: isize,
    scheme_object: Id,
    _orthography: Id,
    range_out: *mut TextRange,
) -> Id {
    if text_object == 0 || scheme_object == 0 {
        if !range_out.is_null() {
            unsafe { *range_out = TextRange::not_found() };
        }
        return 0;
    }
    let text = string::get(text_object);
    let scheme = string::get(scheme_object);
    for token in tokenize(&text, unit) {
        if index >= token.range.location && index < token.range.end() {
            if !range_out.is_null() {
                unsafe { *range_out = token.range };
            }
            return tag_for_token(&token, &scheme, None).map_or(0, |tag| autoreleased_string(&tag));
        }
    }
    if !range_out.is_null() {
        unsafe { *range_out = TextRange::not_found() };
    }
    0
}

#[allow(clippy::too_many_arguments)]
extern "C" fn class_tags_for_string(
    _: Class,
    _: Sel,
    text_object: Id,
    query: TextRange,
    unit: isize,
    scheme_object: Id,
    options: usize,
    _orthography: Id,
    ranges_out: *mut Id,
) -> Id {
    if text_object == 0 || scheme_object == 0 {
        return counted::autorelease(collections::array_from(&[]));
    }
    collect_tags(
        &string::get(text_object),
        query,
        unit,
        &string::get(scheme_object),
        options,
        ranges_out,
    )
}

#[allow(clippy::too_many_arguments)]
extern "C" fn class_enumerate_tags(
    _: Class,
    _: Sel,
    text_object: Id,
    query: TextRange,
    unit: isize,
    scheme_object: Id,
    options: usize,
    _orthography: Id,
    block: usize,
) {
    if text_object == 0 || scheme_object == 0 {
        return;
    }
    run_unit_enumeration(
        &string::get(text_object),
        query,
        unit,
        &string::get(scheme_object),
        options,
        block,
    );
}

fn collect_tags(text: &str, query: TextRange, unit: isize, scheme: &str, options: usize, ranges_out: *mut Id) -> Id {
    let value_class = runtime::class_named("NSValue");
    let query_end = query.end();
    let mut tags = Vec::new();
    let mut ranges = Vec::new();
    for token in tokenize(text, unit) {
        if token.range.end() <= query.location || token.range.location >= query_end || should_omit(&token, options) {
            continue;
        }
        let tag = tag_for_token(&token, scheme, None)
            .map_or_else(|| autoreleased_string("Other"), |value| autoreleased_string(&value));
        tags.push(tag);
        if !ranges_out.is_null() {
            ranges.push(runtime::send(
                value_class,
                "valueWithRange:",
                &[token.range.location, token.range.length],
            ));
        }
    }
    if !ranges_out.is_null() {
        unsafe { *ranges_out = counted::autorelease(collections::array_from(&ranges)) };
    }
    counted::autorelease(collections::array_from(&tags))
}

fn run_unit_enumeration(text: &str, query: TextRange, unit: isize, scheme: &str, options: usize, block: usize) {
    let invoke = unsafe { block_invoke_pointer(block) };
    if invoke == 0 {
        return;
    }
    let callback: extern "C" fn(usize, Id, TextRange, *mut u8) = unsafe { std::mem::transmute(invoke) };
    let query_end = query.end();
    let mut stop = 0u8;
    for token in tokenize(text, unit) {
        if token.range.end() <= query.location || token.range.location >= query_end || should_omit(&token, options) {
            continue;
        }
        let tag = tag_for_token(&token, scheme, None).map_or(0, |value| autoreleased_string(&value));
        callback(block, tag, token.range, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn init_with_schemes(this: Id, _: Sel, schemes: Id, _options: usize) -> Id {
    ensure_tracked(this);
    let list: Vec<String> = if schemes == 0 {
        Vec::new()
    } else {
        collections::array_items(schemes).into_iter().map(string::get).collect()
    };
    linguistic_states().lock().unwrap().entry(this).or_default().schemes = list;
    this
}

extern "C" fn tag_schemes(this: Id, _: Sel) -> Id {
    let names = linguistic_states()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.schemes.clone())
        .unwrap_or_default();
    let items: Vec<Id> = names.iter().map(|name| autoreleased_string(name)).collect();
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn get_string(this: Id, _: Sel) -> Id {
    linguistic_states()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |state| state.text_object)
}

extern "C" fn set_string(this: Id, _: Sel, value: Id) {
    ensure_tracked(this);
    let text = if value == 0 { String::new() } else { string::get(value) };
    if value != 0 {
        counted::retain(value);
    }
    let old = {
        let mut states = linguistic_states().lock().unwrap();
        let entry = states.entry(this).or_default();
        entry.text = text;
        std::mem::replace(&mut entry.text_object, value)
    };
    if old != 0 {
        counted::release(old);
    }
}

extern "C" fn dominant_language(this: Id, _: Sel) -> Id {
    let text = linguistic_states()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.text.clone())
        .unwrap_or_default();
    let ranked = detect_languages(&text, &HashMap::new(), &[]);
    ranked.first().map_or(0, |(code, _)| autoreleased_string(code))
}

extern "C" fn orthography_at_index(this: Id, _: Sel, index: usize, effective_range: *mut TextRange) -> Id {
    let (text, found) = {
        let states = linguistic_states().lock().unwrap();
        let Some(state) = states.get(&this) else {
            return 0;
        };
        let found = state
            .orthographies
            .iter()
            .rev()
            .find(|(range, _)| index >= range.location && index < range.end())
            .copied();
        (state.text.clone(), found)
    };
    if let Some((range, orthography)) = found {
        if !effective_range.is_null() {
            unsafe { *effective_range = range };
        }
        return orthography;
    }
    if !effective_range.is_null() {
        unsafe {
            *effective_range = TextRange {
                location: 0,
                length: utf16_length(&text),
            };
        }
    }
    default_orthography(&text)
}

extern "C" fn set_orthography_range(this: Id, _: Sel, orthography: Id, range: TextRange) {
    ensure_tracked(this);
    if orthography == 0 {
        return;
    }
    counted::retain(orthography);
    linguistic_states()
        .lock()
        .unwrap()
        .entry(this)
        .or_default()
        .orthographies
        .push((range, orthography));
}

extern "C" fn sentence_range_for_range(this: Id, _: Sel, query: TextRange) -> TextRange {
    let text = linguistic_states()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.text.clone())
        .unwrap_or_default();
    token_range_for(&text, UNIT_SENTENCE, query)
}

extern "C" fn token_range_at_index(this: Id, _: Sel, index: usize, unit: isize) -> TextRange {
    let text = linguistic_states()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.text.clone())
        .unwrap_or_default();
    token_range_at(&text, unit, index)
}

extern "C" fn tag_at_index_unit(
    this: Id,
    _: Sel,
    index: usize,
    unit: isize,
    scheme_object: Id,
    range_out: *mut TextRange,
) -> Id {
    let text = linguistic_states()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.text.clone())
        .unwrap_or_default();
    let scheme = if scheme_object == 0 {
        String::new()
    } else {
        string::get(scheme_object)
    };
    for token in tokenize(&text, unit) {
        if index >= token.range.location && index < token.range.end() {
            if !range_out.is_null() {
                unsafe { *range_out = token.range };
            }
            return tag_for_token(&token, &scheme, None).map_or(0, |tag| autoreleased_string(&tag));
        }
    }
    if !range_out.is_null() {
        unsafe { *range_out = TextRange::not_found() };
    }
    0
}

extern "C" fn tag_at_index_sentence(
    this: Id,
    selector: Sel,
    index: usize,
    scheme_object: Id,
    token_out: *mut TextRange,
    sentence_out: *mut TextRange,
) -> Id {
    if !sentence_out.is_null() {
        let text = linguistic_states()
            .lock()
            .unwrap()
            .get(&this)
            .map(|state| state.text.clone())
            .unwrap_or_default();
        unsafe { *sentence_out = token_range_at(&text, UNIT_SENTENCE, index) };
    }
    tag_at_index_unit(this, selector, index, UNIT_WORD, scheme_object, token_out)
}

extern "C" fn tags_in_range_unit(
    this: Id,
    _: Sel,
    query: TextRange,
    unit: isize,
    scheme_object: Id,
    options: usize,
    ranges_out: *mut Id,
) -> Id {
    let text = linguistic_states()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.text.clone())
        .unwrap_or_default();
    let scheme = if scheme_object == 0 {
        String::new()
    } else {
        string::get(scheme_object)
    };
    collect_tags(&text, query, unit, &scheme, options, ranges_out)
}

extern "C" fn tags_in_range_legacy(
    this: Id,
    selector: Sel,
    query: TextRange,
    scheme_object: Id,
    options: usize,
    _orthography: Id,
    ranges_out: *mut Id,
) -> Id {
    tags_in_range_unit(this, selector, query, UNIT_WORD, scheme_object, options, ranges_out)
}

extern "C" fn enumerate_tags_unit(
    this: Id,
    _: Sel,
    query: TextRange,
    unit: isize,
    scheme_object: Id,
    options: usize,
    block: usize,
) {
    let text = linguistic_states()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.text.clone())
        .unwrap_or_default();
    let scheme = if scheme_object == 0 {
        String::new()
    } else {
        string::get(scheme_object)
    };
    run_unit_enumeration(&text, query, unit, &scheme, options, block);
}

extern "C" fn enumerate_tags_legacy(
    this: Id,
    _: Sel,
    query: TextRange,
    scheme_object: Id,
    options: usize,
    block: usize,
) {
    let invoke = unsafe { block_invoke_pointer(block) };
    if invoke == 0 {
        return;
    }
    let text = linguistic_states()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.text.clone())
        .unwrap_or_default();
    let scheme = if scheme_object == 0 {
        String::new()
    } else {
        string::get(scheme_object)
    };
    let callback: extern "C" fn(usize, Id, TextRange, TextRange, *mut u8) = unsafe { std::mem::transmute(invoke) };
    let query_end = query.end();
    let mut stop = 0u8;
    for token in tokenize(&text, UNIT_WORD) {
        if token.range.end() <= query.location || token.range.location >= query_end || should_omit(&token, options) {
            continue;
        }
        let sentence = token_range_at(&text, UNIT_SENTENCE, token.range.location);
        let tag = tag_for_token(&token, &scheme, None).map_or(0, |value| autoreleased_string(&value));
        callback(block, tag, token.range, sentence, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn possible_tags(
    this: Id,
    selector: Sel,
    index: usize,
    scheme: Id,
    token_out: *mut TextRange,
    sentence_out: *mut TextRange,
    scores_out: *mut Id,
) -> Id {
    let tag = tag_at_index_sentence(this, selector, index, scheme, token_out, sentence_out);
    if tag == 0 {
        return counted::autorelease(collections::array_from(&[]));
    }
    if !scores_out.is_null() {
        let score = counted::autorelease(collections::number_float(1.0));
        unsafe { *scores_out = counted::autorelease(collections::array_from(&[score])) };
    }
    counted::autorelease(collections::array_from(&[tag]))
}
