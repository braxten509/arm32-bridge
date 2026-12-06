//! CoreFoundation `CFStringTokenizer` word, sentence, paragraph, and line-break scanner.
//!
//! Used by `super::register` at startup so games and text engines can iterate word, sentence,
//! paragraph, or line-break tokens across UTF-16 ranges and query basic language guesses.
//!
//! Uses `super::strings_extras`, `super::CFRange`, `crate::apple::core_data::string`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: tokenizer option/token constants, `TokenizerState`, `register`,
//! tokenization engine, and `CFStringTokenizer*` C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::strings_extras::{clamp_range, utf16_units};
use super::CFRange;
use crate::apple::core_data::string;
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const TOKENIZER_INSTANCE_SIZE: usize = 8;
const UNIT_MASK: usize = 0xFF;
const UNIT_WORD: usize = 0;
const UNIT_SENTENCE: usize = 1;
const UNIT_PARAGRAPH: usize = 2;
const UNIT_WORD_BOUNDARY: usize = 4;
const TOKEN_NONE: usize = 0;
const TOKEN_NORMAL: usize = 1;
const TOKEN_HAS_NON_LETTERS_MASK: usize = 1 << 4;
const ATTRIBUTE_LATIN_TRANSCRIPTION: usize = 1 << 16;
const ATTRIBUTE_LANGUAGE: usize = 1 << 17;
const NOT_FOUND: isize = -1;

struct TokenizerState {
    units: Vec<u16>,
    tokens: Vec<(CFRange, usize)>,
    current: Option<usize>,
    options: usize,
}

static TOKENIZER_CLASS: OnceLock<Class> = OnceLock::new();
static TOKENIZER_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn tokenizers() -> &'static Mutex<HashMap<Id, TokenizerState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, TokenizerState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Defines `__CFStringTokenizer` and registers all 9 `CFStringTokenizer*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let class = object::define_class("__CFStringTokenizer", "NSObject", TOKENIZER_INSTANCE_SIZE);
    let type_id = type_ids::bind_counted_class(class);
    TOKENIZER_CLASS.set(class).ok();
    TOKENIZER_TYPE_ID.set(type_id).ok();

    registry.function("CFStringTokenizerGetTypeID", cf_tokenizer_get_type_id as usize);
    registry.function("CFStringTokenizerCreate", cf_tokenizer_create as usize);
    registry.function("CFStringTokenizerSetString", cf_tokenizer_set_string as usize);
    registry.function(
        "CFStringTokenizerAdvanceToNextToken",
        cf_tokenizer_advance_to_next_token as usize,
    );
    registry.function(
        "CFStringTokenizerGoToTokenAtIndex",
        cf_tokenizer_go_to_token_at_index as usize,
    );
    registry.function(
        "CFStringTokenizerGetCurrentTokenRange",
        cf_tokenizer_get_current_token_range as usize,
    );
    registry.function(
        "CFStringTokenizerCopyCurrentTokenAttribute",
        cf_tokenizer_copy_current_token_attribute as usize,
    );
    registry.function(
        "CFStringTokenizerGetCurrentSubTokens",
        cf_tokenizer_get_current_sub_tokens as usize,
    );
    registry.function(
        "CFStringTokenizerCopyBestStringLanguage",
        cf_tokenizer_copy_best_string_language as usize,
    );
}

fn clean_up_tokenizer(object_id: Id) {
    tokenizers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    runtime::object_finished(object_id);
}

fn unit_char(unit: u16) -> char {
    char::from_u32(unit as u32).unwrap_or('\u{FFFD}')
}

fn token_flags_for(units: &[u16]) -> usize {
    let has_non_letters = units.iter().any(|&unit| !unit_char(unit).is_alphabetic());
    TOKEN_NORMAL | if has_non_letters { TOKEN_HAS_NON_LETTERS_MASK } else { 0 }
}

fn tokenize_units(units: &[u16], range: CFRange, options: usize) -> Vec<(CFRange, usize)> {
    let (start, end) = clamp_range(units.len(), range);
    let mode = options & UNIT_MASK;
    let mut results = Vec::new();
    let mut cursor = start;
    match mode {
        UNIT_WORD => {
            while cursor < end {
                while cursor < end && !unit_char(units[cursor]).is_alphanumeric() {
                    cursor += 1;
                }
                let token_start = cursor;
                while cursor < end && unit_char(units[cursor]).is_alphanumeric() {
                    cursor += 1;
                }
                if cursor > token_start {
                    results.push((
                        CFRange {
                            location: token_start as isize,
                            length: (cursor - token_start) as isize,
                        },
                        token_flags_for(&units[token_start..cursor]),
                    ));
                }
            }
        }
        UNIT_WORD_BOUNDARY => {
            while cursor < end {
                let token_start = cursor;
                let word_char = unit_char(units[cursor]).is_alphanumeric();
                cursor += 1;
                if word_char {
                    while cursor < end && unit_char(units[cursor]).is_alphanumeric() {
                        cursor += 1;
                    }
                }
                results.push((
                    CFRange {
                        location: token_start as isize,
                        length: (cursor - token_start) as isize,
                    },
                    token_flags_for(&units[token_start..cursor]),
                ));
            }
        }
        UNIT_SENTENCE => {
            while cursor < end {
                let token_start = cursor;
                while cursor < end {
                    let current = unit_char(units[cursor]);
                    cursor += 1;
                    if matches!(current, '.' | '!' | '?' | '\n') {
                        while cursor < end && unit_char(units[cursor]).is_whitespace() && units[cursor] != b'\n' as u16
                        {
                            cursor += 1;
                        }
                        break;
                    }
                }
                results.push((
                    CFRange {
                        location: token_start as isize,
                        length: (cursor - token_start) as isize,
                    },
                    token_flags_for(&units[token_start..cursor]),
                ));
            }
        }
        UNIT_PARAGRAPH => {
            while cursor < end {
                let token_start = cursor;
                while cursor < end && !matches!(units[cursor], 0x000A | 0x000D | 0x2029) {
                    cursor += 1;
                }
                if cursor < end {
                    if units[cursor] == 0x000D && cursor + 1 < end && units[cursor + 1] == 0x000A {
                        cursor += 2;
                    } else {
                        cursor += 1;
                    }
                }
                results.push((
                    CFRange {
                        location: token_start as isize,
                        length: (cursor - token_start) as isize,
                    },
                    token_flags_for(&units[token_start..cursor]),
                ));
            }
        }
        // Includes line-break mode (3) and any unrecognized unit flags.
        _ => {
            while cursor < end {
                let token_start = cursor;
                while cursor < end && !unit_char(units[cursor]).is_whitespace() {
                    cursor += 1;
                }
                while cursor < end && unit_char(units[cursor]).is_whitespace() {
                    let is_newline = units[cursor] == b'\n' as u16;
                    cursor += 1;
                    if is_newline {
                        break;
                    }
                }
                results.push((
                    CFRange {
                        location: token_start as isize,
                        length: (cursor - token_start) as isize,
                    },
                    token_flags_for(&units[token_start..cursor]),
                ));
            }
        }
    }
    results
}

fn guess_language(units: &[u16]) -> &'static str {
    for &unit in units {
        if (0x3040..=0x30FF).contains(&unit) {
            return "ja";
        }
        if (0xAC00..=0xD7AF).contains(&unit) {
            return "ko";
        }
        if (0x4E00..=0x9FFF).contains(&unit) {
            return "zh-Hans";
        }
        if (0x0400..=0x04FF).contains(&unit) {
            return "ru";
        }
        if (0x0600..=0x06FF).contains(&unit) {
            return "ar";
        }
        if (0x0590..=0x05FF).contains(&unit) {
            return "he";
        }
    }
    "en"
}

extern "C" fn cf_tokenizer_get_type_id() -> usize {
    *TOKENIZER_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_tokenizer_create(_allocator: usize, text: Id, range: CFRange, options: usize, _locale: Id) -> Id {
    let Some(&class) = TOKENIZER_CLASS.get() else {
        return 0;
    };
    let units = utf16_units(text);
    let tokens = tokenize_units(&units, range, options);
    let object_id = runtime::alloc_instance(class);
    tokenizers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            TokenizerState {
                units,
                tokens,
                current: None,
                options,
            },
        );
    counted::track(object_id, clean_up_tokenizer);
    object_id
}

extern "C" fn cf_tokenizer_set_string(tokenizer: Id, text: Id, range: CFRange) {
    let mut table = tokenizers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get_mut(&tokenizer) else {
        return;
    };
    state.units = utf16_units(text);
    state.tokens = tokenize_units(&state.units, range, state.options);
    state.current = None;
}

extern "C" fn cf_tokenizer_advance_to_next_token(tokenizer: Id) -> usize {
    let mut table = tokenizers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get_mut(&tokenizer) else {
        return TOKEN_NONE;
    };
    let next_index = match state.current {
        None => 0,
        Some(index) => index + 1,
    };
    if next_index < state.tokens.len() {
        state.current = Some(next_index);
        state.tokens[next_index].1
    } else {
        state.current = Some(state.tokens.len());
        TOKEN_NONE
    }
}

extern "C" fn cf_tokenizer_go_to_token_at_index(tokenizer: Id, index: isize) -> usize {
    let mut table = tokenizers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get_mut(&tokenizer) else {
        return TOKEN_NONE;
    };
    let found = state
        .tokens
        .iter()
        .position(|(range, _)| index >= range.location && index < range.location + range.length);
    state.current = found;
    found.map_or(TOKEN_NONE, |position| state.tokens[position].1)
}

extern "C" fn cf_tokenizer_get_current_token_range(tokenizer: Id) -> CFRange {
    let table = tokenizers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get(&tokenizer) else {
        return CFRange {
            location: NOT_FOUND,
            length: 0,
        };
    };
    state.current.and_then(|index| state.tokens.get(index)).map_or(
        CFRange {
            location: NOT_FOUND,
            length: 0,
        },
        |&(range, _)| range,
    )
}

extern "C" fn cf_tokenizer_copy_current_token_attribute(tokenizer: Id, attribute: usize) -> Id {
    let table = tokenizers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get(&tokenizer) else {
        return 0;
    };
    let Some((range, _)) = state.current.and_then(|index| state.tokens.get(index)).copied() else {
        return 0;
    };
    let (start, end) = clamp_range(state.units.len(), range);
    if attribute == ATTRIBUTE_LANGUAGE {
        string::make(guess_language(&state.units[start..end]))
    } else if attribute == ATTRIBUTE_LATIN_TRANSCRIPTION {
        string::make(&String::from_utf16_lossy(&state.units[start..end]))
    } else {
        0
    }
}

extern "C" fn cf_tokenizer_get_current_sub_tokens(
    _tokenizer: Id,
    _ranges: *mut CFRange,
    _max_range_length: isize,
    _derived_sub_tokens: Id,
) -> isize {
    0
}

extern "C" fn cf_tokenizer_copy_best_string_language(text: Id, range: CFRange) -> Id {
    if text == 0 {
        return 0;
    }
    let units = utf16_units(text);
    let (start, end) = clamp_range(units.len(), range);
    if start >= end {
        return 0;
    }
    string::make(guess_language(&units[start..end]))
}
