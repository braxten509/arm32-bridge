//! `NLContextualEmbedding` and `NLContextualEmbeddingResult` token-vector classes.
//!
//! Used by `super::register` and Swift's `NaturalLanguage` text-range overlay. Uses `super::engine`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted, object,
//! properties, type_ids}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `NLContextualEmbedding` factories and metadata, and
//! `NLContextualEmbeddingResult` token vector lookup and enumeration.

use super::engine::{deterministic_token_vector, tokenize, UNIT_WORD};
use super::{autoreleased_string, block_invoke_pointer, write_error, TextRange};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const CONTEXTUAL_DIMENSION: usize = 64;

struct ContextualResultData {
    text_object: Id,
    text: String,
    language: String,
    dimension: usize,
}

fn contextual_result_store() -> &'static Mutex<HashMap<Id, ContextualResultData>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ContextualResultData>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `NLContextualEmbedding` and `NLContextualEmbeddingResult`.
pub(super) fn register() {
    let embedding = define_class("NLContextualEmbedding", "NSObject", 8);
    class_methods(
        embedding,
        &[
            ("contextualEmbeddingWithLanguage:", contextual_with_language as usize),
            ("contextualEmbeddingWithScript:", contextual_with_script as usize),
            (
                "contextualEmbeddingWithModelIdentifier:",
                contextual_with_identifier as usize,
            ),
            ("contextualEmbeddingsForValues:", contextual_for_values as usize),
        ],
    );
    methods(
        embedding,
        &[
            ("modelIdentifier", contextual_identifier as usize),
            ("languages", contextual_languages as usize),
            ("scripts", contextual_scripts as usize),
            ("revision", contextual_revision as usize),
            ("dimension", contextual_dimension as usize),
            ("maximumSequenceLength", contextual_max_length as usize),
            ("hasAvailableAssets", contextual_has_assets as usize),
            ("loadWithError:", contextual_load as usize),
            ("unload", contextual_unload as usize),
            (
                "embeddingResultForString:language:error:",
                contextual_result_for_string as usize,
            ),
            (
                "requestEmbeddingAssetsWithCompletionHandler:",
                contextual_request_assets as usize,
            ),
        ],
    );
    type_ids::bind_counted_class(embedding);

    let result = define_class("NLContextualEmbeddingResult", "NSObject", 8);
    methods(
        result,
        &[
            ("string", result_string as usize),
            ("language", result_language as usize),
            ("sequenceLength", result_sequence_length as usize),
            ("tokenVectorAtIndex:tokenRange:", result_token_vector_at as usize),
            (
                "enumerateTokenVectorsInRange:usingBlock:",
                result_enumerate_token_vectors as usize,
            ),
        ],
    );
    type_ids::bind_counted_class(result);
}

extern "C" fn contextual_with_language(class: Class, _: Sel, language: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    let code = if language == 0 {
        "en".to_string()
    } else {
        string::get(language)
    };
    property_set_object(
        instance,
        "nlModelId",
        autoreleased_string(&format!("contextual.{code}")),
    );
    property_set_object(instance, "nlLang", autoreleased_string(&code));
    counted::autorelease(instance)
}

extern "C" fn contextual_with_script(class: Class, selector: Sel, script: Id) -> Id {
    contextual_with_language(class, selector, script)
}

extern "C" fn contextual_with_identifier(class: Class, _: Sel, identifier: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_object(instance, "nlModelId", identifier);
    property_set_object(instance, "nlLang", autoreleased_string("en"));
    counted::autorelease(instance)
}

extern "C" fn contextual_for_values(_: Class, _: Sel, _values: Id) -> Id {
    counted::autorelease(collections::array_from(&[]))
}

extern "C" fn contextual_identifier(this: Id, _: Sel) -> Id {
    property_get(this, "nlModelId").unwrap_or(0) as Id
}

extern "C" fn contextual_languages(this: Id, _: Sel) -> Id {
    let language = property_get(this, "nlLang").unwrap_or(0) as Id;
    if language == 0 {
        counted::autorelease(collections::array_from(&[]))
    } else {
        counted::autorelease(collections::array_from(&[language]))
    }
}

extern "C" fn contextual_scripts(_: Id, _: Sel) -> Id {
    counted::autorelease(collections::array_from(&[autoreleased_string("Latn")]))
}

extern "C" fn contextual_revision(_: Id, _: Sel) -> usize {
    1
}

extern "C" fn contextual_dimension(_: Id, _: Sel) -> usize {
    CONTEXTUAL_DIMENSION
}

extern "C" fn contextual_max_length(_: Id, _: Sel) -> usize {
    512
}

extern "C" fn contextual_has_assets(_: Id, _: Sel) -> bool {
    true
}

extern "C" fn contextual_load(_: Id, _: Sel, _error: *mut Id) -> bool {
    true
}

extern "C" fn contextual_unload(_: Id, _: Sel) {}

extern "C" fn contextual_request_assets(_: Id, _: Sel, block: usize) {
    let invoke = unsafe { block_invoke_pointer(block) };
    if invoke != 0 {
        let callback: extern "C" fn(usize, isize, Id) = unsafe { std::mem::transmute(invoke) };
        callback(block, 0, 0);
    }
}

extern "C" fn contextual_result_for_string(
    _: Id,
    _: Sel,
    text_object: Id,
    language_object: Id,
    error_out: *mut Id,
) -> Id {
    if text_object == 0 {
        write_error(error_out, 1, "Input string is nil.");
        return 0;
    }
    let text = string::get(text_object);
    let language = if language_object == 0 {
        "en".to_string()
    } else {
        string::get(language_object)
    };
    let result = runtime::alloc_instance(runtime::class_named("NLContextualEmbeddingResult"));
    counted::retain(text_object);
    counted::track(result, |gone| {
        if let Some(entry) = contextual_result_store().lock().unwrap().remove(&gone) {
            counted::release(entry.text_object);
        }
    });
    contextual_result_store().lock().unwrap().insert(
        result,
        ContextualResultData {
            text_object,
            text,
            language,
            dimension: CONTEXTUAL_DIMENSION,
        },
    );
    counted::autorelease(result)
}

extern "C" fn result_string(this: Id, _: Sel) -> Id {
    contextual_result_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |entry| entry.text_object)
}

extern "C" fn result_language(this: Id, _: Sel) -> Id {
    contextual_result_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |entry| autoreleased_string(&entry.language))
}

extern "C" fn result_sequence_length(this: Id, _: Sel) -> usize {
    let text = contextual_result_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|entry| entry.text.clone())
        .unwrap_or_default();
    tokenize(&text, UNIT_WORD).len()
}

extern "C" fn result_token_vector_at(this: Id, _: Sel, index: usize, range_out: *mut TextRange) -> Id {
    let Some((text, dimension)) = contextual_result_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|entry| (entry.text.clone(), entry.dimension))
    else {
        return 0;
    };
    for token in tokenize(&text, UNIT_WORD) {
        if index >= token.range.location && index < token.range.end() {
            if !range_out.is_null() {
                unsafe { *range_out = token.range };
            }
            let values: Vec<Id> = deterministic_token_vector(&token.text, dimension)
                .into_iter()
                .map(|number| counted::autorelease(collections::number_float(number)))
                .collect();
            return counted::autorelease(collections::array_from(&values));
        }
    }
    if !range_out.is_null() {
        unsafe { *range_out = TextRange::not_found() };
    }
    0
}

extern "C" fn result_enumerate_token_vectors(this: Id, _: Sel, query: TextRange, block: usize) {
    let invoke = unsafe { block_invoke_pointer(block) };
    if invoke == 0 {
        return;
    }
    let Some((text, dimension)) = contextual_result_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|entry| (entry.text.clone(), entry.dimension))
    else {
        return;
    };
    let callback: extern "C" fn(usize, Id, TextRange, *mut u8) = unsafe { std::mem::transmute(invoke) };
    let query_end = query.end();
    let mut stop = 0u8;
    for token in tokenize(&text, UNIT_WORD) {
        if token.range.end() <= query.location || token.range.location >= query_end {
            continue;
        }
        let values: Vec<Id> = deterministic_token_vector(&token.text, dimension)
            .into_iter()
            .map(|number| counted::autorelease(collections::number_float(number)))
            .collect();
        let array = counted::autorelease(collections::array_from(&values));
        callback(block, array, token.range, &mut stop);
        if stop != 0 {
            break;
        }
    }
}
