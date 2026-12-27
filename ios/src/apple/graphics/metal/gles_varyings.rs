//! Brings the values that a vertex shader hands to its fragment shader into agreement.
//!
//! Used by `super::gles_shaders`. Uses `crate::apple::graphics::metal_shaders`.
//!
//! Main parts, in order: `align_varying_interpolation`, `straighten_values`, and the reader of
//! varying declarations.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::apple::graphics::metal_shaders::STRAIGHT_MARK;

/// Rewrites vertex shader `out` varying interpolation qualifiers to agree with the fragment shader.
///
/// Metal chooses interpolation (`flat`, `smooth`, `centroid`, `sample`) in the fragment function,
/// whereas OpenGL ES requires matching qualifiers on both stages at link time.
pub(super) fn align_varying_interpolation(vertex_source: &str, fragment_source: &str) -> String {
    let mut fragment_qualifiers: HashMap<&str, &str> = HashMap::new();
    for line in fragment_source.lines() {
        if let Some((qualifiers, _, name)) = parse_varying_line(line, "in") {
            fragment_qualifiers.insert(name, qualifiers);
        }
    }
    if fragment_qualifiers.is_empty() {
        return vertex_source.to_string();
    }
    let mut output = String::with_capacity(vertex_source.len() + 64);
    for line in vertex_source.lines() {
        if let Some((_, rest, name)) = parse_varying_line(line, "out") {
            if let Some(&fragment_prefix) = fragment_qualifiers.get(name) {
                output.push_str(fragment_prefix);
                output.push_str(rest);
                output.push('\n');
                continue;
            }
        }
        output.push_str(line);
        output.push('\n');
    }
    output
}

/// Finishes the vertex half for the values that the fragment half wants blended straight across the screen.
///
/// GLSL ES always corrects for distance. Each such value is multiplied by the corner's distance after the
/// shader's own work; the fragment half divides by it again (see `straight_value`).
pub(super) fn straighten_values(vertex_source: String, fragment_source: &str) -> String {
    let marked = fragment_source
        .lines()
        .filter_map(|line| line.strip_prefix(STRAIGHT_MARK));
    let written: HashSet<&str> = vertex_source
        .lines()
        .filter_map(|line| parse_varying_line(line, "out").map(|(_, _, name)| name))
        .collect();
    let names: BTreeSet<&str> = marked.filter(|name| written.contains(name)).collect();
    if names.is_empty() {
        return vertex_source;
    }
    let steps: String = names
        .iter()
        .map(|name| format!("    {name} *= gl_Position.w;\n"))
        .collect();
    let mut source = vertex_source.replacen("void main() {", "void gamebridge_corner() {", 1);
    source.push_str(&format!("void main() {{\n    gamebridge_corner();\n{steps}}}\n"));
    source
}

/// Parses a top-level varying declaration (`[qualifiers] <direction> <type> <name>[N];`).
///
/// Returns `(qualifiers_with_trailing_space, slice_starting_at_direction, varying_name)`.
fn parse_varying_line<'a>(line: &'a str, direction: &str) -> Option<(&'a str, &'a str, &'a str)> {
    if line.starts_with([' ', '\t']) {
        return None;
    }
    let trimmed = line.trim_end();
    let without_semicolon = trimmed.strip_suffix(';')?;
    if without_semicolon.contains('(') || without_semicolon.contains('{') {
        return None;
    }
    let mut cursor = 0usize;
    let bytes = without_semicolon.as_bytes();
    while cursor < bytes.len() {
        let word_start = cursor;
        while cursor < bytes.len() && !bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let word = &without_semicolon[word_start..cursor];
        let is_qualifier = matches!(word, "flat" | "smooth" | "centroid" | "sample" | "noperspective");
        if is_qualifier {
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            continue;
        }
        if word != direction {
            return None;
        }
        let qualifiers = &trimmed[..word_start];
        let rest = &trimmed[word_start..];
        let last_word = without_semicolon.split_whitespace().last()?;
        let name = last_word.split('[').next().unwrap_or("");
        if name.is_empty() || name.starts_with("gl_") {
            return None;
        }
        return Some((qualifiers, rest, name));
    }
    None
}
