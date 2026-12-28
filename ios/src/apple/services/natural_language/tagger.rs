//! `NLTagger` Objective-C class implementation for token ranges, tags, hypotheses, and overrides.
//!
//! Used by `super::register` and Swift's `NaturalLanguage` tagger overlay. Uses `super::engine`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted, object,
//! type_ids}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, per-tagger state storage, tagger lifecycle and language/orthography
//! overrides, and range/tag/hypothesis/enumeration methods.

use super::engine::{
    detect_languages, should_omit, tag_for_token, tagger_token_range_at, tagger_token_range_for, tokenize_for_tagger,
    TextToken, OPTION_JOIN_NAMES,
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
struct TaggerState {
    schemes: Vec<String>,
    text_object: Id,
    text: String,
    language_overrides: Vec<(TextRange, String)>,
    orthography_overrides: Vec<(TextRange, Id)>,
    models: HashMap<String, Vec<Id>>,
    gazetteers: HashMap<String, Vec<Id>>,
}

fn tagger_states() -> &'static Mutex<HashMap<Id, TaggerState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, TaggerState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `NLTagger` and all of its class and instance selectors.
pub(super) fn register() {
    let class = define_class("NLTagger", "NSObject", 8);
    class_methods(
        class,
        &[
            ("availableTagSchemesForUnit:language:", available_schemes as usize),
            ("dominantLanguageForString:", dominant_language_for_string as usize),
            (
                "requestAssetsForLanguage:tagScheme:completionHandler:",
                request_assets as usize,
            ),
        ],
    );
    methods(
        class,
        &[
            ("initWithTagSchemes:", init_with_schemes as usize),
            ("tagSchemes", tag_schemes as usize),
            ("string", get_string as usize),
            ("setString:", set_string as usize),
            ("dominantLanguage", dominant_language as usize),
            ("tokenRangeAtIndex:unit:", token_range_at_index as usize),
            ("tokenRangeForRange:unit:", token_range_for_range as usize),
            ("tagAtIndex:unit:scheme:tokenRange:", tag_at_index as usize),
            (
                "tagHypothesesAtIndex:unit:scheme:maximumCount:tokenRange:",
                tag_hypotheses_at_index as usize,
            ),
            ("tagsInRange:unit:scheme:options:tokenRanges:", tags_in_range as usize),
            (
                "enumerateTagsInRange:unit:scheme:options:usingBlock:",
                enumerate_tags as usize,
            ),
            ("setLanguage:range:", set_language_range as usize),
            ("setOrthography:range:", set_orthography_range as usize),
            ("setModels:forTagScheme:", set_models as usize),
            ("modelsForTagScheme:", get_models as usize),
            ("setGazetteers:forTagScheme:", set_gazetteers as usize),
            ("gazetteersForTagScheme:", get_gazetteers as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

fn ensure_tracked(this: Id) {
    if !counted::is_tracked(this) {
        counted::track(this, |gone| {
            let removed = tagger_states().lock().unwrap().remove(&gone);
            if let Some(state) = removed {
                if state.text_object != 0 {
                    counted::release(state.text_object);
                }
                for (_, orthography) in state.orthography_overrides {
                    counted::release(orthography);
                }
                for list in state.models.into_values() {
                    for item in list {
                        counted::release(item);
                    }
                }
                for list in state.gazetteers.into_values() {
                    for item in list {
                        counted::release(item);
                    }
                }
            }
        });
    }
}

fn language_override_for(overrides: &[(TextRange, String)], location: usize) -> Option<&str> {
    overrides.iter().rev().find_map(|(range, language)| {
        (location >= range.location && location < range.end()).then_some(language.as_str())
    })
}

fn apply_custom_gazetteers(gazetteers: &[Id], token: &str) -> Option<String> {
    for &gazetteer in gazetteers {
        let label = runtime::send(gazetteer, "labelForString:", &[autoreleased_string(token)]);
        if label != 0 {
            return Some(string::get(label));
        }
    }
    None
}

fn apply_custom_models(models: &[Id], token: &str) -> Option<String> {
    for &model in models {
        let label = runtime::send(model, "predictedLabelForString:", &[autoreleased_string(token)]);
        if label != 0 {
            return Some(string::get(label));
        }
    }
    None
}

fn resolve_tag(
    token: &TextToken,
    scheme: &str,
    overrides: &[(TextRange, String)],
    gazetteers: &[Id],
    models: &[Id],
) -> Option<String> {
    if let Some(label) = apply_custom_gazetteers(gazetteers, &token.text) {
        return Some(label);
    }
    if let Some(label) = apply_custom_models(models, &token.text) {
        return Some(label);
    }
    let language = language_override_for(overrides, token.range.location);
    tag_for_token(token, scheme, language)
}

const AVAILABLE_WORD_SCHEMES: &[&str] = &["Language", "Script", "TokenType"];
const AVAILABLE_OTHER_SCHEMES: &[&str] = &["Language", "Script"];

struct TaggerSnapshot {
    text: String,
    overrides: Vec<(TextRange, String)>,
    gazetteers: Vec<Id>,
    models: Vec<Id>,
}

impl Drop for TaggerSnapshot {
    fn drop(&mut self) {
        for &item in &self.gazetteers {
            counted::release(item);
        }
        for &item in &self.models {
            counted::release(item);
        }
    }
}

fn snapshot_tagger(this: Id, scheme: &str) -> Option<TaggerSnapshot> {
    let states = tagger_states().lock().unwrap();
    let state = states.get(&this)?;
    let gazetteers = state.gazetteers.get(scheme).cloned().unwrap_or_default();
    let models = state.models.get(scheme).cloned().unwrap_or_default();
    for &item in &gazetteers {
        counted::retain(item);
    }
    for &item in &models {
        counted::retain(item);
    }
    Some(TaggerSnapshot {
        text: state.text.clone(),
        overrides: state.language_overrides.clone(),
        gazetteers,
        models,
    })
}

fn available_scheme_names(unit: isize) -> &'static [&'static str] {
    if unit == 0 {
        AVAILABLE_WORD_SCHEMES
    } else {
        AVAILABLE_OTHER_SCHEMES
    }
}

extern "C" fn available_schemes(_: Class, _: Sel, unit: isize, _language: Id) -> Id {
    let items: Vec<Id> = available_scheme_names(unit)
        .iter()
        .copied()
        .map(autoreleased_string)
        .collect();
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn dominant_language_for_string(_: Class, _: Sel, text_object: Id) -> Id {
    if text_object == 0 {
        return 0;
    }
    let ranked = detect_languages(&string::get(text_object), &HashMap::new(), &[]);
    ranked.first().map_or(0, |(code, _)| autoreleased_string(code))
}

extern "C" fn request_assets(_: Class, _: Sel, _language: Id, scheme_object: Id, block: usize) {
    let invoke = unsafe { block_invoke_pointer(block) };
    if invoke != 0 {
        let scheme = if scheme_object == 0 {
            String::new()
        } else {
            string::get(scheme_object)
        };
        // 0 = NLTaggerAssetsResultAvailable, 1 = NLTaggerAssetsResultNotAvailable.
        let result = if AVAILABLE_WORD_SCHEMES.contains(&scheme.as_str()) {
            0isize
        } else {
            1isize
        };
        let callback: extern "C" fn(usize, isize, Id) = unsafe { std::mem::transmute(invoke) };
        callback(block, result, 0);
    }
}

extern "C" fn init_with_schemes(this: Id, _: Sel, schemes: Id) -> Id {
    ensure_tracked(this);
    let list: Vec<String> = if schemes == 0 {
        Vec::new()
    } else {
        collections::array_items(schemes).into_iter().map(string::get).collect()
    };
    let mut states = tagger_states().lock().unwrap();
    states.entry(this).or_default().schemes = list;
    this
}

extern "C" fn tag_schemes(this: Id, _: Sel) -> Id {
    let names = tagger_states()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.schemes.clone())
        .unwrap_or_default();
    let items: Vec<Id> = names.iter().map(|name| autoreleased_string(name)).collect();
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn get_string(this: Id, _: Sel) -> Id {
    tagger_states()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |state| state.text_object)
}

extern "C" fn set_string(this: Id, _: Sel, value: Id) {
    ensure_tracked(this);
    let copied = if value == 0 {
        0
    } else {
        let duplicate = runtime::send(value, "copy", &[]);
        if duplicate != 0 {
            duplicate
        } else {
            counted::retain(value)
        }
    };
    let text = if copied == 0 {
        String::new()
    } else {
        string::get(copied)
    };
    let old = {
        let mut states = tagger_states().lock().unwrap();
        let entry = states.entry(this).or_default();
        entry.text = text;
        entry.language_overrides.clear();
        std::mem::replace(&mut entry.text_object, copied)
    };
    if old != 0 {
        counted::release(old);
    }
}

extern "C" fn dominant_language(this: Id, _: Sel) -> Id {
    let (text, overrides) = {
        let states = tagger_states().lock().unwrap();
        let Some(state) = states.get(&this) else {
            return 0;
        };
        (state.text.clone(), state.language_overrides.clone())
    };
    if let Some((_, language)) = overrides.first() {
        return autoreleased_string(language);
    }
    let ranked = detect_languages(&text, &HashMap::new(), &[]);
    ranked.first().map_or(0, |(code, _)| autoreleased_string(code))
}

extern "C" fn token_range_at_index(this: Id, _: Sel, index: usize, unit: isize) -> TextRange {
    let text = tagger_states()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.text.clone())
        .unwrap_or_default();
    tagger_token_range_at(&text, unit, index)
}

extern "C" fn token_range_for_range(this: Id, _: Sel, query: TextRange, unit: isize) -> TextRange {
    let text = tagger_states()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.text.clone())
        .unwrap_or_default();
    tagger_token_range_for(&text, unit, query)
}

fn collect_tags(
    snapshot: &TaggerSnapshot,
    query: TextRange,
    unit: isize,
    scheme: &str,
    options: usize,
) -> Vec<(Option<String>, TextRange)> {
    if query.length == 0 {
        return Vec::new();
    }
    let query_end = query.end();
    let tokens = tokenize_for_tagger(&snapshot.text, unit);
    let mut results = Vec::new();
    let mut index = 0usize;
    while index < tokens.len() {
        let token = &tokens[index];
        index += 1;
        if token.range.end() <= query.location || token.range.location >= query_end {
            continue;
        }
        if should_omit(token, options) {
            continue;
        }
        let mut range = token.range;
        let tag_string = resolve_tag(
            token,
            scheme,
            &snapshot.overrides,
            &snapshot.gazetteers,
            &snapshot.models,
        );
        if options & OPTION_JOIN_NAMES != 0 {
            if let Some(name_tag) = tag_string.as_deref() {
                if matches!(name_tag, "PersonalName" | "PlaceName" | "OrganizationName") {
                    while index + 1 < tokens.len()
                        && tokens[index].kind == super::engine::TokenKind::Whitespace
                        && tokens[index].range.end() <= query_end
                        && tokens[index + 1].range.location < query_end
                        && resolve_tag(
                            &tokens[index + 1],
                            scheme,
                            &snapshot.overrides,
                            &snapshot.gazetteers,
                            &snapshot.models,
                        )
                        .as_deref()
                            == Some(name_tag)
                    {
                        range.length = tokens[index + 1].range.end().saturating_sub(range.location);
                        index += 2;
                    }
                }
            }
        }
        results.push((tag_string, range));
    }
    results
}

extern "C" fn tag_at_index(
    this: Id,
    _: Sel,
    index: usize,
    unit: isize,
    scheme_object: Id,
    range_out: *mut TextRange,
) -> Id {
    let scheme = if scheme_object == 0 {
        String::new()
    } else {
        string::get(scheme_object)
    };
    let Some(snapshot) = snapshot_tagger(this, &scheme) else {
        if !range_out.is_null() {
            unsafe { *range_out = TextRange::not_found() };
        }
        return 0;
    };
    for token in tokenize_for_tagger(&snapshot.text, unit) {
        if index >= token.range.location && index < token.range.end() {
            if !range_out.is_null() {
                unsafe { *range_out = token.range };
            }
            return resolve_tag(
                &token,
                &scheme,
                &snapshot.overrides,
                &snapshot.gazetteers,
                &snapshot.models,
            )
            .map_or(0, |tag| autoreleased_string(&tag));
        }
    }
    if !range_out.is_null() {
        unsafe { *range_out = TextRange::not_found() };
    }
    0
}

extern "C" fn tag_hypotheses_at_index(
    this: Id,
    selector: Sel,
    index: usize,
    unit: isize,
    scheme: Id,
    maximum_count: usize,
    range_out: *mut TextRange,
) -> Id {
    let tag = tag_at_index(this, selector, index, unit, scheme, range_out);
    if tag == 0 || maximum_count == 0 {
        return counted::autorelease(collections::dictionary_from(&[]));
    }
    let score = counted::autorelease(collections::number_float(1.0));
    counted::autorelease(collections::dictionary_from(&[(tag, score)]))
}

extern "C" fn tags_in_range(
    this: Id,
    _: Sel,
    query: TextRange,
    unit: isize,
    scheme_object: Id,
    options: usize,
    ranges_out: *mut Id,
) -> Id {
    let scheme = if scheme_object == 0 {
        String::new()
    } else {
        string::get(scheme_object)
    };
    let Some(snapshot) = snapshot_tagger(this, &scheme) else {
        if !ranges_out.is_null() {
            unsafe { *ranges_out = counted::autorelease(collections::array_from(&[])) };
        }
        return counted::autorelease(collections::array_from(&[]));
    };
    let value_class = runtime::class_named("NSValue");
    let entries = collect_tags(&snapshot, query, unit, &scheme, options);
    let mut tags = Vec::with_capacity(entries.len());
    let mut ranges = Vec::with_capacity(entries.len());
    for (tag_string, range) in entries {
        let text = tag_string.as_deref().unwrap_or("");
        tags.push(autoreleased_string(text));
        if !ranges_out.is_null() {
            ranges.push(runtime::send(
                value_class,
                "valueWithRange:",
                &[range.location, range.length],
            ));
        }
    }
    if !ranges_out.is_null() {
        unsafe { *ranges_out = counted::autorelease(collections::array_from(&ranges)) };
    }
    counted::autorelease(collections::array_from(&tags))
}

extern "C" fn enumerate_tags(
    this: Id,
    _: Sel,
    query: TextRange,
    unit: isize,
    scheme_object: Id,
    options: usize,
    block: usize,
) {
    let invoke = unsafe { block_invoke_pointer(block) };
    if invoke == 0 {
        return;
    }
    let scheme = if scheme_object == 0 {
        String::new()
    } else {
        string::get(scheme_object)
    };
    let Some(snapshot) = snapshot_tagger(this, &scheme) else {
        return;
    };
    let entries = collect_tags(&snapshot, query, unit, &scheme, options);
    drop(snapshot);
    let callback: extern "C" fn(usize, Id, TextRange, *mut u8) = unsafe { std::mem::transmute(invoke) };
    let mut stop = 0u8;
    for (tag_string, range) in entries {
        let tag = tag_string.map_or(0, |value| autoreleased_string(&value));
        callback(block, tag, range, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn set_language_range(this: Id, _: Sel, language: Id, range: TextRange) {
    ensure_tracked(this);
    if language == 0 {
        return;
    }
    let code = string::get(language);
    let mut states = tagger_states().lock().unwrap();
    states.entry(this).or_default().language_overrides.push((range, code));
}

extern "C" fn set_orthography_range(this: Id, _: Sel, orthography: Id, range: TextRange) {
    ensure_tracked(this);
    if orthography == 0 {
        return;
    }
    let language_object = runtime::send(orthography, "dominantLanguage", &[]);
    let language = if language_object != 0 {
        Some(string::get(language_object))
    } else {
        None
    };
    counted::retain(orthography);
    let mut states = tagger_states().lock().unwrap();
    let entry = states.entry(this).or_default();
    entry.orthography_overrides.push((range, orthography));
    if let Some(code) = language {
        entry.language_overrides.push((range, code));
    }
}

fn set_scheme_items(
    this: Id,
    items_array: Id,
    scheme_object: Id,
    select: fn(&mut TaggerState) -> &mut HashMap<String, Vec<Id>>,
) {
    ensure_tracked(this);
    if scheme_object == 0 {
        return;
    }
    let scheme = string::get(scheme_object);
    let items = if items_array == 0 {
        Vec::new()
    } else {
        collections::array_items(items_array)
    };
    for &item in &items {
        counted::retain(item);
    }
    let mut states = tagger_states().lock().unwrap();
    let old = select(states.entry(this).or_default()).insert(scheme, items);
    drop(states);
    for item in old.unwrap_or_default() {
        counted::release(item);
    }
}

fn get_scheme_items(this: Id, scheme_object: Id, select: fn(&TaggerState) -> &HashMap<String, Vec<Id>>) -> Id {
    if scheme_object == 0 {
        return counted::autorelease(collections::array_from(&[]));
    }
    let scheme = string::get(scheme_object);
    let items = {
        let states = tagger_states().lock().unwrap();
        let list = states
            .get(&this)
            .and_then(|state| select(state).get(&scheme))
            .cloned()
            .unwrap_or_default();
        for &item in &list {
            counted::retain(item);
        }
        list
    };
    let array = counted::autorelease(collections::array_from(&items));
    for item in items {
        counted::release(item);
    }
    array
}

extern "C" fn set_models(this: Id, _: Sel, models_array: Id, scheme_object: Id) {
    set_scheme_items(this, models_array, scheme_object, |state| &mut state.models);
}

extern "C" fn get_models(this: Id, _: Sel, scheme_object: Id) -> Id {
    get_scheme_items(this, scheme_object, |state| &state.models)
}

extern "C" fn set_gazetteers(this: Id, _: Sel, gazetteers_array: Id, scheme_object: Id) {
    set_scheme_items(this, gazetteers_array, scheme_object, |state| &mut state.gazetteers);
}

extern "C" fn get_gazetteers(this: Id, _: Sel, scheme_object: Id) -> Id {
    get_scheme_items(this, scheme_object, |state| &state.gazetteers)
}
