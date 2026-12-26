//! Splits a Rich Text file into its groups, words and letters.
//!
//! Used by `super::{reader, table_reader}`.
//! Uses `super::codes` for alphabets and signs.
//!
//! Main parts, in order: `Node`, `split`, reading one word, and `plain_text`.

use super::codes;

/// Groups inside groups beyond this are a broken file.
const DEEPEST: usize = 1000;
const HEXADECIMAL: u32 = 16;

pub(super) enum Node<'a> {
    /// A word such as `\fs24`: its name and number.
    Word(&'a str, Option<i32>),
    /// One byte of text, written plainly or as `\'e9`.
    Byte(u8),
    Group(Vec<Node<'a>>),
}

/// The first word of a group, after a `\*`.
pub(super) fn first_word<'a>(group: &[Node<'a>]) -> Option<&'a str> {
    let mut words = group.iter().map(|node| match node {
        Node::Word(name, _) => Some(*name),
        _ => None,
    });
    match words.next()? {
        Some("*") => words.next()?,
        first => first,
    }
}

/// Everything inside the outermost group; nothing if that never ends.
pub(super) fn split(source: &[u8]) -> Option<Vec<Node<'_>>> {
    let mut open: Vec<Vec<Node>> = Vec::new();
    let mut at = 0;
    while at < source.len() {
        let byte = source[at];
        at += 1;
        match byte {
            b'{' if open.len() >= DEEPEST => return None,
            b'{' => open.push(Vec::new()),
            b'}' => {
                let group = open.pop()?;
                match open.last_mut() {
                    Some(outer) => outer.push(Node::Group(group)),
                    None => return Some(group),
                }
            }
            b'\\' => {
                let group = open.last_mut()?;
                let node = word(source, &mut at);
                if let Node::Word("bin", Some(length)) = node {
                    // Raw bytes, which may hold braces, are only believed inside a picture.
                    if matches!(first_word(group), Some("pict" | "objdata")) {
                        at += length.max(0) as usize;
                    }
                }
                group.push(node);
            }
            b'\r' | b'\n' | 0 => {}
            _ => open.last_mut()?.push(Node::Byte(byte)),
        }
    }
    None
}

/// The word that starts at `at`, right after its backslash.
fn word<'a>(source: &'a [u8], at: &mut usize) -> Node<'a> {
    let rest = &source[*at..];
    let text = |bytes: &'a [u8]| std::str::from_utf8(bytes).unwrap_or("");
    let letters = rest.iter().take_while(|byte| byte.is_ascii_alphabetic()).count();
    if letters == 0 {
        if rest.first() == Some(&b'\'') {
            let digits = rest.get(1..3).map(text).unwrap_or("");
            if let Ok(byte) = u8::from_str_radix(digits, HEXADECIMAL) {
                *at += 3;
                return Node::Byte(byte);
            }
        }
        let taken = rest.len().min(1);
        *at += taken;
        // The end of a line after a backslash ends a paragraph, and may be two bytes.
        if rest.starts_with(b"\r\n") {
            *at += 1;
        }
        return Node::Word(text(&rest[..taken]), None);
    }
    let name = text(&rest[..letters]);
    let sign = usize::from(rest.get(letters) == Some(&b'-'));
    let digits = rest[letters + sign..]
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let (number, mut end) = match digits {
        0 => (None, letters),
        _ => {
            let end = letters + sign + digits;
            let number = text(&rest[letters..end]).parse::<i64>().unwrap_or(0);
            (Some(number.clamp(i32::MIN.into(), i32::MAX.into()) as i32), end)
        }
    };
    if rest.get(end) == Some(&b' ') {
        end += 1;
    }
    *at += end;
    Node::Word(name, number)
}

/// The text of a group that holds no looks, such as a title.
pub(super) fn plain_text(nodes: &[Node], page: u32) -> String {
    let mut units: Vec<u16> = Vec::new();
    let mut bytes = Vec::new();
    let (mut replaced, mut skip) = (1, 0);
    for node in nodes {
        if !matches!(node, Node::Byte(_)) && !bytes.is_empty() {
            units.extend(codes::text_of(&bytes, page).encode_utf16());
            bytes.clear();
        }
        match node {
            Node::Byte(_) if skip > 0 => skip -= 1,
            Node::Byte(byte) => bytes.push(*byte),
            Node::Word("uc", number) => replaced = number.unwrap_or(1),
            Node::Word("u", number) => {
                units.push(number.unwrap_or(0) as u16);
                skip = replaced;
            }
            Node::Word(name, _) => units.extend(codes::sign(name).unwrap_or("").encode_utf16()),
            Node::Group(inner) => units.extend(plain_text(inner, page).encode_utf16()),
        }
    }
    units.extend(codes::text_of(&bytes, page).encode_utf16());
    String::from_utf16_lossy(&units)
}
