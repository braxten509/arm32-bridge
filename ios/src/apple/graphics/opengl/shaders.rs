//! GLSL shader source rewriting, compile/link diagnostics, debug markers, and GL error reporting.
//!
//! Used by `super::mod`, `crate::apple::graphics::eagl`, and
//! `crate::apple::core_data::crypto::crypto_tests`. Uses `super::{constants, library}`.
//!
//! Main parts, in order: shader-rewriting and logging constants, saved-source map, public
//! `move_global_initializers` and `check_errors`, sibling C shader and debug-extension entry
//! points, and private `find_main_body` helper.

use super::constants::{COMPILE_STATUS, LINK_STATUS};
use super::library::{
    glCompileShader, glGetError, glGetProgramInfoLog, glGetProgramiv, glGetShaderInfoLog, glGetShaderiv, glLinkProgram,
    glShaderSource, Enum,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const NOT_PLAIN: &[&str] = &[
    "const",
    "uniform",
    "attribute",
    "varying",
    "precision",
    "struct",
    "in",
    "out",
    "return",
];

const INFO_LOG_CAPACITY: usize = 4096;
const MAX_SHOWN_SHADERS: usize = 3;
const MAX_ERROR_CHECKS_PER_CALL: usize = 8;
const MAX_REPORTED_ERRORS: usize = 20;

/// Shader text as provided by the game, kept to log when compilation fails.
static SOURCES: Mutex<Option<HashMap<u32, String>>> = Mutex::new(None);

/// Moves non-constant global variable initializers into the top of `void main()`.
///
/// Apple's GLSL compiler allows global variables to initialize from uniforms, whereas standard
/// OpenGL ES GLSL requires constant expressions there. Declarations inside preprocessor
/// conditionals get a per-declaration `#define` guard so `void main()` only runs the moved
/// assignment when the declaration's own branch was active.
pub fn move_global_initializers(source: &str) -> String {
    let mut depth = 0i32;
    let mut preprocessor_depth = 0usize;
    let mut in_block_comment = false;
    let mut in_macro_continuation = false;
    let mut guard_index = 0usize;
    let mut out = Vec::new();
    let mut moved = Vec::new();
    for line in source.lines() {
        let was_in_block_comment = in_block_comment;
        let code = strip_comments(line, &mut in_block_comment);
        let trimmed = code.trim();
        if in_macro_continuation {
            in_macro_continuation = line.trim_end().ends_with('\\');
            out.push(line.to_string());
            continue;
        }
        if let Some(directive) = trimmed.strip_prefix('#').map(str::trim_start) {
            update_preprocessor_depth(directive, &mut preprocessor_depth);
            in_macro_continuation = line.trim_end().ends_with('\\');
            out.push(line.to_string());
            continue;
        }
        if depth == 0 && trimmed.ends_with(';') && !trimmed.contains('{') {
            let statement = &trimmed[..trimmed.len() - 1];
            if let Some((left, value)) = statement.split_once('=') {
                let words: Vec<&str> = left.split_whitespace().collect();
                let precision = words
                    .iter()
                    .take_while(|word| matches!(**word, "highp" | "mediump" | "lowp"))
                    .count();
                let rest = &words[precision..];
                let plain_name = |word: &str| {
                    word.chars()
                        .next()
                        .is_some_and(|character| character.is_ascii_alphabetic() || character == '_')
                        && word
                            .chars()
                            .all(|character| character.is_ascii_alphanumeric() || character == '_')
                };
                let array_name = |word: &str| {
                    word.split_once('[')
                        .and_then(|(base, tail)| tail.ends_with(']').then_some(base))
                        .is_some_and(plain_name)
                };
                let several = {
                    let mut level = 0i32;
                    value.chars().any(|character| {
                        match character {
                            '(' | '[' => level += 1,
                            ')' | ']' => level -= 1,
                            _ => {}
                        }
                        character == ',' && level == 0
                    })
                };
                let target_name = rest.get(1).copied().and_then(|token| {
                    if plain_name(token) {
                        Some(token)
                    } else if array_name(token) {
                        token.split('[').next()
                    } else {
                        None
                    }
                });
                if let Some(variable) = target_name {
                    if !was_in_block_comment
                        && !in_block_comment
                        && rest.len() == 2
                        && plain_name(rest[0])
                        && !NOT_PLAIN.contains(&rest[0])
                        && !value.trim_start().starts_with('=')
                        && !several
                    {
                        let assignments = if array_name(rest[1]) {
                            expand_array_initializer(variable, value.trim())
                        } else {
                            Some(vec![format!("{variable} = {};", value.trim())])
                        };
                        if let Some(lines) = assignments {
                            out.push(format!("{};", left.trim_end()));
                            let joined = lines.join("\n");
                            if preprocessor_depth > 0 {
                                let guard = format!("GAMEBRIDGE_GLOBAL_INIT_{guard_index}");
                                guard_index += 1;
                                out.push(format!("#define {guard} 1"));
                                moved.push(format!("#ifdef {guard}\n{joined}\n#endif"));
                            } else {
                                moved.push(joined);
                            }
                            continue;
                        }
                    }
                }
            }
        }
        depth += code.matches('{').count() as i32 - code.matches('}').count() as i32;
        out.push(line.to_string());
    }
    let mut text = out.join("\n");
    if moved.is_empty() {
        return source.to_string();
    }
    let positions = find_main_bodies(&text);
    if positions.is_empty() {
        return source.to_string();
    }
    let injection = format!("\n{}\n", moved.join("\n"));
    for position in positions.into_iter().rev() {
        text.insert_str(position, &injection);
    }
    text
}

/// Drains and logs pending GL errors up to a small per-run cap.
pub fn check_errors(when: &str) {
    static REPORTED: AtomicUsize = AtomicUsize::new(0);
    for _ in 0..MAX_ERROR_CHECKS_PER_CALL {
        let error = unsafe { glGetError() };
        if error == 0 {
            return;
        }
        if REPORTED.fetch_add(1, Ordering::Relaxed) < MAX_REPORTED_ERRORS {
            crate::log!("graphics: GL error {error:#x} {when}");
        }
    }
}

pub(super) extern "C" fn shader_source(shader: u32, count: i32, sources: *const *const u8, lengths: *const i32) {
    let mut text = String::new();
    for i in 0..count.max(0) as usize {
        unsafe {
            let part = *sources.add(i);
            if part.is_null() {
                continue;
            }
            let length = if lengths.is_null() { -1 } else { *lengths.add(i) };
            let bytes = if length < 0 {
                std::ffi::CStr::from_ptr(part as *const libc::c_char).to_bytes()
            } else {
                std::slice::from_raw_parts(part, length as usize)
            };
            text.push_str(&String::from_utf8_lossy(bytes));
        }
    }
    let fixed = move_global_initializers(&text);
    let pointer = fixed.as_ptr();
    let length = fixed.len() as i32;
    unsafe { glShaderSource(shader, 1, &pointer, &length) };
    SOURCES
        .lock()
        .unwrap()
        .get_or_insert_with(Default::default)
        .insert(shader, fixed);
}

/// Compiles `shader` and logs the driver info log (plus source for the first failures) on error.
pub(super) extern "C" fn compile_shader(shader: u32) {
    unsafe {
        glCompileShader(shader);
        let mut ok = 0;
        glGetShaderiv(shader, COMPILE_STATUS, &mut ok);
        if ok == 0 {
            let mut text = vec![0u8; INFO_LOG_CAPACITY];
            let mut length = 0;
            glGetShaderInfoLog(shader, text.len() as i32, &mut length, text.as_mut_ptr());
            text.truncate(length.max(0) as usize);
            crate::log!(
                "graphics: shader {shader} did not compile: {}",
                String::from_utf8_lossy(&text).trim()
            );
            static SHOWN: AtomicUsize = AtomicUsize::new(0);
            if SHOWN.fetch_add(1, Ordering::Relaxed) < MAX_SHOWN_SHADERS {
                if let Some(source) = SOURCES
                    .lock()
                    .unwrap()
                    .as_ref()
                    .and_then(|sources| sources.get(&shader).cloned())
                {
                    crate::log!("graphics: shader {shader} text:\n{source}");
                }
            }
        }
    }
}

pub(super) extern "C" fn link_program(program: u32) {
    unsafe {
        glLinkProgram(program);
        let mut ok = 0;
        glGetProgramiv(program, LINK_STATUS, &mut ok);
        if ok == 0 {
            let mut text = vec![0u8; INFO_LOG_CAPACITY];
            let mut length = 0;
            glGetProgramInfoLog(program, text.len() as i32, &mut length, text.as_mut_ptr());
            text.truncate(length.max(0) as usize);
            crate::log!(
                "graphics: program {program} did not link: {}",
                String::from_utf8_lossy(&text).trim()
            );
        }
    }
}

pub(super) extern "C" fn debug_label(_kind: Enum, _object: u32, _length: i32, _label: *const u8) {}

pub(super) extern "C" fn debug_get_label(_kind: Enum, _object: u32, _size: i32, length: *mut i32, label: *mut u8) {
    unsafe {
        if !length.is_null() {
            *length = 0;
        }
        if !label.is_null() {
            *label = 0;
        }
    }
}

pub(super) extern "C" fn debug_marker(_length: i32, _marker: *const u8) {}

pub(super) extern "C" fn debug_pop() {}

/// Expands `type[N](e0, e1, ...)` into per-element assignments for GLSL ES compatibility.
fn expand_array_initializer(name: &str, value: &str) -> Option<Vec<String>> {
    let open = value.find('(')?;
    if !value.ends_with(')') || !value[..open].contains('[') {
        return None;
    }
    let inner = &value[open + 1..value.len() - 1];
    let mut elements = Vec::new();
    let mut level = 0i32;
    let mut start = 0usize;
    for (index, character) in inner.char_indices() {
        match character {
            '(' | '[' => level += 1,
            ')' | ']' => level -= 1,
            ',' if level == 0 => {
                elements.push(inner[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    let tail = inner[start..].trim();
    if !tail.is_empty() {
        elements.push(tail);
    }
    if elements.is_empty() {
        return None;
    }
    Some(
        elements
            .into_iter()
            .enumerate()
            .map(|(index, item)| format!("{name}[{index}] = {item};"))
            .collect(),
    )
}

/// Replaces comment characters with spaces while keeping byte offsets identical to `text`.
fn mask_comments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut masked = vec![b' '; bytes.len()];
    let mut i = 0;
    let mut in_block = false;
    let mut in_line = false;
    while i < bytes.len() {
        if in_line {
            if bytes[i] == b'\n' {
                in_line = false;
                masked[i] = b'\n';
            }
            i += 1;
        } else if in_block {
            if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                in_block = false;
                i += 2;
            } else {
                if bytes[i] == b'\n' {
                    masked[i] = b'\n';
                }
                i += 1;
            }
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            in_line = true;
            i += 2;
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            in_block = true;
            i += 2;
        } else {
            masked[i] = bytes[i];
            i += 1;
        }
    }
    String::from_utf8_lossy(&masked).into_owned()
}

/// Returns the byte offsets immediately after the opening `{` of every `void main()` body.
fn find_main_bodies(text: &str) -> Vec<usize> {
    let clean = mask_comments(text);
    let mut positions = Vec::new();
    let mut from = 0;
    while let Some(found) = clean[from..].find("main") {
        let start = from + found;
        let before = clean[..start].trim_end();
        let void_ok = before.strip_suffix("void").is_some_and(|prefix| {
            prefix
                .chars()
                .next_back()
                .is_none_or(|character| !character.is_ascii_alphanumeric() && character != '_')
        });
        let after = clean[start + 4..].trim_start();
        if void_ok && after.starts_with('(') {
            if let Some(relative_close) = clean[start + 4..].find(')') {
                let close = start + 4 + relative_close;
                if let Some(relative_brace) = clean[close..].find('{') {
                    let brace = close + relative_brace;
                    if clean[close + 1..brace].trim().is_empty() {
                        positions.push(brace + 1);
                    }
                }
            }
        }
        from = start + 4;
    }
    positions
}

fn update_preprocessor_depth(directive: &str, preprocessor_depth: &mut usize) {
    let keyword = directive
        .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
        .next()
        .unwrap_or("");
    match keyword {
        "if" | "ifdef" | "ifndef" => *preprocessor_depth += 1,
        "endif" => *preprocessor_depth = preprocessor_depth.saturating_sub(1),
        _ => {}
    }
}

/// Removes `//` and `/* ... */` comments from one GLSL line while carrying multi-line state.
fn strip_comments(line: &str, in_block_comment: &mut bool) -> String {
    let bytes = line.as_bytes();
    let mut result = String::with_capacity(line.len());
    let mut i = 0;
    while i < bytes.len() {
        if *in_block_comment {
            if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                *in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            break;
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            *in_block_comment = true;
            i += 2;
        } else {
            let character = line[i..].chars().next().unwrap();
            result.push(character);
            i += character.len_utf8();
        }
    }
    result
}
