//! `NLEmbedding` word and vector distance lookup and binary embedding file persistence.
//!
//! Used by `super::register` and Swift's `NaturalLanguage` predictions overlay. Uses
//! `crate::apple::core_data::{collections, plist, string}`, `crate::apple::shared::{counted,
//! object, type_ids}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, distance and neighbor math, class factories and file I/O,
//! and instance lookup/enumeration methods.

use super::{autoreleased_string, block_invoke_pointer, url_path, write_error};
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Default)]
struct EmbeddingData {
    language: String,
    revision: usize,
    dimension: usize,
    vectors: HashMap<String, Vec<f64>>,
}

fn embedding_store() -> &'static Mutex<HashMap<Id, EmbeddingData>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, EmbeddingData>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `NLEmbedding` class and instance selectors.
pub(super) fn register() {
    let class = define_class("NLEmbedding", "NSObject", 8);
    class_methods(
        class,
        &[
            ("wordEmbeddingForLanguage:", word_embedding_for_language as usize),
            ("wordEmbeddingForLanguage:revision:", word_embedding_revision as usize),
            (
                "sentenceEmbeddingForLanguage:",
                sentence_embedding_for_language as usize,
            ),
            (
                "sentenceEmbeddingForLanguage:revision:",
                sentence_embedding_revision as usize,
            ),
            ("embeddingWithContentsOfURL:error:", embedding_with_url as usize),
            ("currentRevisionForLanguage:", current_revision as usize),
            ("supportedRevisionsForLanguage:", supported_revisions as usize),
            (
                "currentSentenceEmbeddingRevisionForLanguage:",
                current_revision as usize,
            ),
            (
                "supportedSentenceEmbeddingRevisionsForLanguage:",
                supported_revisions as usize,
            ),
            (
                "writeEmbeddingForDictionary:language:revision:toURL:error:",
                write_embedding_dictionary as usize,
            ),
        ],
    );
    methods(
        class,
        &[
            ("containsString:", embedding_contains as usize),
            ("dimension", embedding_dimension as usize),
            ("vocabularySize", embedding_vocabulary_size as usize),
            ("language", embedding_language as usize),
            ("revision", embedding_revision as usize),
            ("vectorForString:", embedding_vector_for_string as usize),
            ("getVector:forString:", embedding_get_vector as usize),
            (
                "distanceBetweenString:andString:distanceType:",
                embedding_distance as usize,
            ),
            (
                "neighborsForString:maximumCount:distanceType:",
                embedding_neighbors_string as usize,
            ),
            (
                "neighborsForString:maximumCount:maximumDistance:distanceType:",
                embedding_neighbors_string_max as usize,
            ),
            (
                "enumerateNeighborsForString:maximumCount:distanceType:usingBlock:",
                embedding_enumerate_string as usize,
            ),
            (
                "enumerateNeighborsForString:maximumCount:maximumDistance:distanceType:usingBlock:",
                embedding_enumerate_string_max as usize,
            ),
            (
                "neighborsForVector:maximumCount:distanceType:",
                embedding_neighbors_vector as usize,
            ),
            (
                "neighborsForVector:maximumCount:maximumDistance:distanceType:",
                embedding_neighbors_vector_max as usize,
            ),
            (
                "enumerateNeighborsForVector:maximumCount:distanceType:usingBlock:",
                embedding_enumerate_vector as usize,
            ),
            (
                "enumerateNeighborsForVector:maximumCount:maximumDistance:distanceType:usingBlock:",
                embedding_enumerate_vector_max as usize,
            ),
        ],
    );
    type_ids::bind_counted_class(class);
}

fn cosine_distance(left: &[f64], right: &[f64]) -> f64 {
    if left.len() != right.len() || left.is_empty() {
        return 2.0;
    }
    let mut dot = 0.0f64;
    let mut left_norm = 0.0f64;
    let mut right_norm = 0.0f64;
    for (&first, &second) in left.iter().zip(right.iter()) {
        dot += first * second;
        left_norm += first * first;
        right_norm += second * second;
    }
    let denominator = left_norm.sqrt() * right_norm.sqrt();
    if denominator <= 0.0 {
        return 2.0;
    }
    let cosine = (dot / denominator).clamp(-1.0, 1.0);
    (2.0 * (1.0 - cosine)).max(0.0).sqrt()
}

fn ranked_neighbors(
    store: &EmbeddingData,
    target: &[f64],
    exclude: Option<&str>,
    maximum_count: usize,
    maximum_distance: f64,
) -> Vec<(String, f64)> {
    let mut candidates: Vec<(String, f64)> = store
        .vectors
        .iter()
        .filter(|(word, _)| exclude != Some(word.as_str()))
        .map(|(word, vector)| (word.clone(), cosine_distance(target, vector)))
        .filter(|&(_, distance)| distance <= maximum_distance)
        .collect();
    candidates.sort_by(|left, right| left.1.total_cmp(&right.1).then_with(|| left.0.cmp(&right.0)));
    candidates.truncate(maximum_count);
    candidates
}

fn vector_from_array(array: Id) -> Vec<f64> {
    if array == 0 {
        return Vec::new();
    }
    collections::array_items(array)
        .into_iter()
        .map(|item| {
            if collections::is_number(item) {
                collections::number_as_f64(item)
            } else {
                0.0
            }
        })
        .collect()
}

extern "C" fn word_embedding_for_language(_: Class, _: Sel, _language: Id) -> Id {
    0
}

extern "C" fn word_embedding_revision(_: Class, _: Sel, _language: Id, _revision: usize) -> Id {
    0
}

extern "C" fn sentence_embedding_for_language(_: Class, _: Sel, _language: Id) -> Id {
    0
}

extern "C" fn sentence_embedding_revision(_: Class, _: Sel, _language: Id, _revision: usize) -> Id {
    0
}

extern "C" fn current_revision(_: Class, _: Sel, _language: Id) -> usize {
    1
}

extern "C" fn supported_revisions(_: Class, _: Sel, _language: Id) -> Id {
    runtime::send(runtime::class_named("NSIndexSet"), "indexSetWithIndex:", &[1])
}

extern "C" fn write_embedding_dictionary(
    _: Class,
    _: Sel,
    dictionary: Id,
    language_object: Id,
    revision: usize,
    url: Id,
    error_out: *mut Id,
) -> bool {
    let Some(path) = url_path(url) else {
        write_error(error_out, 1, "Embedding destination URL is missing.");
        return false;
    };
    if dictionary == 0 || !collections::is_dictionary(dictionary) {
        write_error(error_out, 2, "Embedding dictionary is empty or invalid.");
        return false;
    }
    let language = if language_object == 0 {
        "und".to_string()
    } else {
        string::get(language_object)
    };
    let mut entries = Vec::new();
    let mut dimension: Option<usize> = None;
    for (key, value) in collections::dictionary_pairs(dictionary) {
        let word = string::get(key);
        let vector = vector_from_array(value);
        if vector.is_empty() {
            write_error(error_out, 3, "Embedding vectors cannot be empty.");
            return false;
        }
        if let Some(expected) = dimension {
            if vector.len() != expected {
                write_error(error_out, 4, "Embedding vector dimensions do not match.");
                return false;
            }
        } else {
            dimension = Some(vector.len());
        }
        let plist_vector = Value::Array(vector.into_iter().map(Value::Real).collect());
        entries.push((word, plist_vector));
    }
    let document = Value::Dict(vec![
        (
            "format".to_string(),
            Value::String("gamebridge-embedding-1".to_string()),
        ),
        ("language".to_string(), Value::String(language)),
        ("revision".to_string(), Value::Integer(revision as i64)),
        ("dimension".to_string(), Value::Integer(dimension.unwrap_or(0) as i64)),
        ("vectors".to_string(), Value::Dict(entries)),
    ]);
    let encoded = plist::to_binary(&document);
    if let Err(problem) = std::fs::write(&path, encoded) {
        write_error(error_out, 5, &format!("Could not write embedding file: {problem}"));
        return false;
    }
    true
}

const MAX_EMBEDDING_FILE_BYTES: u64 = 64 * 1024 * 1024;

extern "C" fn embedding_with_url(class: Class, _: Sel, url: Id, error_out: *mut Id) -> Id {
    let Some(path) = url_path(url) else {
        write_error(error_out, 1, "Embedding URL is missing.");
        return 0;
    };
    let Ok(metadata) = std::fs::metadata(&path) else {
        write_error(error_out, 1, "Could not open embedding file.");
        return 0;
    };
    if metadata.len() > MAX_EMBEDDING_FILE_BYTES {
        write_error(error_out, 1, "Embedding file exceeds size limit.");
        return 0;
    }
    let Ok(bytes) = std::fs::read(&path) else {
        write_error(error_out, 1, "Could not open embedding file.");
        return 0;
    };
    let Some(Value::Dict(root)) = plist::parse(&bytes) else {
        write_error(error_out, 1, "Embedding file is not readable.");
        return 0;
    };
    let mut has_vectors = false;
    let mut parsed = EmbeddingData::default();
    for (key, value) in root {
        match (key.as_str(), value) {
            ("language", Value::String(language)) => parsed.language = language,
            ("revision", Value::Integer(revision)) => parsed.revision = revision.max(1) as usize,
            ("dimension", Value::Integer(dimension)) => parsed.dimension = dimension.max(0) as usize,
            ("vectors", Value::Dict(entries)) => {
                has_vectors = true;
                for (word, vector_value) in entries {
                    if let Value::Array(numbers) = vector_value {
                        let vector: Vec<f64> = numbers
                            .into_iter()
                            .map(|item| match item {
                                Value::Real(value) => value,
                                Value::Integer(value) => value as f64,
                                _ => 0.0,
                            })
                            .collect();
                        if parsed.dimension == 0 {
                            parsed.dimension = vector.len();
                        }
                        parsed.vectors.insert(word, vector);
                    }
                }
            }
            _ => {}
        }
    }
    if !has_vectors {
        write_error(error_out, 1, "Embedding file has no vectors dictionary.");
        return 0;
    }
    let instance = runtime::alloc_instance(class);
    counted::track(instance, |gone| {
        embedding_store().lock().unwrap().remove(&gone);
    });
    embedding_store().lock().unwrap().insert(instance, parsed);
    counted::autorelease(instance)
}

extern "C" fn embedding_contains(this: Id, _: Sel, text_object: Id) -> bool {
    if text_object == 0 {
        return false;
    }
    let word = string::get(text_object);
    embedding_store()
        .lock()
        .unwrap()
        .get(&this)
        .is_some_and(|store| store.vectors.contains_key(&word))
}

extern "C" fn embedding_dimension(this: Id, _: Sel) -> usize {
    embedding_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |store| store.dimension)
}

extern "C" fn embedding_vocabulary_size(this: Id, _: Sel) -> usize {
    embedding_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |store| store.vectors.len())
}

extern "C" fn embedding_language(this: Id, _: Sel) -> Id {
    embedding_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |store| autoreleased_string(&store.language))
}

extern "C" fn embedding_revision(this: Id, _: Sel) -> usize {
    embedding_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(1, |store| store.revision)
}

extern "C" fn embedding_vector_for_string(this: Id, _: Sel, text_object: Id) -> Id {
    if text_object == 0 {
        return 0;
    }
    let word = string::get(text_object);
    let vector = embedding_store()
        .lock()
        .unwrap()
        .get(&this)
        .and_then(|store| store.vectors.get(&word).cloned());
    let Some(values) = vector else {
        return 0;
    };
    let items: Vec<Id> = values
        .into_iter()
        .map(|value| counted::autorelease(collections::number_float(value)))
        .collect();
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn embedding_get_vector(this: Id, _: Sel, output: *mut f32, text_object: Id) -> bool {
    if output.is_null() || text_object == 0 {
        return false;
    }
    let word = string::get(text_object);
    let vector = embedding_store()
        .lock()
        .unwrap()
        .get(&this)
        .and_then(|store| store.vectors.get(&word).cloned());
    let Some(values) = vector else {
        return false;
    };
    for (index, value) in values.into_iter().enumerate() {
        unsafe { *output.add(index) = value as f32 };
    }
    true
}

extern "C" fn embedding_distance(this: Id, _: Sel, first_object: Id, second_object: Id, _distance_type: isize) -> f64 {
    if first_object == 0 || second_object == 0 {
        return 2.0;
    }
    let first = string::get(first_object);
    let second = string::get(second_object);
    let table = embedding_store().lock().unwrap();
    let Some(store) = table.get(&this) else {
        return 2.0;
    };
    let (Some(left), Some(right)) = (store.vectors.get(&first), store.vectors.get(&second)) else {
        return 2.0;
    };
    cosine_distance(left, right)
}

extern "C" fn embedding_neighbors_string(
    this: Id,
    selector: Sel,
    text_object: Id,
    maximum: usize,
    distance_type: isize,
) -> Id {
    embedding_neighbors_string_max(this, selector, text_object, maximum, 2.0, distance_type)
}

extern "C" fn embedding_neighbors_string_max(
    this: Id,
    _: Sel,
    text_object: Id,
    maximum: usize,
    maximum_distance: f64,
    _distance_type: isize,
) -> Id {
    if text_object == 0 || maximum == 0 {
        return counted::autorelease(collections::array_from(&[]));
    }
    let word = string::get(text_object);
    let neighbors = {
        let table = embedding_store().lock().unwrap();
        let Some(store) = table.get(&this) else {
            return counted::autorelease(collections::array_from(&[]));
        };
        let Some(target) = store.vectors.get(&word) else {
            return counted::autorelease(collections::array_from(&[]));
        };
        ranked_neighbors(store, target, Some(&word), maximum, maximum_distance)
    };
    let items: Vec<Id> = neighbors
        .into_iter()
        .map(|(name, _)| autoreleased_string(&name))
        .collect();
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn embedding_enumerate_string(
    this: Id,
    selector: Sel,
    text_object: Id,
    maximum: usize,
    distance_type: isize,
    block: usize,
) {
    embedding_enumerate_string_max(this, selector, text_object, maximum, 2.0, distance_type, block);
}

extern "C" fn embedding_enumerate_string_max(
    this: Id,
    _: Sel,
    text_object: Id,
    maximum: usize,
    maximum_distance: f64,
    _distance_type: isize,
    block: usize,
) {
    let invoke = unsafe { block_invoke_pointer(block) };
    if invoke == 0 || text_object == 0 || maximum == 0 {
        return;
    }
    let word = string::get(text_object);
    let neighbors = {
        let table = embedding_store().lock().unwrap();
        let Some(store) = table.get(&this) else {
            return;
        };
        let Some(target) = store.vectors.get(&word) else {
            return;
        };
        ranked_neighbors(store, target, Some(&word), maximum, maximum_distance)
    };
    let callback: extern "C" fn(usize, Id, f64, *mut u8) = unsafe { std::mem::transmute(invoke) };
    let mut stop = 0u8;
    for (neighbor, distance) in neighbors {
        callback(block, autoreleased_string(&neighbor), distance, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn embedding_neighbors_vector(
    this: Id,
    selector: Sel,
    vector_array: Id,
    maximum: usize,
    distance_type: isize,
) -> Id {
    embedding_neighbors_vector_max(this, selector, vector_array, maximum, 2.0, distance_type)
}

extern "C" fn embedding_neighbors_vector_max(
    this: Id,
    _: Sel,
    vector_array: Id,
    maximum: usize,
    maximum_distance: f64,
    _distance_type: isize,
) -> Id {
    let target = vector_from_array(vector_array);
    if target.is_empty() || maximum == 0 {
        return counted::autorelease(collections::array_from(&[]));
    }
    let neighbors = {
        let table = embedding_store().lock().unwrap();
        let Some(store) = table.get(&this) else {
            return counted::autorelease(collections::array_from(&[]));
        };
        ranked_neighbors(store, &target, None, maximum, maximum_distance)
    };
    let items: Vec<Id> = neighbors
        .into_iter()
        .map(|(name, _)| autoreleased_string(&name))
        .collect();
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn embedding_enumerate_vector(
    this: Id,
    selector: Sel,
    vector_array: Id,
    maximum: usize,
    distance_type: isize,
    block: usize,
) {
    embedding_enumerate_vector_max(this, selector, vector_array, maximum, 2.0, distance_type, block);
}

extern "C" fn embedding_enumerate_vector_max(
    this: Id,
    _: Sel,
    vector_array: Id,
    maximum: usize,
    maximum_distance: f64,
    _distance_type: isize,
    block: usize,
) {
    let invoke = unsafe { block_invoke_pointer(block) };
    let target = vector_from_array(vector_array);
    if invoke == 0 || target.is_empty() || maximum == 0 {
        return;
    }
    let neighbors = {
        let table = embedding_store().lock().unwrap();
        let Some(store) = table.get(&this) else {
            return;
        };
        ranked_neighbors(store, &target, None, maximum, maximum_distance)
    };
    let callback: extern "C" fn(usize, Id, f64, *mut u8) = unsafe { std::mem::transmute(invoke) };
    let mut stop = 0u8;
    for (neighbor, distance) in neighbors {
        callback(block, autoreleased_string(&neighbor), distance, &mut stop);
        if stop != 0 {
            break;
        }
    }
}
