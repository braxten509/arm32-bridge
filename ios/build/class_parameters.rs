//! Resolves class arguments passed to Objective-C registration helpers.
//!
//! The source scanner uses these bindings to label method registrations inside helper bodies.
//! This pass indexes Rust functions by module, then matches call arguments to their parameter positions.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

use super::source_scope::{identifier, SourceScope};
use super::{class_bindings, closing_delimiter, find_word, is_identifier_byte, local_binding, split_top_level};

pub(crate) type ClassParameters = Vec<(Range<usize>, HashMap<String, Vec<String>>)>;

struct Parameter {
    file: usize,
    scope: usize,
    name: String,
}

struct Function<'source> {
    name: &'source str,
    body: Range<usize>,
    parameters: Vec<(usize, String)>,
    returns_class: bool,
}

/// Collects the known classes for each helper body, in source file order.
pub(crate) fn resolve(files: &[PathBuf], sources: &[(String, String)]) -> Vec<ClassParameters> {
    let modules: Vec<_> = files.iter().map(|path| module_path(path)).collect();
    let known_modules: HashSet<_> = modules.iter().map(String::as_str).collect();
    let scopes: Vec<_> = sources.iter().map(|(_, text)| SourceScope::new(text)).collect();
    let functions: Vec<_> = scopes.iter().map(|scope| functions(&scope.code)).collect();
    let imports: Vec<_> = scopes
        .iter()
        .zip(&modules)
        .map(|(scope, module)| imports(scope, module))
        .collect();
    let mut targets = HashMap::new();
    let mut returned_classes = HashMap::new();
    let mut bindings: Vec<_> = sources
        .iter()
        .zip(&scopes)
        .map(|((_, text), scope)| class_bindings(text, scope))
        .collect();
    let mut output: Vec<ClassParameters> = Vec::new();

    for (file, definitions) in functions.iter().enumerate() {
        let mut parameters = Vec::new();
        for (index, function) in definitions.iter().enumerate() {
            let path = format!("{}::{}", modules[file], function.name);
            if function.returns_class {
                let body = &scopes[file].code[function.body.clone()];
                let tail = body.trim_end().rsplit([';', '}']).next().unwrap_or("").trim();
                if let Some(binding) = local_binding(&bindings[file], &function.body, tail, function.body.end - 1) {
                    returned_classes.insert(path.clone(), binding.classes.clone());
                }
            }
            parameters.push((function.body.clone(), HashMap::new()));
            if !function.parameters.is_empty() {
                targets
                    .entry(path)
                    .and_modify(|entry| *entry = None)
                    .or_insert(Some((file, index)));
            }
        }
        output.push(parameters);
    }

    let mut forwarded = Vec::new();
    for (file, ((_, text), scope)) in sources.iter().zip(&scopes).enumerate() {
        let module = &modules[file];
        // Support a local binding initialized by a helper that returns a named class.
        for binding in &mut bindings[file] {
            if binding.classes.is_empty() {
                if let Some((callee, _)) = binding.initializer.trim().split_once('(') {
                    if let Some(path) = resolve_path(
                        module,
                        callee.trim(),
                        &imports[file],
                        &known_modules,
                        binding.visible.start,
                    ) {
                        if let Some(classes) = returned_classes.get(&path) {
                            binding.classes.clone_from(classes);
                        }
                    }
                }
            }
        }

        for (open, _) in scope.code.match_indices('(') {
            let prefix = scope.code[..open].trim_end();
            let position = prefix
                .bytes()
                .rposition(|byte| !is_identifier_byte(byte) && byte != b':')
                .map_or(0, |boundary| boundary + 1);
            let callee = &prefix[position..];
            let before = prefix[..position].trim_end();
            if before.ends_with('.') || before.split_whitespace().next_back() == Some("fn") {
                continue;
            }
            let Some(path) = resolve_path(module, callee, &imports[file], &known_modules, position) else {
                continue;
            };
            let Some(&Some((target_file, target_scope))) = targets.get(&path) else {
                continue;
            };
            let Some(caller_scope) = functions[file]
                .iter()
                .rposition(|function| function.body.contains(&position))
            else {
                continue;
            };
            let caller = &functions[file][caller_scope];
            if identifier(callee)
                && (local_binding(&bindings[file], &caller.body, callee, position).is_some()
                    || caller.parameters.iter().any(|(_, parameter)| parameter == callee))
            {
                continue;
            }
            let target = &functions[target_file][target_scope];
            let Some(close) = closing_delimiter(scope.code.as_bytes(), open) else {
                continue;
            };
            let arguments = split_top_level(&text[open + 1..close - 1]);
            for (index, parameter) in &target.parameters {
                let Some(argument) = arguments.get(*index).filter(|argument| identifier(argument)) else {
                    continue;
                };
                if let Some(binding) = local_binding(&bindings[file], &caller.body, argument, position) {
                    append_classes(&mut output[target_file][target_scope].1, parameter, &binding.classes);
                } else if caller.parameters.iter().any(|(_, name)| name == argument) {
                    forwarded.push((
                        Parameter {
                            file,
                            scope: caller_scope,
                            name: argument.clone(),
                        },
                        Parameter {
                            file: target_file,
                            scope: target_scope,
                            name: parameter.clone(),
                        },
                    ));
                }
            }
        }
    }

    // Forward classes through calls that pass a parameter on to another helper.
    loop {
        let mut changed = false;
        for (caller, callee) in &forwarded {
            if let Some(classes) = output[caller.file][caller.scope].1.get(&caller.name).cloned() {
                changed |= append_classes(&mut output[callee.file][callee.scope].1, &callee.name, &classes);
            }
        }
        if !changed {
            return output;
        }
    }
}

/// Adds each class once and reports whether any new classes were found.
fn append_classes(bindings: &mut HashMap<String, Vec<String>>, parameter: &str, classes: &[String]) -> bool {
    if classes.is_empty() {
        return false;
    }
    let names = bindings.entry(parameter.to_string()).or_default();
    let previous = names.len();
    for class in classes {
        if !names.contains(class) {
            names.push(class.clone());
        }
    }
    names.len() != previous
}

/// Finds plain function definitions and keeps the positions of their `Class` parameters.
fn functions(text: &str) -> Vec<Function<'_>> {
    let mut output = Vec::new();
    let mut offset = 0;
    while let Some(position) = find_word(text, "fn ", offset) {
        offset = position + "fn ".len();
        let rest = &text[offset..];
        let name_end = rest.bytes().take_while(|&byte| is_identifier_byte(byte)).count();
        let mut signature = rest[name_end..].trim_start();
        if signature.starts_with('<') {
            let Some(end) = signature.find('>') else {
                continue;
            };
            signature = signature[end + 1..].trim_start();
        }
        if name_end == 0 || !signature.starts_with('(') {
            continue;
        }
        let open = text.len() - signature.len();
        let Some(close) = closing_delimiter(text.as_bytes(), open) else {
            continue;
        };
        let Some(body) = text[close..].find(['{', ';']).map(|index| index + close) else {
            continue;
        };
        if text.as_bytes()[body] != b'{' {
            continue;
        }
        let Some(end) = closing_delimiter(text.as_bytes(), body) else {
            continue;
        };
        let parameters = split_top_level(&text[open + 1..close - 1])
            .into_iter()
            .enumerate()
            .filter_map(|(index, parameter)| {
                let (name, kind) = parameter.split_once(':')?;
                (kind.trim().rsplit("::").next() == Some("Class"))
                    .then(|| (index, name.trim().trim_start_matches("mut ").to_string()))
            })
            .collect();
        output.push(Function {
            name: &rest[..name_end],
            body: body + 1..end - 1,
            parameters,
            returns_class: text[close..body]
                .trim()
                .strip_prefix("->")
                .is_some_and(|kind| kind.trim() == "Class"),
        });
    }
    output
}

/// Turns a Rust filename into its module path relative to the crate root.
fn module_path(path: &Path) -> String {
    let mut parts: Vec<_> = path
        .strip_prefix("src")
        .unwrap_or(path)
        .parent()
        .unwrap()
        .iter()
        .map(|part| part.to_string_lossy())
        .collect();
    if let Some(stem) = path.file_stem().filter(|stem| *stem != "mod") {
        parts.push(stem.to_string_lossy());
    }
    parts.join("::")
}

fn qualify(module: &str, path: &str) -> String {
    if let Some(absolute) = path.strip_prefix("crate::") {
        return absolute.to_string();
    }
    let mut module = module;
    let mut path = path.strip_prefix("self::").unwrap_or(path);
    while let Some(relative) = path.strip_prefix("super::") {
        module = parent(module);
        path = relative;
    }
    format!("{module}::{path}")
}

fn parent(module: &str) -> &str {
    module.rsplit_once("::").map_or("", |(parent, _)| parent)
}

struct Import {
    name: String,
    path: String,
    scope: Range<usize>,
}

/// Expands explicit imports in their lexical scope, including grouped imports and aliases.
fn imports(source: &SourceScope, module: &str) -> Vec<Import> {
    let mut imports = Vec::new();
    let mut offset = 0;
    while let Some(position) = find_word(&source.code, "use ", offset) {
        offset = position + "use ".len();
        let Some(end) = source.terminator(offset, b";") else {
            continue;
        };
        let scope = source.block(position);
        collect_imports(module, "", &source.code[offset..end], &scope, &mut imports);
    }
    imports
}

fn collect_imports(module: &str, prefix: &str, tree: &str, scope: &Range<usize>, imports: &mut Vec<Import>) {
    let tree = tree.trim();
    if let Some((path, group)) = tree.split_once('{') {
        let Some(group) = group.strip_suffix('}') else {
            return;
        };
        let prefix = format!("{prefix}{}", path.trim());
        for item in split_top_level(group) {
            collect_imports(module, &prefix, &item, scope, imports);
        }
        return;
    }
    let words: Vec<_> = tree.split_whitespace().collect();
    let (path, alias) = match words.as_slice() {
        [path] => (*path, None),
        [path, "as", alias] => (*path, Some(*alias)),
        _ => return,
    };
    if path == "*" {
        return;
    }
    let path = if path == "self" && !prefix.is_empty() {
        prefix.trim_end_matches("::").to_string()
    } else {
        format!("{prefix}{path}")
    };
    let name = alias.unwrap_or_else(|| path.rsplit("::").next().unwrap_or(""));
    if !identifier(name) {
        return;
    }
    // Rust 2018 use paths without an explicit relative prefix start at the crate root.
    let absolute = if matches!(path.split("::").next(), Some("crate" | "self" | "super")) {
        qualify(module, &path)
    } else {
        path.trim_start_matches("::").to_string()
    };
    imports.push(Import {
        name: name.to_string(),
        path: absolute,
        scope: scope.clone(),
    });
}

/// Resolves explicit imports before looking in the caller's own module.
fn resolve_path(
    module: &str,
    path: &str,
    imports: &[Import],
    known_modules: &HashSet<&str>,
    position: usize,
) -> Option<String> {
    let (first, rest) = path.split_once("::").unwrap_or((path, ""));
    if !path.split("::").all(identifier) {
        return None;
    }
    if matches!(first, "crate" | "self" | "super") {
        return Some(qualify(module, path));
    }
    let mut matching: Vec<_> = imports
        .iter()
        .filter(|entry| entry.name == first && entry.scope.contains(&position))
        .collect();
    matching.sort_by_key(|entry| entry.scope.len());
    if let Some(entry) = matching.first() {
        // Rust permits a value re-export to share the name of a module in the same scope.
        if !rest.is_empty() && entry.scope.start == 0 && known_modules.contains(qualify(module, first).as_str()) {
            return Some(qualify(module, path));
        }
        if matching.get(1).is_some_and(|other| other.scope == entry.scope) {
            return None;
        }
        return Some(if rest.is_empty() {
            entry.path.clone()
        } else {
            format!("{}::{rest}", entry.path)
        });
    }
    Some(qualify(module, path))
}
