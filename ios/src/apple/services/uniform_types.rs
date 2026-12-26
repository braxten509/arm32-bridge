//! CoreServices `UTType` lookups between uniform type identifiers, file extensions, and MIME types.
//!
//! Used by `crate::apple::register`. Uses `crate::apple::core_data::string` and
//! `crate::loader::symbols`.
//!
//! Covers the types an iPhone declares for common files. An unknown tag gets the same kind of
//! `dyn.a…` identifier Apple makes (a base-32 record of the tag), so it can be read back later.
//!
//! Main parts, in order: the declared-type table, dynamic-identifier constants, `register`, the two
//! C entry points, table lookups, and the dynamic-identifier coder.

use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

/// One declared type: identifier, the type it conforms to, extensions, and MIME types (preferred first).
pub(super) struct Declared {
    pub(super) identifier: &'static str,
    parent: &'static str,
    extensions: &'static [&'static str],
    mime_types: &'static [&'static str],
}

const fn declared(
    identifier: &'static str,
    parent: &'static str,
    extensions: &'static [&'static str],
    mime_types: &'static [&'static str],
) -> Declared {
    Declared {
        identifier,
        parent,
        extensions,
        mime_types,
    }
}

#[rustfmt::skip]
pub(super) const TYPES: &[Declared] = &[
    declared("public.item", "", &[], &[]),
    declared("public.content", "", &[], &[]),
    declared("public.data", "public.item", &[], &[]),
    declared("public.directory", "public.item", &[], &[]),
    declared("public.folder", "public.directory", &[], &[]),
    declared("public.url", "public.data", &[], &[]),
    declared("public.file-url", "public.url", &[], &[]),
    declared("public.text", "public.data", &[], &[]),
    declared("public.plain-text", "public.text", &["txt", "text"], &["text/plain"]),
    declared("public.utf8-plain-text", "public.plain-text", &[], &["text/plain;charset=utf-8"]),
    declared("public.utf16-plain-text", "public.plain-text", &[], &[]),
    declared("public.rtf", "public.text", &["rtf"], &["text/rtf"]),
    declared("public.html", "public.text", &["html", "htm"], &["text/html"]),
    declared("public.xml", "public.text", &["xml"], &["application/xml", "text/xml"]),
    declared("public.json", "public.text", &["json"], &["application/json"]),
    declared("public.css", "public.text", &["css"], &["text/css"]),
    declared("public.comma-separated-values-text", "public.text", &["csv"], &["text/csv"]),
    declared("com.netscape.javascript-source", "public.text", &["js"], &["text/javascript"]),
    declared("public.c-source", "public.plain-text", &["c"], &[]),
    declared("public.c-header", "public.plain-text", &["h"], &[]),
    declared("com.apple.property-list", "public.data", &["plist"], &[]),
    declared("public.image", "public.data", &[], &[]),
    declared("public.jpeg", "public.image", &["jpeg", "jpg", "jpe"], &["image/jpeg"]),
    declared("public.jpeg-2000", "public.image", &["jp2"], &["image/jp2"]),
    declared("public.png", "public.image", &["png"], &["image/png"]),
    declared("com.compuserve.gif", "public.image", &["gif"], &["image/gif"]),
    declared("public.tiff", "public.image", &["tiff", "tif"], &["image/tiff"]),
    declared("com.microsoft.bmp", "public.image", &["bmp", "dib"], &["image/bmp"]),
    declared("com.microsoft.ico", "public.image", &["ico"], &["image/vnd.microsoft.icon"]),
    declared("com.apple.icns", "public.image", &["icns"], &[]),
    declared("public.svg-image", "public.image", &["svg"], &["image/svg+xml"]),
    declared("public.heic", "public.image", &["heic"], &["image/heic"]),
    declared("public.audiovisual-content", "public.data", &[], &[]),
    declared("public.movie", "public.audiovisual-content", &[], &[]),
    declared("public.video", "public.movie", &[], &[]),
    declared("public.audio", "public.audiovisual-content", &[], &[]),
    declared("public.mp3", "public.audio", &["mp3"], &["audio/mpeg", "audio/mp3"]),
    declared("public.mpeg-4-audio", "public.audio", &["m4a"], &["audio/mp4", "audio/x-m4a"]),
    declared("public.aac-audio", "public.audio", &["aac"], &["audio/aac"]),
    declared("com.apple.coreaudio-format", "public.audio", &["caf"], &["audio/x-caf"]),
    declared("com.microsoft.waveform-audio", "public.audio", &["wav", "wave"], &["audio/wav", "audio/vnd.wave"]),
    declared("public.aiff-audio", "public.audio", &["aiff", "aif"], &["audio/aiff"]),
    declared("public.mpeg-4", "public.movie", &["mp4"], &["video/mp4"]),
    declared("com.apple.quicktime-movie", "public.movie", &["mov", "qt"], &["video/quicktime"]),
    declared("com.apple.m4v-video", "public.movie", &["m4v"], &["video/x-m4v"]),
    declared("public.mpeg", "public.movie", &["mpg", "mpeg"], &["video/mpeg"]),
    declared("public.avi", "public.movie", &["avi"], &["video/avi", "video/x-msvideo"]),
    declared("public.3gpp", "public.movie", &["3gp", "3gpp"], &["video/3gpp"]),
    declared("public.archive", "public.data", &[], &[]),
    declared("public.zip-archive", "public.archive", &["zip"], &["application/zip"]),
    declared("org.gnu.gnu-zip-archive", "public.archive", &["gz", "gzip"], &["application/x-gzip"]),
    declared("public.tar-archive", "public.archive", &["tar"], &["application/x-tar"]),
    declared("com.adobe.pdf", "public.data", &["pdf"], &["application/pdf"]),
];

const DYNAMIC_PREFIX: &str = "dyn.a";
const DYNAMIC_ALPHABET: &[u8; 32] = b"abcdefghkmnpqrstuvwxyz0123456789";
const BITS_PER_DIGIT: u32 = 5;
const BITS_PER_BYTE: u32 = 8;
/// Short codes a dynamic identifier uses for common classes and types (index = hexadecimal digit).
const ABBREVIATED: [&str; 16] = [
    "UTTypeConformsTo",
    "public.filename-extension",
    "com.apple.ostype",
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
pub(super) const EXTENSION_CLASS: &str = "public.filename-extension";
pub(super) const MIME_CLASS: &str = "public.mime-type";

/// Registers `UTTypeCreatePreferredIdentifierForTag` and `UTTypeCopyPreferredTagWithClass`.
pub fn register(registry: &mut Registry) {
    registry.function("UTTypeCreatePreferredIdentifierForTag", identifier_for_tag as usize);
    registry.function("UTTypeCopyPreferredTagWithClass", tag_for_identifier as usize);
}

pub(super) extern "C" fn identifier_for_tag(class: Id, tag: Id, conforming_to: Id) -> Id {
    if class == 0 || tag == 0 {
        return 0;
    }
    let (class, tag) = (string::get(class), string::get(tag));
    let parent = (conforming_to != 0).then(|| string::get(conforming_to));
    if tag.is_empty() {
        return 0;
    }
    let found = TYPES.iter().find(|kind| {
        tags_of(kind, &class)
            .iter()
            .any(|known| known.eq_ignore_ascii_case(&tag))
            && parent.as_deref().is_none_or(|parent| conforms(kind.identifier, parent))
    });
    match found {
        Some(kind) => string::make(kind.identifier),
        None => string::make(&dynamic_identifier(&class, &tag, parent.as_deref())),
    }
}

pub(super) extern "C" fn tag_for_identifier(identifier: Id, class: Id) -> Id {
    if identifier == 0 || class == 0 {
        return 0;
    }
    let (identifier, class) = (string::get(identifier), string::get(class));
    let declared_tag = TYPES
        .iter()
        .find(|kind| kind.identifier.eq_ignore_ascii_case(&identifier))
        .and_then(|kind| tags_of(kind, &class).first().map(|tag| tag.to_string()));
    match declared_tag.or_else(|| dynamic_tag(&identifier, &class)) {
        Some(tag) => string::make(&tag),
        None => 0,
    }
}

/// How a server names files with this ending, or nothing when the ending isn't known.
pub(crate) fn mime_type_of_ending(ending: &str) -> Option<&'static str> {
    let kind = TYPES
        .iter()
        .find(|kind| kind.extensions.iter().any(|known| known.eq_ignore_ascii_case(ending)))?;
    kind.mime_types.first().copied()
}

/// The type of files with this ending.
pub(crate) fn type_of_ending(ending: &str) -> Option<&'static str> {
    let kind = TYPES
        .iter()
        .find(|kind| kind.extensions.iter().any(|known| known.eq_ignore_ascii_case(ending)))?;
    Some(kind.identifier)
}

/// The usual ending of files of this type.
pub(crate) fn ending_of_type(identifier: &str) -> Option<&'static str> {
    let kind = TYPES
        .iter()
        .find(|kind| kind.identifier.eq_ignore_ascii_case(identifier))?;
    kind.extensions.first().copied()
}

pub(super) fn tags_of(kind: &Declared, class: &str) -> &'static [&'static str] {
    match class {
        EXTENSION_CLASS => kind.extensions,
        MIME_CLASS => kind.mime_types,
        _ => &[],
    }
}

/// Whether `identifier` is `parent` or reaches it through the table's conformance chain.
pub(super) fn conforms(identifier: &str, parent: &str) -> bool {
    let mut current = identifier;
    while !current.is_empty() {
        if current.eq_ignore_ascii_case(parent) {
            return true;
        }
        current = TYPES
            .iter()
            .find(|kind| kind.identifier == current)
            .map_or("", |kind| kind.parent);
    }
    false
}

fn abbreviate(text: &str) -> String {
    match ABBREVIATED.iter().position(|&known| known == text) {
        Some(index) => format!("{index:X}"),
        None => escape(text),
    }
}

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if matches!(character, ',' | ':' | '=' | '\\') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

/// `dyn.a` followed by the base-32 of `?0=<parent>:<class>=<tag>` (no `?0=` part without a parent).
fn dynamic_identifier(class: &str, tag: &str, parent: Option<&str>) -> String {
    let record = match parent {
        Some(parent) => format!("?0={}:{}={}", abbreviate(parent), abbreviate(class), escape(tag)),
        None => format!("{}={}", abbreviate(class), escape(tag)),
    };
    let mut identifier = String::from(DYNAMIC_PREFIX);
    let (mut bits, mut held) = (0u32, 0u32);
    for byte in record.bytes() {
        bits = (bits << BITS_PER_BYTE) | byte as u32;
        held += BITS_PER_BYTE;
        while held >= BITS_PER_DIGIT {
            held -= BITS_PER_DIGIT;
            identifier.push(DYNAMIC_ALPHABET[((bits >> held) & 31) as usize] as char);
        }
        bits &= (1 << held) - 1;
    }
    if held > 0 {
        identifier.push(DYNAMIC_ALPHABET[((bits << (BITS_PER_DIGIT - held)) & 31) as usize] as char);
    }
    identifier
}

/// Reads the preferred tag of `class` back out of a dynamic identifier.
fn dynamic_tag(identifier: &str, class: &str) -> Option<String> {
    let digits = identifier.strip_prefix(DYNAMIC_PREFIX)?;
    let mut bytes = Vec::new();
    let (mut bits, mut held) = (0u32, 0u32);
    for digit in digits.bytes() {
        let value = DYNAMIC_ALPHABET.iter().position(|&known| known == digit)?;
        bits = (bits << BITS_PER_DIGIT) | value as u32;
        held += BITS_PER_DIGIT;
        if held >= BITS_PER_BYTE {
            held -= BITS_PER_BYTE;
            bytes.push((bits >> held) as u8);
            bits &= (1 << held) - 1;
        }
    }
    let record = String::from_utf8(bytes).ok()?;
    let wanted = abbreviate(class);
    // Split at the separators that are not escaped.
    let mut entries = vec![(String::new(), None::<String>)];
    let mut characters = record.strip_prefix('?').unwrap_or(&record).chars();
    let mut first_value_done = false;
    while let Some(character) = characters.next() {
        let (key, value) = entries.last_mut()?;
        match character {
            ':' => {
                entries.push((String::new(), None));
                first_value_done = false;
            }
            '=' if value.is_none() => *value = Some(String::new()),
            ',' => first_value_done = true,
            _ => {
                let character = if character == '\\' {
                    characters.next()?
                } else {
                    character
                };
                match value {
                    Some(value) if !first_value_done => value.push(character),
                    Some(_) => {}
                    None => key.push(character),
                }
            }
        }
    }
    let key_text = wanted.replace('\\', "");
    entries
        .into_iter()
        .find(|(key, _)| *key == key_text)
        .and_then(|(_, value)| value)
}
