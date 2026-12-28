//! `NLModel`, `NLModelConfiguration`, and `NLGazetteer` custom classification and term lookup.
//!
//! Used by `super::register` and `super::tagger`. Uses `crate::apple::core_data::{collections,
//! data, plist, string}`, `crate::apple::shared::{counted, object, properties, type_ids}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `NLModel` and `NLModelConfiguration`, and `NLGazetteer`.

use super::{autoreleased_string, url_path, write_domain_error, write_error};
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const MAX_NL_FILE_BYTES: u64 = 32 * 1024 * 1024;
const COREML_ERROR_DOMAIN: &str = "com.apple.CoreML";
const NL_CONTAINER_ERROR_DOMAIN: &str = "com.apple.NLModelContainer";

#[derive(Clone, Default)]
struct ModelData {
    language: String,
    revision: usize,
    labels: HashMap<String, String>,
}

#[derive(Clone, Default)]
struct GazetteerData {
    language: Option<String>,
    labels: HashMap<String, String>,
    raw_data: Vec<u8>,
}

fn model_store() -> &'static Mutex<HashMap<Id, ModelData>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ModelData>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn gazetteer_store() -> &'static Mutex<HashMap<Id, GazetteerData>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, GazetteerData>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `NLModelConfiguration`, `NLModel`, and `NLGazetteer`.
pub(super) fn register() {
    register_model_classes();
    register_gazetteer_class();
}

fn register_model_classes() {
    let configuration = define_class("NLModelConfiguration", "NSObject", 8);
    class_methods(
        configuration,
        &[
            ("currentRevisionForType:", config_current_revision as usize),
            ("supportedRevisionsForType:", config_supported_revisions as usize),
        ],
    );
    methods(
        configuration,
        &[
            ("type", config_type as usize),
            ("language", config_language as usize),
            ("revision", config_revision as usize),
        ],
    );
    type_ids::bind_counted_class(configuration);

    let model = define_class("NLModel", "NSObject", 8);
    class_methods(
        model,
        &[
            ("modelWithContentsOfURL:error:", model_with_url as usize),
            ("modelWithMLModel:error:", model_with_ml_model as usize),
        ],
    );
    methods(
        model,
        &[
            ("configuration", model_configuration as usize),
            ("predictedLabelForString:", model_predicted_label as usize),
            (
                "predictedLabelHypothesesForString:maximumCount:",
                model_predicted_hypotheses_string as usize,
            ),
            ("predictedLabelsForTokens:", model_predicted_labels_tokens as usize),
            (
                "predictedLabelHypothesesForTokens:maximumCount:",
                model_predicted_hypotheses_tokens as usize,
            ),
        ],
    );
    type_ids::bind_counted_class(model);
}

extern "C" fn config_current_revision(_: Class, _: Sel, _kind: isize) -> usize {
    1
}

extern "C" fn config_supported_revisions(_: Class, _: Sel, _kind: isize) -> Id {
    let index_set = runtime::class_named("NSIndexSet") as Id;
    runtime::send(index_set, "indexSetWithIndex:", &[1])
}

extern "C" fn config_type(this: Id, _: Sel) -> isize {
    property_get(this, "nlConfigType").unwrap_or(0) as isize
}

extern "C" fn config_language(this: Id, _: Sel) -> Id {
    property_get(this, "nlConfigLanguage").unwrap_or(0) as Id
}

extern "C" fn config_revision(this: Id, _: Sel) -> usize {
    property_get(this, "nlConfigRevision").unwrap_or(1) as usize
}

extern "C" fn model_with_url(class: Class, _: Sel, url: Id, error_out: *mut Id) -> Id {
    let Some(path) = url_path(url) else {
        write_domain_error(error_out, COREML_ERROR_DOMAIN, 0, "Model URL is missing.");
        return 0;
    };
    let Ok(metadata) = std::fs::metadata(&path) else {
        write_domain_error(
            error_out,
            COREML_ERROR_DOMAIN,
            0,
            "Could not read Natural Language model file.",
        );
        return 0;
    };
    if metadata.len() > MAX_NL_FILE_BYTES {
        write_domain_error(
            error_out,
            COREML_ERROR_DOMAIN,
            0,
            "Natural Language model file exceeds size limit.",
        );
        return 0;
    }
    let Ok(bytes) = std::fs::read(&path) else {
        write_domain_error(
            error_out,
            COREML_ERROR_DOMAIN,
            0,
            "Could not read Natural Language model file.",
        );
        return 0;
    };
    let Some(Value::Dict(root)) = plist::parse(&bytes) else {
        write_domain_error(
            error_out,
            COREML_ERROR_DOMAIN,
            0,
            "Unsupported Natural Language model format.",
        );
        return 0;
    };
    let mut parsed = ModelData {
        language: "en".to_string(),
        revision: 1,
        labels: HashMap::new(),
    };
    for (key, value) in root {
        match (key.as_str(), value) {
            ("language", Value::String(language)) => parsed.language = language,
            ("revision", Value::Integer(revision)) => parsed.revision = revision.max(1) as usize,
            ("labels", Value::Dict(entries)) => {
                for (text, label_value) in entries {
                    if let Value::String(label) = label_value {
                        parsed.labels.insert(text, label);
                    }
                }
            }
            _ => {}
        }
    }
    let instance = runtime::alloc_instance(class);
    counted::track(instance, |gone| {
        model_store().lock().unwrap().remove(&gone);
    });
    model_store().lock().unwrap().insert(instance, parsed);
    counted::autorelease(instance)
}

extern "C" fn model_with_ml_model(_: Class, _: Sel, _ml_model: Id, error_out: *mut Id) -> Id {
    write_error(error_out, 4, "Core ML models are not supported offline.");
    0
}

extern "C" fn model_configuration(this: Id, _: Sel) -> Id {
    let (language, revision) = model_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(("en".to_string(), 1usize), |model| {
            (model.language.clone(), model.revision)
        });
    let configuration = runtime::alloc_instance(runtime::class_named("NLModelConfiguration"));
    property_set(configuration, "nlConfigType", 0);
    property_set_object(configuration, "nlConfigLanguage", autoreleased_string(&language));
    property_set(configuration, "nlConfigRevision", revision as u64);
    counted::autorelease(configuration)
}

extern "C" fn model_predicted_label(this: Id, _: Sel, text_object: Id) -> Id {
    if text_object == 0 {
        return 0;
    }
    let query = string::get(text_object);
    let label = model_store()
        .lock()
        .unwrap()
        .get(&this)
        .and_then(|model| model.labels.get(&query).cloned());
    label.map_or(0, |value| autoreleased_string(&value))
}

extern "C" fn model_predicted_hypotheses_string(this: Id, selector: Sel, text_object: Id, maximum: usize) -> Id {
    if maximum == 0 {
        return counted::autorelease(collections::dictionary_from(&[]));
    }
    let label = model_predicted_label(this, selector, text_object);
    if label == 0 {
        return counted::autorelease(collections::dictionary_from(&[]));
    }
    let score = counted::autorelease(collections::number_float(1.0));
    counted::autorelease(collections::dictionary_from(&[(label, score)]))
}

extern "C" fn model_predicted_labels_tokens(this: Id, selector: Sel, tokens: Id) -> Id {
    if tokens == 0 {
        return counted::autorelease(collections::array_from(&[]));
    }
    let items: Vec<Id> = collections::array_items(tokens)
        .into_iter()
        .map(|token| {
            let label = model_predicted_label(this, selector, token);
            if label == 0 {
                autoreleased_string("")
            } else {
                label
            }
        })
        .collect();
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn model_predicted_hypotheses_tokens(this: Id, selector: Sel, tokens: Id, maximum: usize) -> Id {
    if tokens == 0 {
        return counted::autorelease(collections::array_from(&[]));
    }
    let items: Vec<Id> = collections::array_items(tokens)
        .into_iter()
        .map(|token| model_predicted_hypotheses_string(this, selector, token, maximum))
        .collect();
    counted::autorelease(collections::array_from(&items))
}

fn register_gazetteer_class() {
    let class = define_class("NLGazetteer", "NSObject", 8);
    class_methods(
        class,
        &[
            ("gazetteerWithContentsOfURL:error:", gazetteer_with_url as usize),
            ("gazetteerWithData:error:", gazetteer_with_data as usize),
            (
                "writeGazetteerForDictionary:language:toURL:error:",
                write_gazetteer as usize,
            ),
        ],
    );
    methods(
        class,
        &[
            ("initWithContentsOfURL:error:", gazetteer_init_url as usize),
            ("initWithData:error:", gazetteer_init_data as usize),
            ("initWithDictionary:language:error:", gazetteer_init_dictionary as usize),
            ("labelForString:", gazetteer_label_for_string as usize),
            ("language", gazetteer_language as usize),
            ("data", gazetteer_data as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

fn encode_gazetteer(dictionary: Id, language: Option<&str>) -> (HashMap<String, String>, Vec<u8>) {
    let mut labels = HashMap::new();
    let mut entries = Vec::new();
    if dictionary != 0 && collections::is_dictionary(dictionary) {
        for (label_object, terms_object) in collections::dictionary_pairs(dictionary) {
            let label = string::get(label_object);
            let mut terms = Vec::new();
            for term_object in collections::array_items(terms_object) {
                let term = string::get(term_object);
                labels.insert(term.clone(), label.clone());
                terms.push(Value::String(term));
            }
            entries.push((label, Value::Array(terms)));
        }
    }
    let mut pairs = vec![
        ("format".to_string(), Value::String("NLGazetteer".to_string())),
        ("entries".to_string(), Value::Dict(entries)),
    ];
    if let Some(lang) = language {
        pairs.push(("language".to_string(), Value::String(lang.to_string())));
    }
    let bytes = plist::to_binary(&Value::Dict(pairs));
    (labels, bytes)
}

fn decode_gazetteer(bytes: &[u8]) -> Option<GazetteerData> {
    if bytes.is_empty() || bytes.len() as u64 > MAX_NL_FILE_BYTES {
        return None;
    }
    let Value::Dict(root) = plist::parse(bytes)? else {
        return None;
    };
    let mut has_entries = false;
    let mut parsed = GazetteerData {
        language: None,
        labels: HashMap::new(),
        raw_data: bytes.to_vec(),
    };
    for (key, value) in root {
        match (key.as_str(), value) {
            ("language", Value::String(language)) => parsed.language = Some(language),
            ("entries", Value::Dict(entries)) => {
                has_entries = true;
                for (label, terms) in entries {
                    if let Value::Array(list) = terms {
                        for item in list {
                            if let Value::String(term) = item {
                                parsed.labels.insert(term, label.clone());
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if !has_entries {
        return None;
    }
    Some(parsed)
}

extern "C" fn gazetteer_with_url(class: Class, selector: Sel, url: Id, error_out: *mut Id) -> Id {
    let object = gazetteer_init_url(runtime::alloc_instance(class), selector, url, error_out);
    if object == 0 {
        0
    } else {
        counted::autorelease(object)
    }
}

extern "C" fn gazetteer_with_data(class: Class, selector: Sel, data_object: Id, error_out: *mut Id) -> Id {
    let object = gazetteer_init_data(runtime::alloc_instance(class), selector, data_object, error_out);
    if object == 0 {
        0
    } else {
        counted::autorelease(object)
    }
}

extern "C" fn write_gazetteer(
    _: Class,
    _: Sel,
    dictionary: Id,
    language_object: Id,
    url: Id,
    error_out: *mut Id,
) -> bool {
    let Some(path) = url_path(url) else {
        write_error(error_out, 1, "Gazetteer destination URL is missing.");
        return false;
    };
    let language = if language_object == 0 {
        None
    } else {
        Some(string::get(language_object))
    };
    let (_, bytes) = encode_gazetteer(dictionary, language.as_deref());
    if let Err(problem) = std::fs::write(&path, bytes) {
        write_error(error_out, 2, &format!("Could not write gazetteer: {problem}"));
        return false;
    }
    true
}

extern "C" fn gazetteer_init_url(this: Id, _: Sel, url: Id, error_out: *mut Id) -> Id {
    let Some(path) = url_path(url) else {
        write_domain_error(error_out, NL_CONTAINER_ERROR_DOMAIN, 2, "Gazetteer URL is missing.");
        counted::release(this);
        return 0;
    };
    let Ok(metadata) = std::fs::metadata(&path) else {
        write_domain_error(
            error_out,
            NL_CONTAINER_ERROR_DOMAIN,
            2,
            "Could not read gazetteer file.",
        );
        counted::release(this);
        return 0;
    };
    if metadata.len() > MAX_NL_FILE_BYTES {
        write_domain_error(
            error_out,
            NL_CONTAINER_ERROR_DOMAIN,
            2,
            "Gazetteer file exceeds size limit.",
        );
        counted::release(this);
        return 0;
    }
    let Ok(bytes) = std::fs::read(&path) else {
        write_domain_error(
            error_out,
            NL_CONTAINER_ERROR_DOMAIN,
            2,
            "Could not read gazetteer file.",
        );
        counted::release(this);
        return 0;
    };
    let Some(parsed) = decode_gazetteer(&bytes) else {
        write_domain_error(
            error_out,
            NL_CONTAINER_ERROR_DOMAIN,
            2,
            "Gazetteer file is not readable.",
        );
        counted::release(this);
        return 0;
    };
    counted::track(this, |gone| {
        gazetteer_store().lock().unwrap().remove(&gone);
    });
    gazetteer_store().lock().unwrap().insert(this, parsed);
    this
}

extern "C" fn gazetteer_init_data(this: Id, _: Sel, data_object: Id, error_out: *mut Id) -> Id {
    let bytes = data::bytes(data_object);
    let Some(parsed) = decode_gazetteer(&bytes) else {
        write_domain_error(
            error_out,
            NL_CONTAINER_ERROR_DOMAIN,
            2,
            "Gazetteer data is not readable.",
        );
        counted::release(this);
        return 0;
    };
    counted::track(this, |gone| {
        gazetteer_store().lock().unwrap().remove(&gone);
    });
    gazetteer_store().lock().unwrap().insert(this, parsed);
    this
}

extern "C" fn gazetteer_init_dictionary(
    this: Id,
    _: Sel,
    dictionary: Id,
    language_object: Id,
    _error_out: *mut Id,
) -> Id {
    let encoded_language = if language_object == 0 {
        None
    } else {
        Some(string::get(language_object))
    };
    let (labels, raw_data) = encode_gazetteer(dictionary, encoded_language.as_deref());
    counted::track(this, |gone| {
        gazetteer_store().lock().unwrap().remove(&gone);
    });
    gazetteer_store().lock().unwrap().insert(
        this,
        GazetteerData {
            language: None,
            labels,
            raw_data,
        },
    );
    this
}

extern "C" fn gazetteer_label_for_string(this: Id, _: Sel, text_object: Id) -> Id {
    if text_object == 0 {
        return 0;
    }
    let query = string::get(text_object);
    gazetteer_store()
        .lock()
        .unwrap()
        .get(&this)
        .and_then(|entry| entry.labels.get(&query).cloned())
        .map_or(0, |label| autoreleased_string(&label))
}

extern "C" fn gazetteer_language(this: Id, _: Sel) -> Id {
    gazetteer_store()
        .lock()
        .unwrap()
        .get(&this)
        .and_then(|entry| entry.language.as_deref())
        .map_or(0, autoreleased_string)
}

extern "C" fn gazetteer_data(this: Id, _: Sel) -> Id {
    let bytes = gazetteer_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|entry| entry.raw_data.clone())
        .unwrap_or_default();
    counted::autorelease(data::make(&bytes))
}
