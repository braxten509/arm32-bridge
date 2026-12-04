//! Scans Rust source files for Objective-C `extern "C" fn` signatures and method registrations.
//!
//! Used by `ios/build/method_types.rs` during the `gamebridge-ios` build script. Uses only the Rust standard
//! library and performs lightweight lexical scanning without a full Rust parser.
//!
//! Main parts, in order: scanner constants, `Signature` and `Registration` types, public entry points
//! (`prepare_source`, `signatures`, `registrations`), and private text-scanning helpers (`strip_comments`,
//! `expand_macros`, `list_variable`, `closing_delimiter`, `split_top_level`, `is_identifier_byte`, `find_word`).

use std::collections::HashMap;

const OPEN_BRACKETS: &[u8] = b"([{";
const CLOSE_BRACKETS: &[u8] = b")]}";
const EXTERN_FUNCTION_KEY: &str = "extern \"C\" fn ";
const MACRO_RULES_KEY: &str = "macro_rules!";
const VARIADIC_MACRO_KEY: &str = "variadic!(";
const CLASS_BINDING_MARKERS: &[&str] = &["define_class(\"", "class_named(\""];
const REGISTRATION_CALLS: &[(&str, bool)] = &[("methods(", false), ("class_methods(", true)];
const OBJECT_CLOSURE_CALLS: &[(&str, bool)] = &[("m(\"", false), ("c(\"", true)];

/// A Rust `extern "C" fn` signature parsed from source text.
#[derive(Clone)]
pub struct Signature {
    /// `(name, Rust type)` of each parameter.
    pub parameters: Vec<(String, String)>,
    pub return_type: String,
}

/// A single Objective-C method registration found in source text.
pub struct Registration {
    pub class_name: Option<String>,
    pub is_class_method: bool,
    pub selector: String,
    pub function: String,
}

/// Parsed `macro_rules!` definitions `(macro name, list of (pattern tokens, body text))`.
pub type MacroList = Vec<(String, Vec<(Vec<String>, String)>)>;

/// Expands both file-local and shared `macro_rules!` definitions so generated functions are visible.
pub fn expand_with_macros(text: &str, shared_macros: &MacroList) -> String {
    let mut macros = collect_macros(text);
    macros.extend(shared_macros.iter().cloned());
    expand_macro_list(text, &macros)
}

/// Every `extern "C" fn` in the text, plus the variadic trampolines (their
/// fixed arguments are those of the function they jump to, minus the list).
pub fn signatures(text: &str) -> HashMap<String, Signature> {
    let mut found = HashMap::new();
    let mut offset = 0;
    while let Some(index) = text[offset..].find(EXTERN_FUNCTION_KEY) {
        let name_start = offset + index + EXTERN_FUNCTION_KEY.len();
        offset = name_start;
        let Some(paren_index) = text[name_start..].find('(').map(|relative| relative + name_start) else {
            break;
        };
        let name = text[name_start..paren_index].trim();
        if name.is_empty() || !name.bytes().all(is_identifier_byte) {
            continue;
        }
        let Some(close_index) = closing_delimiter(text.as_bytes(), paren_index) else {
            continue;
        };
        let parameters = split_top_level(&text[paren_index + 1..close_index - 1])
            .into_iter()
            .map(|parameter| {
                parameter
                    .split_once(':')
                    .map(|(parameter_name, parameter_type)| {
                        (
                            parameter_name.trim().trim_start_matches("mut ").to_string(),
                            parameter_type.trim().to_string(),
                        )
                    })
                    .unwrap_or_default()
            })
            .collect();
        let rest = &text[close_index..];
        let body_end = rest.find(['{', ';']).unwrap_or(rest.len());
        let return_type = rest[..body_end]
            .trim()
            .strip_prefix("->")
            .map(|value| value.trim().to_string())
            .unwrap_or_default();
        found.insert(
            name.to_string(),
            Signature {
                parameters,
                return_type,
            },
        );
    }
    let mut from = 0;
    while let Some(index) = find_word(text, VARIADIC_MACRO_KEY, from) {
        let open_index = index + "variadic!".len();
        let end_index = closing_delimiter(text.as_bytes(), open_index).unwrap_or(text.len());
        let arguments = split_top_level(&text[open_index + 1..end_index - 1]);
        if let [trampoline, _, target] = arguments.as_slice() {
            if let Some(mut signature) = found.get(target.as_str()).cloned() {
                signature.parameters.pop();
                found.insert(trampoline.clone(), signature);
            }
        }
        from = end_index;
    }
    found
}

/// Every method registered with `methods()` or `class_methods()` (plus `NSObject`'s own list).
pub fn registrations(file_name: &str, text: &str) -> Vec<Registration> {
    // let VARIABLE = ...define_class("Name"... / class_named("Name")
    let mut bindings: Vec<(usize, String, Vec<String>)> = Vec::new();
    let mut offset = 0;
    while let Some(index) = find_word(text, "let ", offset) {
        offset = index + 4;
        let rest = &text[offset..];
        let Some(equals_index) = rest.find('=') else {
            break;
        };
        let variable = rest[..equals_index].trim().trim_start_matches("mut ").trim();
        if !variable.bytes().all(is_identifier_byte) || variable.is_empty() {
            continue;
        }
        let statement_end = rest.find(';').unwrap_or(rest.len());
        let right_side = &rest[equals_index + 1..statement_end];
        for marker in CLASS_BINDING_MARKERS {
            if let Some(marker_offset) = right_side.find(marker) {
                let name_start = marker_offset + marker.len();
                if let Some(length) = right_side[name_start..].find('"') {
                    bindings.push((
                        index,
                        variable.to_string(),
                        vec![right_side[name_start..name_start + length].to_string()],
                    ));
                }
                break;
            }
        }
        // class_named(each) inside `for each in ["A", "B"]`: every listed class.
        if let Some(marker_offset) = right_side.find("class_named(") {
            let argument = right_side[marker_offset + "class_named(".len()..]
                .split(')')
                .next()
                .unwrap_or("")
                .trim();
            if !argument.is_empty() && argument.bytes().all(is_identifier_byte) {
                if let Some(loop_offset) = text[..index].rfind(&format!("for {argument} in [")) {
                    let open_index = loop_offset + format!("for {argument} in ").len();
                    if let Some(close_index) = closing_delimiter(text.as_bytes(), open_index) {
                        let names: Vec<String> = split_top_level(&text[open_index + 1..close_index - 1])
                            .into_iter()
                            .filter_map(|quoted| {
                                quoted
                                    .trim()
                                    .strip_prefix('"')
                                    .and_then(|inner| inner.strip_suffix('"'))
                                    .map(String::from)
                            })
                            .collect();
                        if !names.is_empty() {
                            bindings.push((index, variable.to_string(), names));
                        }
                    }
                }
            }
        }
    }
    let classes_at = |variable: &str, position: usize| -> Vec<Option<String>> {
        match bindings
            .iter()
            .filter(|(binding_offset, binding_variable, _)| *binding_offset < position && binding_variable == variable)
            .last()
        {
            Some((_, _, names)) => names.iter().cloned().map(Some).collect(),
            None => vec![None],
        }
    };
    let mut output = Vec::new();
    let append_entries =
        |list_text: &str, class_name: Option<String>, is_class_method: bool, output: &mut Vec<Registration>| {
            for item in split_top_level(list_text) {
                let item = item.trim().trim_start_matches('(').trim_end_matches(')');
                let parts = split_top_level(item);
                if let [selector, function] = parts.as_slice() {
                    if let (Some(selector), Some(function)) = (
                        selector.strip_prefix('"').and_then(|inner| inner.strip_suffix('"')),
                        function.strip_suffix("as usize"),
                    ) {
                        output.push(Registration {
                            class_name: class_name.clone(),
                            is_class_method,
                            selector: selector.to_string(),
                            function: function.trim().to_string(),
                        });
                    }
                }
            }
        };
    for &(word, is_class_method) in REGISTRATION_CALLS {
        let mut from = 0;
        while let Some(index) = find_word(text, word, from) {
            from = index + word.len();
            if !is_class_method && text[..index].ends_with("class_") {
                continue;
            }
            let open_index = index + word.len() - 1;
            let Some(end_index) = closing_delimiter(text.as_bytes(), open_index) else {
                continue;
            };
            let arguments = split_top_level(&text[open_index + 1..end_index - 1]);
            if let [target, list_argument] = arguments.as_slice() {
                for class_name in classes_at(target.trim(), index) {
                    if let Some(slice_body) = list_argument
                        .strip_prefix("&[")
                        .and_then(|inner| inner.strip_suffix(']'))
                    {
                        append_entries(slice_body, class_name, is_class_method, &mut output);
                    } else {
                        let variable_name = list_argument.trim_start_matches('&').trim();
                        for entry in list_variable(text, variable_name, index) {
                            append_entries(&entry, class_name.clone(), is_class_method, &mut output);
                        }
                    }
                }
            }
        }
    }
    if file_name == "object.rs" {
        // NSObject's own methods go through two small closures, m and c.
        for &(word, is_class_method) in OBJECT_CLOSURE_CALLS {
            let mut from = 0;
            while let Some(index) = find_word(text, word, from) {
                let open_index = index + 1;
                let Some(end_index) = closing_delimiter(text.as_bytes(), open_index) else {
                    break;
                };
                append_entries(
                    &format!("({})", &text[open_index + 1..end_index - 1]),
                    Some("NSObject".into()),
                    is_class_method,
                    &mut output,
                );
                from = end_index;
            }
        }
    }
    output
}

/// Replaces comments with spaces, leaving strings and characters alone.
pub fn strip_comments(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i += 2;
                output.push(b' ');
            }
            b'"' => {
                // Raw strings (r"..", r#".."#) are rare here; plain ones are enough.
                output.push(b'"');
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        output.push(bytes[i]);
                        i += 1;
                    }
                    output.push(bytes[i]);
                    i += 1;
                }
                if i < bytes.len() {
                    output.push(b'"');
                    i += 1;
                }
            }
            b'\'' if i + 2 < bytes.len() && (bytes[i + 2] == b'\'' || bytes[i + 1] == b'\\') => {
                // A character literal ('x' or '\n', '\''); lifetimes fall through.
                let start = i;
                i += 1;
                if bytes[i] == b'\\' {
                    i += 2;
                }
                while i < bytes.len() && bytes[i] != b'\'' {
                    i += 1;
                }
                i += 1;
                output.extend_from_slice(&bytes[start..i.min(bytes.len())]);
            }
            byte => {
                output.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&output).into_owned()
}

/// Collects simple `macro_rules!` definitions (fixed argument lists, no repetition).
pub fn collect_macros(text: &str) -> MacroList {
    let mut offset = 0;
    let mut macros: MacroList = Vec::new();
    while let Some(start) = text[offset..].find(MACRO_RULES_KEY).map(|index| index + offset) {
        let name_start = start + MACRO_RULES_KEY.len();
        let brace_index = match text[name_start..].find('{') {
            Some(index) => name_start + index,
            None => break,
        };
        let name = text[name_start..brace_index].trim().to_string();
        let end_index = closing_delimiter(text.as_bytes(), brace_index).unwrap_or(text.len());
        let body = &text[brace_index + 1..end_index - 1];
        let mut arms = Vec::new();
        let mut i = 0;
        let bytes = body.as_bytes();
        while i < bytes.len() {
            if bytes[i] == b'(' {
                let pattern_end = closing_delimiter(bytes, i).unwrap_or(bytes.len());
                let pattern = &body[i + 1..pattern_end - 1];
                let Some(arrow_offset) = body[pattern_end..].find("=>") else {
                    break;
                };
                let open_index =
                    pattern_end + arrow_offset + 2 + body[pattern_end + arrow_offset + 2..].find('{').unwrap_or(0);
                let close_index = closing_delimiter(bytes, open_index).unwrap_or(bytes.len());
                arms.push((
                    split_top_level(pattern),
                    body[open_index + 1..close_index - 1].to_string(),
                ));
                i = close_index;
            } else {
                i += 1;
            }
        }
        macros.push((name, arms));
        offset = end_index;
    }
    macros
}

/// Appends expansions of `macros` found in `text` so generated `extern "C" fn` signatures are visible.
fn expand_macro_list(text: &str, macros: &MacroList) -> String {
    let mut output = text.to_string();
    for (name, arms) in macros {
        let call_prefix = format!("{name}!(");
        let mut from = 0;
        while let Some(found) = find_word(text, &call_prefix, from) {
            let open_index = found + call_prefix.len() - 1;
            let end_index = closing_delimiter(text.as_bytes(), open_index).unwrap_or(text.len());
            let arguments = split_top_level(&text[open_index + 1..end_index - 1]);
            for (pattern, body) in arms {
                if pattern.len() != arguments.len() {
                    continue;
                }
                let mut variables: Vec<(String, String)> = Vec::new();
                let matched = pattern.iter().zip(&arguments).all(|(pattern_item, argument_item)| {
                    match pattern_item.strip_prefix('$') {
                        Some(variable_spec) => {
                            let variable_name = variable_spec.split(':').next().unwrap().trim();
                            variables.push((format!("${variable_name}"), argument_item.clone()));
                            true
                        }
                        None => pattern_item.trim() == argument_item.trim(),
                    }
                });
                if matched {
                    variables.sort_by_key(|(variable_name, _)| std::cmp::Reverse(variable_name.len()));
                    let mut expanded = body.clone();
                    for (variable_name, value) in &variables {
                        expanded = expanded.replace(variable_name, value);
                    }
                    output.push('\n');
                    output.push_str(&expanded);
                    break;
                }
            }
            from = end_index;
        }
    }
    output
}

/// The entries of a method list held in a variable: its `let` (the last one
/// before `before`) plus `name.push((..))` calls after it, including pushes in
/// `for each in ["a", "b"]` loops. Each entry comes back as "(selector, function as usize)".
fn list_variable(text: &str, name: &str, before: usize) -> Vec<String> {
    let mut entries = Vec::new();
    if name.is_empty() || !name.bytes().all(is_identifier_byte) {
        return entries;
    }
    let mut binding = None;
    for pattern in [format!("let mut {name}"), format!("let {name}")] {
        let mut from = 0;
        while let Some(i) = find_word(text, &pattern, from).filter(|&i| i < before) {
            let after_byte = text.as_bytes().get(i + pattern.len()).copied().unwrap_or(b' ');
            if !is_identifier_byte(after_byte) && binding.map(|previous| i > previous).unwrap_or(true) {
                binding = Some(i);
            }
            from = i + pattern.len();
        }
    }
    let Some(start) = binding else {
        return entries;
    };
    let statement_end = text[start..]
        .find(';')
        .map(|relative| start + relative)
        .unwrap_or(before);
    if let Some(equals_index) = text[start..statement_end].find('=').map(|relative| start + relative) {
        if let Some(open_index) = text[equals_index..statement_end]
            .find('[')
            .map(|relative| equals_index + relative)
        {
            if let Some(close_index) = closing_delimiter(text.as_bytes(), open_index) {
                entries.push(text[open_index + 1..close_index - 1].to_string());
            }
        }
    }
    let push_prefix = format!("{name}.push(");
    let mut from = statement_end;
    while let Some(i) = text[from..before].find(&push_prefix).map(|relative| from + relative) {
        let open_index = i + push_prefix.len() - 1;
        let Some(end_index) = closing_delimiter(text.as_bytes(), open_index) else {
            break;
        };
        let tuple_text = text[open_index + 1..end_index - 1]
            .trim()
            .trim_start_matches('(')
            .trim_end_matches(')');
        if let [selector, function] = split_top_level(tuple_text).as_slice() {
            if selector.starts_with('"') {
                entries.push(format!("({selector}, {function})"));
            } else if let Some(loop_offset) = text[..i].rfind(&format!("for {selector} in [")) {
                let open_index = loop_offset + format!("for {selector} in ").len();
                if let Some(close_index) = closing_delimiter(text.as_bytes(), open_index) {
                    for each in split_top_level(&text[open_index + 1..close_index - 1]) {
                        entries.push(format!("({each}, {function})"));
                    }
                }
            }
        }
        from = end_index;
    }
    entries
}

/// The index just after the bracket that closes the one at `open_index`.
fn closing_delimiter(text: &[u8], open_index: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut i = open_index;
    let mut in_string = false;
    while i < text.len() {
        let byte = text[i];
        if in_string {
            if byte == b'\\' {
                i += 1;
            } else if byte == b'"' {
                in_string = false;
            }
        } else {
            match byte {
                // Character literals such as '(' or '"' (lifetimes have no closing quote).
                b'\'' if text.get(i + 2) == Some(&b'\'') => i += 2,
                b'\'' if text.get(i + 1) == Some(&b'\\') && text.get(i + 3) == Some(&b'\'') => i += 3,
                b'"' => in_string = true,
                opening if OPEN_BRACKETS.contains(&opening) => depth += 1,
                closing if CLOSE_BRACKETS.contains(&closing) => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i + 1);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

/// Splits on commas outside brackets and strings.
fn split_top_level(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut angle_depth = 0i32;
    let mut in_string = false;
    let mut current = String::new();
    let mut previous = ' ';
    for character in text.chars() {
        if in_string {
            current.push(character);
            if character == '"' && previous != '\\' {
                in_string = false;
            }
            previous = if previous == '\\' && character == '\\' {
                ' '
            } else {
                character
            };
            continue;
        }
        match character {
            '"' => in_string = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '<' => angle_depth += 1,
            '>' if previous != '-' && angle_depth > 0 => angle_depth -= 1,
            ',' if depth == 0 && angle_depth == 0 => {
                parts.push(current.trim().to_string());
                current.clear();
                previous = character;
                continue;
            }
            _ => {}
        }
        current.push(character);
        previous = character;
    }
    if !current.trim().is_empty() {
        parts.push(current.trim().to_string());
    }
    parts
}

fn is_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Finds `word` as a whole word (or path end) at or after `from`.
fn find_word(text: &str, word: &str, from: usize) -> Option<usize> {
    let mut offset = from;
    while let Some(found) = text[offset..].find(word) {
        let start = offset + found;
        let before_ok = start == 0 || !is_identifier_byte(text.as_bytes()[start - 1]);
        if before_ok {
            return Some(start);
        }
        offset = start + word.len();
    }
    None
}
