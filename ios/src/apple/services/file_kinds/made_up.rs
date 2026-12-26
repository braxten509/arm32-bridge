//! Names for unknown kinds of file: `dyn.a…`, which hold the ending they were made for.
//!
//! Used by `super` and its other parts.
//! Uses nothing else. A name is the base-32 form of a short record of the tag, so it can be read back.
//!
//! Main parts, in order: the short codes, making a name, and reading its record.

const START: &str = "dyn.a";
const ANY_START: &str = "dyn.";
const ALPHABET: &[u8; 32] = b"abcdefghkmnpqrstuvwxyz0123456789";
const BITS_PER_DIGIT: u32 = 5;
const BITS_PER_BYTE: u32 = 8;
/// Common words by their short codes, the hexadecimal digits.
const ABBREVIATED: [&str; 16] = [
    PARENT_KEY,
    "public.filename-extension",
    MAC_CLASS,
    "public.mime-type",
    "com.apple.nspboard-type",
    "public.url-scheme",
    "public.data",
    "public.text",
    "public.plain-text",
    "public.utf16-plain-text",
    "com.apple.traditional-mac-plain-text",
    "public.image",
    "public.video",
    "public.audio",
    "public.directory",
    "public.folder",
];
const MAC_CLASS: &str = "com.apple.ostype";
const PARENT_KEY: &str = "UTTypeConformsTo";

pub(super) fn is_made_up(identifier: &str) -> bool {
    identifier.starts_with(ANY_START)
}

// ----- Making -----

/// The name for a tag no kind has: `?0=<parent>:<class>=<tag>`, without the first part if it has no parent.
pub(super) fn identifier(class: &str, tag: &str, parent: Option<&str>) -> String {
    // The four letters of an old Mac kind mean something else in capitals.
    let tag = escaped(&if class == MAC_CLASS {
        tag.to_string()
    } else {
        tag.to_lowercase()
    });
    let class = abbreviated(class);
    let record = match parent {
        Some(parent) => format!("?0={}:{class}={tag}", abbreviated(parent)),
        None => format!("{class}={tag}"),
    };
    let mut made = String::from(START);
    let (mut bits, mut held) = (0u32, 0u32);
    let mut push = |digit: u32| made.push(ALPHABET[(digit & 31) as usize] as char);
    for byte in record.bytes() {
        bits = (bits << BITS_PER_BYTE) | u32::from(byte);
        held += BITS_PER_BYTE;
        while held >= BITS_PER_DIGIT {
            held -= BITS_PER_DIGIT;
            push(bits >> held);
        }
        bits &= (1 << held) - 1;
    }
    if held > 0 {
        push(bits << (BITS_PER_DIGIT - held));
    }
    made
}

fn abbreviated(text: &str) -> String {
    match ABBREVIATED.iter().position(|&known| known == text) {
        Some(index) => format!("{index:X}"),
        None => escaped(text),
    }
}

fn escaped(text: &str) -> String {
    let mut all = String::with_capacity(text.len());
    for letter in text.chars() {
        if matches!(letter, ',' | ':' | '=' | '\\') {
            all.push('\\');
        }
        all.push(letter);
    }
    all
}

// ----- Reading -----

/// The kind a made-up one is under.
pub(super) fn parent_of(identifier: &str) -> Option<String> {
    record(identifier)?
        .into_iter()
        .find(|(key, _)| key == PARENT_KEY)
        .map(|(_, parent)| full(&parent))
}

/// The class and the text of the tag a made-up name was made for.
pub(super) fn tag_of(identifier: &str) -> Option<(String, String)> {
    record(identifier)?.into_iter().find(|(key, _)| key != PARENT_KEY)
}

fn full(text: &str) -> String {
    let index = Some(text)
        .filter(|text| text.len() == 1)
        .and_then(|text| usize::from_str_radix(text, 16).ok());
    index.map_or(text, |index| ABBREVIATED[index]).to_string()
}

/// The record's pairs, with their keys written out.
fn record(identifier: &str) -> Option<Vec<(String, String)>> {
    let mut bytes = Vec::new();
    let (mut bits, mut held) = (0u32, 0u32);
    for digit in identifier.strip_prefix(START)?.bytes() {
        let value = ALPHABET.iter().position(|&known| known == digit)?;
        bits = (bits << BITS_PER_DIGIT) | value as u32;
        held += BITS_PER_DIGIT;
        if held >= BITS_PER_BYTE {
            held -= BITS_PER_BYTE;
            bytes.push((bits >> held) as u8);
            bits &= (1 << held) - 1;
        }
    }
    let text = String::from_utf8(bytes).ok()?;
    let mut pairs = Vec::new();
    let (mut key, mut value) = (String::new(), None::<String>);
    let mut letters = text.strip_prefix('?').unwrap_or(&text).chars();
    loop {
        let letter = letters.next();
        match (letter, &mut value) {
            (None | Some(':'), _) => {
                pairs.push((full(&std::mem::take(&mut key)), value.take().unwrap_or_default()));
                if letter.is_none() {
                    return Some(pairs);
                }
            }
            (Some('='), None) => value = Some(String::new()),
            (Some('\\'), _) => value.as_mut().unwrap_or(&mut key).push(letters.next()?),
            (Some(letter), value) => value.as_mut().unwrap_or(&mut key).push(letter),
        }
    }
}
