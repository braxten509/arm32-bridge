//! Metal Shading Language (MSL) C-style preprocessor for comments, conditionals, and macros.
//!
//! Used by `compile_msl` in `metal_shaders/mod.rs` before lexing and parsing MSL source strings.
//! Handles `#define` (object and function-like), `#undef`, `#ifdef`/`#ifndef`/`#if`/`#elif`/
//! `#else`/`#endif`, comment stripping, `#include`/`#pragma` removal, and `using namespace metal;`.
//!
//! Main parts, in order: macro limits, `MacroDefinition` and conditional stack types,
//! `preprocess_msl`, comment stripping, macro expansion, and `#if` conditions (evaluated by
//! `msl_condition`).

use std::collections::{HashMap, HashSet};

use super::msl_condition::evaluate;

const MAX_MACRO_EXPANSION_DEPTH: usize = 32;
/// Most text all macro expansions together may produce, so doubling macros cannot fill memory.
const MAX_EXPANDED_BYTES: usize = 4 * 1024 * 1024;
/// Most source lines one macro call may span.
const MAX_CALL_LINES: usize = 64;
/// The name the arguments under `...` go by.
const VARIADIC: &str = "__VA_ARGS__";

#[derive(Clone, Debug)]
struct MacroDefinition {
    parameters: Option<Vec<String>>,
    body: String,
}

#[derive(Clone, Copy, Debug)]
struct ConditionalFrame {
    parent_active: bool,
    branch_taken: bool,
    currently_active: bool,
}

/// Preprocesses Metal Shading Language source code with caller-provided `#define` pairs.
pub(crate) fn preprocess_msl(source: &str, defines: &[(String, String)]) -> Result<String, String> {
    let stripped = strip_comments(source);
    let logical_lines = join_continuations(&stripped);

    let mut macros: HashMap<String, MacroDefinition> = HashMap::new();
    macros.insert(
        "__METAL_VERSION__".to_string(),
        MacroDefinition {
            parameters: None,
            body: "220".to_string(),
        },
    );
    for (name, value) in defines {
        macros.insert(
            name.clone(),
            MacroDefinition {
                parameters: None,
                body: value.clone(),
            },
        );
    }

    let mut stack: Vec<ConditionalFrame> = Vec::new();
    let mut output = String::with_capacity(source.len());
    let mut function_macro_count = 0usize;

    let mut lines = logical_lines.into_iter().peekable();
    while let Some(mut line) = lines.next() {
        let trimmed = line.trim();
        if let Some(directive) = trimmed.strip_prefix('#') {
            handle_directive(directive.trim(), &mut macros, &mut stack, &mut function_macro_count)?;
            output.push('\n');
            continue;
        }
        if !is_active(&stack) {
            output.push('\n');
            continue;
        }
        if trimmed == "using namespace metal;" {
            output.push('\n');
            continue;
        }
        let mut joined = 0;
        while function_macro_count > 0 && joined < MAX_CALL_LINES && has_open_macro_call(&line, &macros) {
            let Some(next) = lines.next_if(|next| !next.trim_start().starts_with('#')) else {
                break;
            };
            line.push(' ');
            line.push_str(&next);
            joined += 1;
        }
        let expanded = expand_macros(&line, &macros, &HashSet::new(), 0);
        output.push_str(&expanded);
        for _ in 0..=joined {
            output.push('\n');
        }
        if output.len() > MAX_EXPANDED_BYTES {
            return Err("MSL macros expand to too much text".to_string());
        }
    }

    if !stack.is_empty() {
        return Err("unterminated #if/#ifdef conditional in MSL source".to_string());
    }
    Ok(output)
}

fn is_active(stack: &[ConditionalFrame]) -> bool {
    stack.last().is_none_or(|frame| frame.currently_active)
}

fn strip_comments(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut output = String::with_capacity(source.len());
    let mut index = 0usize;
    let mut in_string = false;

    while index < bytes.len() {
        let current = bytes[index];
        if in_string {
            output.push(current as char);
            if current == b'\\' && index + 1 < bytes.len() {
                output.push(bytes[index + 1] as char);
                index += 2;
                continue;
            }
            if current == b'"' {
                in_string = false;
            }
            index += 1;
            continue;
        }
        if current == b'"' {
            in_string = true;
            output.push('"');
            index += 1;
            continue;
        }
        if current == b'/' && index + 1 < bytes.len() && bytes[index + 1] == b'/' {
            index += 2;
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if current == b'/' && index + 1 < bytes.len() && bytes[index + 1] == b'*' {
            index += 2;
            while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/') {
                if bytes[index] == b'\n' {
                    output.push('\n');
                }
                index += 1;
            }
            index = (index + 2).min(bytes.len());
            output.push(' ');
            continue;
        }
        output.push(current as char);
        index += 1;
    }
    output
}

fn join_continuations(source: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut pending = String::new();
    for raw_line in source.lines() {
        let trimmed_end = raw_line.trim_end_matches('\r');
        if let Some(without_slash) = trimmed_end.strip_suffix('\\') {
            pending.push_str(without_slash);
        } else if pending.is_empty() {
            result.push(trimmed_end.to_string());
        } else {
            pending.push_str(trimmed_end);
            result.push(std::mem::take(&mut pending));
        }
    }
    if !pending.is_empty() {
        result.push(pending);
    }
    result
}

fn handle_directive(
    directive: &str,
    macros: &mut HashMap<String, MacroDefinition>,
    stack: &mut Vec<ConditionalFrame>,
    function_macro_count: &mut usize,
) -> Result<(), String> {
    let (keyword, rest) = split_first_word(directive);
    match keyword {
        "include" | "pragma" | "line" | "warning" => Ok(()),
        "error" => {
            if is_active(stack) {
                Err(format!("MSL preprocessor #error: {rest}"))
            } else {
                Ok(())
            }
        }
        "define" => {
            if is_active(stack) {
                parse_define(rest, macros, function_macro_count);
            }
            Ok(())
        }
        "undef" => {
            if is_active(stack) {
                let (name, _) = split_first_word(rest);
                if let Some(removed) = macros.remove(name) {
                    if removed.parameters.is_some() {
                        *function_macro_count = function_macro_count.saturating_sub(1);
                    }
                }
            }
            Ok(())
        }
        "ifdef" => {
            let parent_active = is_active(stack);
            let (name, _) = split_first_word(rest);
            let condition = parent_active && macros.contains_key(name);
            stack.push(ConditionalFrame {
                parent_active,
                branch_taken: condition,
                currently_active: condition,
            });
            Ok(())
        }
        "ifndef" => {
            let parent_active = is_active(stack);
            let (name, _) = split_first_word(rest);
            let condition = parent_active && !macros.contains_key(name);
            stack.push(ConditionalFrame {
                parent_active,
                branch_taken: condition,
                currently_active: condition,
            });
            Ok(())
        }
        "if" => {
            let parent_active = is_active(stack);
            let condition = parent_active && eval_preprocessor_condition(rest, macros)?;
            stack.push(ConditionalFrame {
                parent_active,
                branch_taken: condition,
                currently_active: condition,
            });
            Ok(())
        }
        "elif" => {
            let frame = stack
                .last_mut()
                .ok_or_else(|| "unexpected #elif without matching #if".to_string())?;
            if !frame.parent_active || frame.branch_taken {
                frame.currently_active = false;
            } else {
                let condition = eval_preprocessor_condition(rest, macros)?;
                frame.currently_active = condition;
                frame.branch_taken = condition;
            }
            Ok(())
        }
        "else" => {
            let frame = stack
                .last_mut()
                .ok_or_else(|| "unexpected #else without matching #if".to_string())?;
            frame.currently_active = frame.parent_active && !frame.branch_taken;
            frame.branch_taken = true;
            Ok(())
        }
        "endif" => {
            stack
                .pop()
                .ok_or_else(|| "unexpected #endif without matching #if".to_string())?;
            Ok(())
        }
        _ => Ok(()),
    }
}

fn parse_define(rest: &str, macros: &mut HashMap<String, MacroDefinition>, function_macro_count: &mut usize) {
    let trimmed = rest.trim_start();
    let bytes = trimmed.as_bytes();
    let mut end = 0usize;
    while end < bytes.len() && is_ident_continue(bytes[end]) {
        end += 1;
    }
    if end == 0 {
        return;
    }
    let name = trimmed[..end].to_string();
    let remainder = &trimmed[end..];
    if let Some(after_open) = remainder.strip_prefix('(') {
        if let Some(close_index) = after_open.find(')') {
            let parameter_list = &after_open[..close_index];
            let parameters: Vec<String> = parameter_list
                .split(',')
                .map(|part| match part.trim() {
                    "..." => VARIADIC.to_string(),
                    named => named.to_string(),
                })
                .filter(|part| !part.is_empty())
                .collect();
            let body = after_open[close_index + 1..].trim().to_string();
            let previous = macros.insert(
                name,
                MacroDefinition {
                    parameters: Some(parameters),
                    body,
                },
            );
            if previous.is_none_or(|item| item.parameters.is_none()) {
                *function_macro_count += 1;
            }
            return;
        }
    }
    let previous = macros.insert(
        name,
        MacroDefinition {
            parameters: None,
            body: remainder.trim().to_string(),
        },
    );
    if previous.is_some_and(|item| item.parameters.is_some()) {
        *function_macro_count = function_macro_count.saturating_sub(1);
    }
}

fn expand_macros(
    input: &str,
    macros: &HashMap<String, MacroDefinition>,
    active_names: &HashSet<String>,
    depth: usize,
) -> String {
    if depth >= MAX_MACRO_EXPANSION_DEPTH || macros.is_empty() || input.len() > MAX_EXPANDED_BYTES {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut output = String::with_capacity(input.len());
    let mut index = 0usize;

    while index < bytes.len() && output.len() <= MAX_EXPANDED_BYTES {
        if bytes[index] == b'"' {
            let start = index;
            index += 1;
            while index < bytes.len() {
                if bytes[index] == b'\\' && index + 1 < bytes.len() {
                    index += 2;
                    continue;
                }
                let done = bytes[index] == b'"';
                index += 1;
                if done {
                    break;
                }
            }
            output.push_str(&input[start..index]);
            continue;
        }
        if is_ident_start(bytes[index]) {
            let start = index;
            index += 1;
            while index < bytes.len() && is_ident_continue(bytes[index]) {
                index += 1;
            }
            let ident = &input[start..index];
            if !active_names.contains(ident) {
                if let Some(definition) = macros.get(ident) {
                    if let Some(parameters) = &definition.parameters {
                        if let Some((arguments, after_call)) = parse_macro_call_arguments(input, index) {
                            let mut arguments: Vec<String> = arguments
                                .iter()
                                .map(|argument| expand_macros(argument, macros, active_names, depth + 1))
                                .collect();
                            gather_rest(parameters, &mut arguments);
                            let substituted = substitute_macro_body(&definition.body, parameters, &arguments);
                            let mut next_active = active_names.clone();
                            next_active.insert(ident.to_string());
                            let expanded = expand_macros(&substituted, macros, &next_active, depth + 1);
                            output.push_str(&expanded);
                            index = after_call;
                            continue;
                        }
                    } else {
                        let mut next_active = active_names.clone();
                        next_active.insert(ident.to_string());
                        let expanded = expand_macros(&definition.body, macros, &next_active, depth + 1);
                        output.push_str(&expanded);
                        continue;
                    }
                }
            }
            output.push_str(ident);
            continue;
        }
        output.push(bytes[index] as char);
        index += 1;
    }
    output
}

/// For a macro that ends in `...`, makes one argument of all those it stands for, even of none.
fn gather_rest(parameters: &[String], arguments: &mut Vec<String>) {
    if parameters.last().is_some_and(|last| last == VARIADIC) {
        let named = (parameters.len() - 1).min(arguments.len());
        let rest = arguments.split_off(named).join(", ");
        arguments.resize(parameters.len() - 1, String::new());
        arguments.push(rest);
    }
}

/// Whether a line starts a function-like macro call that its parentheses do not finish.
fn has_open_macro_call(line: &str, macros: &HashMap<String, MacroDefinition>) -> bool {
    let bytes = line.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if is_ident_start(bytes[index]) {
            let start = index;
            index += 1;
            while index < bytes.len() && is_ident_continue(bytes[index]) {
                index += 1;
            }
            let word = &line[start..index];
            if macros
                .get(word)
                .is_some_and(|definition| definition.parameters.is_some())
            {
                let rest = &line[index..];
                if rest.trim_start().starts_with('(') && parse_macro_call_arguments(rest, 0).is_none() {
                    return true;
                }
            }
        } else {
            index += 1;
        }
    }
    false
}

fn parse_macro_call_arguments(input: &str, start_after_name: usize) -> Option<(Vec<String>, usize)> {
    let bytes = input.as_bytes();
    let mut cursor = start_after_name;
    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    if cursor >= bytes.len() || bytes[cursor] != b'(' {
        return None;
    }
    cursor += 1;
    let mut arguments = Vec::new();
    let mut argument_start = cursor;
    let mut depth = 1usize;

    while cursor < bytes.len() && depth > 0 {
        match bytes[cursor] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    let piece = input[argument_start..cursor].trim();
                    if !piece.is_empty() || !arguments.is_empty() {
                        arguments.push(piece.to_string());
                    }
                    return Some((arguments, cursor + 1));
                }
            }
            b',' if depth == 1 => {
                arguments.push(input[argument_start..cursor].trim().to_string());
                argument_start = cursor + 1;
            }
            _ => {}
        }
        cursor += 1;
    }
    None
}

fn substitute_macro_body(body: &str, parameters: &[String], arguments: &[String]) -> String {
    // `a ## b` glues its neighbours into one word.
    let body = body.split("##").map(str::trim).collect::<Vec<_>>().join("\u{1}");
    let bytes = body.as_bytes();
    let mut output = String::with_capacity(body.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if is_ident_start(bytes[index]) {
            let start = index;
            index += 1;
            while index < bytes.len() && is_ident_continue(bytes[index]) {
                index += 1;
            }
            let ident = &body[start..index];
            if let Some(position) = parameters.iter().position(|parameter| parameter == ident) {
                if let Some(argument) = arguments.get(position) {
                    output.push_str(argument);
                    continue;
                }
            }
            output.push_str(ident);
        } else {
            if bytes[index] != 1 {
                output.push(bytes[index] as char);
            }
            index += 1;
        }
    }
    output
}

fn eval_preprocessor_condition(expression: &str, macros: &HashMap<String, MacroDefinition>) -> Result<bool, String> {
    let with_defined = replace_defined_operators(expression, macros);
    evaluate(&expand_macros(&with_defined, macros, &HashSet::new(), 0))
}

fn replace_defined_operators(input: &str, macros: &HashMap<String, MacroDefinition>) -> String {
    let bytes = input.as_bytes();
    let mut output = String::with_capacity(input.len());
    let mut index = 0usize;

    while index < bytes.len() {
        if is_ident_start(bytes[index]) {
            let start = index;
            index += 1;
            while index < bytes.len() && is_ident_continue(bytes[index]) {
                index += 1;
            }
            let word = &input[start..index];
            if word == "defined" {
                while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                    index += 1;
                }
                let has_paren = index < bytes.len() && bytes[index] == b'(';
                if has_paren {
                    index += 1;
                    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                        index += 1;
                    }
                }
                let name_start = index;
                while index < bytes.len() && is_ident_continue(bytes[index]) {
                    index += 1;
                }
                let name = &input[name_start..index];
                if has_paren {
                    while index < bytes.len() && bytes[index] != b')' {
                        index += 1;
                    }
                    if index < bytes.len() {
                        index += 1;
                    }
                }
                output.push_str(if macros.contains_key(name) { "1" } else { "0" });
                continue;
            }
            output.push_str(word);
        } else {
            output.push(bytes[index] as char);
            index += 1;
        }
    }
    output
}

fn split_first_word(input: &str) -> (&str, &str) {
    let trimmed = input.trim_start();
    match trimmed.find(|character: char| character.is_ascii_whitespace()) {
        Some(split) => (&trimmed[..split], trimmed[split..].trim_start()),
        None => (trimmed, ""),
    }
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}
