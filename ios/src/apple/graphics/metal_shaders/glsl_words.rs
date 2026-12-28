//! Finds and swaps names in finished GLSL text, only where they stand whole.
//!
//! Used by the drawing sides and `glsl_shapes` on translated shaders. A Metal shader's own name that
//! begins `gl_` is renamed `m_gl_…`, so looking for a built-in as plain text also finds the shader's
//! own name.
//!
//! Main parts, in order: what a name is made of, the search, then the swap.

/// Whether `letter` can be part of a GLSL name.
fn part_of_name(letter: char) -> bool {
    letter.is_ascii_alphanumeric() || letter == '_'
}

/// Whether `text` holds `name` as a whole name.
pub(crate) fn has_name(text: &str, name: &str) -> bool {
    text.split(|letter| !part_of_name(letter)).any(|word| word == name)
}

/// `text` with each pair's first name in `swaps` replaced by its second.
///
/// Only where it stands as a whole name, and in one pass, so what is put in is not looked through
/// again.
pub(crate) fn replace_names(text: &str, swaps: &[(&str, &str)]) -> String {
    let mut output = String::with_capacity(text.len());
    // Each piece is a name, or nothing, and the one letter that ends it.
    for piece in text.split_inclusive(|letter| !part_of_name(letter)) {
        let word = piece.trim_end_matches(|letter| !part_of_name(letter));
        let swapped = swaps.iter().find(|(name, _)| *name == word);
        output.push_str(swapped.map_or(word, |&(_, other)| other));
        output.push_str(&piece[word.len()..]);
    }
    output
}
