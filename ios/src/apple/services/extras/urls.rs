//! Foundation `NSURL`: links to files and web pages, absolute or relative to another link.
//!
//! Used by `super::register` to expose `NSURL` constructors, component accessors, file-URL
//! path helpers, and relative URL resolution to iPhone games and frameworks.
//!
//! Uses `super::{url_text, url_grammar}` for the text itself, `crate::apple::shared::{object,
//! stubs}`, `crate::apple_objects::runtime`, and `crate::apple::core_data::{collections, string}`.
//!
//! File links work the way Apple's do: a folder's link ends in "/" (so a name resolved
//! against it lands inside the folder, as with a bundle's `resourceURL`), and `path` leaves
//! that "/" off. The text always holds percent codes, and `path` answers without them.
//!
//! Main parts, in order: layout constants, `register`, making links and `file_url`, reading a
//! link's text, and the Objective-C `NSURL` methods.

use std::path::Path;

use super::url_grammar::decode;
use super::url_text::{cleaned, file_text, resolved, Pieces};
use crate::apple::core_data::{collections, string};
use crate::apple::services::phone_services::music_files;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::{counted, stubs};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

const INSTANCE_SIZE: usize = 24;
const PAYLOAD_OFFSET: usize = 8;
const BASE_OFFSET: usize = 16;

/// Registers the `NSURL` class and its methods.
pub(super) fn register() {
    let url_class = define_class("NSURL", "NSObject", INSTANCE_SIZE);
    class_methods(
        url_class,
        &[
            ("fileURLWithPath:", url_file as usize),
            ("fileURLWithPath:isDirectory:", url_file_directory as usize),
            ("fileURLWithPathComponents:", url_file_with_components as usize),
            ("URLWithString:", url_with_string as usize),
            ("URLWithString:relativeToURL:", url_with_string_relative as usize),
            ("supportsSecureCoding", stubs::return_true as usize),
            (
                "URLWithString:encodingInvalidCharacters:",
                url_with_string_encoding as usize,
            ),
        ],
    );
    methods(
        url_class,
        &[
            ("initWithString:", url_init_with_string as usize),
            ("initWithString:relativeToURL:", url_init_with_string_relative as usize),
            (
                "initWithString:encodingInvalidCharacters:",
                url_with_string_encoding as usize,
            ),
            ("encodeWithCoder:", url_encode as usize),
            ("initWithCoder:", url_decode as usize),
            ("initWithScheme:host:path:", url_init_scheme_host_path as usize),
            ("initFileURLWithPath:", url_init_file as usize),
            ("initFileURLWithPath:isDirectory:", url_init_file_directory as usize),
            ("absoluteString", url_absolute_string as usize),
            ("description", url_description as usize),
            ("path", url_path as usize),
            ("scheme", url_scheme as usize),
            ("host", url_host as usize),
            ("isFileURL", url_is_file as usize),
            ("isFileReferenceURL", stubs::return_false as usize),
            ("filePathURL", url_file_path_url as usize),
            ("fileReferenceURL", url_file_reference_url as usize),
            ("query", url_query as usize),
            ("fragment", url_fragment as usize),
            // Links with parameters after ";" keep them in the path, as newer iPhones do.
            ("parameterString", stubs::return_nil as usize),
            ("port", url_port as usize),
            ("resourceSpecifier", url_resource_specifier as usize),
            ("relativeString", url_relative_string as usize),
            ("relativePath", url_relative_path as usize),
            ("standardizedURL", url_standardized as usize),
            ("absoluteURL", url_absolute as usize),
            ("baseURL", url_base as usize),
            ("user", url_user as usize),
            ("password", url_password as usize),
            ("URLByDeletingLastPathComponent", url_deleting_last as usize),
            ("pathExtension", url_path_extension as usize),
            ("pathComponents", url_path_components as usize),
            ("lastPathComponent", url_last_component as usize),
            ("URLByAppendingPathComponent:", url_appending_component as usize),
            (
                "URLByAppendingPathComponent:isDirectory:",
                url_appending_component_directory as usize,
            ),
            ("URLByAppendingPathExtension:", url_appending_extension as usize),
            ("URLByDeletingPathExtension", url_deleting_extension as usize),
            ("URLByStandardizingPath", url_standardizing_path as usize),
            ("URLByResolvingSymlinksInPath", url_resolving_symlinks as usize),
            ("isEqual:", url_is_equal as usize),
            ("hash", url_hash as usize),
        ],
    );
    super::url_extras::register(url_class);
    super::url_file_links::register(url_class);
}

// ----- NSURL: { isa, text, base } -----

/// A link from text that already is one, relative to `base` unless that is 0.
pub(super) fn link(text: &str, base: Id) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSURL"));
    unsafe { *((object + PAYLOAD_OFFSET) as *mut Id) = string::make(text) };
    // A whole link has no use for a base.
    if base != 0 && Pieces::of(text).scheme.is_none() {
        counted::keep(base);
        unsafe { *((object + BASE_OFFSET) as *mut Id) = base };
    }
    object
}

/// A link from a game's text: characters a link may not hold get percent codes.
pub(super) fn url(text: &str) -> Id {
    match cleaned(text) {
        Some(text) => link(&text, 0),
        None => 0,
    }
}

/// A file link made the way Apple makes one: a relative path starts from the current folder,
/// and a folder's link ends in "/". `directory` says whether the path is a folder (`false`
/// also drops a "/" it ends in, except the root's); `None` asks the disk unless the path
/// already ends in "/", as `fileURLWithPath:` does.
pub(super) fn file_url(path: &str, directory: Option<bool>) -> Id {
    let plain = path.strip_prefix("file://").unwrap_or(path);
    let mut full = match std::env::current_dir() {
        Ok(current) if !plain.starts_with('/') => current.join(plain).to_string_lossy().into_owned(),
        _ => plain.to_string(),
    };
    match directory {
        Some(false) if full.len() > 1 && full.ends_with('/') => {
            full.pop();
        }
        Some(false) => {}
        _ if !full.ends_with('/') && directory.unwrap_or_else(|| Path::new(&full).is_dir()) => full.push('/'),
        _ => {}
    }
    link(&file_text(&full), 0)
}

/// The text the link was made with, which may be relative to its base.
pub(super) fn own_text(object: Id) -> String {
    string::get(unsafe { *((object + PAYLOAD_OFFSET) as *const Id) })
}

fn base_of(object: Id) -> Id {
    unsafe { *((object + BASE_OFFSET) as *const Id) }
}

/// The whole link's text.
pub(super) fn url_text(object: Id) -> String {
    match base_of(object) {
        0 => own_text(object),
        base => {
            let base = string::get(runtime::send(base, "absoluteString", &[]));
            resolved(&base, &own_text(object))
        }
    }
}

/// A changed copy of the link that keeps its base, or nil when the link has no path to change.
fn changed(this: Id, change: impl Fn(&Pieces) -> String) -> Id {
    let own = own_text(this);
    let pieces = Pieces::of(&own);
    if pieces.has_path() {
        link(&change(&pieces), base_of(this))
    } else {
        0
    }
}

fn made(text: Option<&str>) -> Id {
    text.map_or(0, string::make)
}

/// A path without percent codes and, as on Apple, without a folder's last "/".
fn plain_path(text: &str) -> Id {
    let pieces = Pieces::of(text);
    if !pieces.has_path() {
        return 0;
    }
    let path = match pieces.path.strip_suffix('/') {
        Some(trimmed) if !trimmed.is_empty() => trimmed,
        _ => pieces.path,
    };
    string::make(&decode(path).unwrap_or_else(|| path.to_string()))
}

extern "C" fn url_file(_: Class, _: Sel, path: Id) -> Id {
    if path == 0 {
        0
    } else {
        file_url(&string::get(path), None)
    }
}

extern "C" fn url_file_directory(_: Class, _: Sel, path: Id, directory: u8) -> Id {
    if path == 0 {
        0
    } else {
        file_url(&string::get(path), Some(directory != 0))
    }
}

extern "C" fn url_with_string(_: Class, _: Sel, text: Id) -> Id {
    if text == 0 {
        0
    } else {
        url(&string::get(text))
    }
}

/// Characters no part of an address may hold as they are get percent codes, or make it nil.
extern "C" fn url_with_string_encoding(_: Class, _: Sel, text: Id, encodes: u8) -> Id {
    if text == 0 {
        return 0;
    }
    let text = string::get(text);
    match cleaned(&text) {
        Some(cleaned) if encodes != 0 || cleaned == text => link(&cleaned, 0),
        _ => 0,
    }
}

extern "C" fn url_init_with_string(_this: Id, selector: Sel, text: Id) -> Id {
    url_with_string(0, selector, text)
}

extern "C" fn url_with_string_relative(_: Class, _: Sel, text: Id, base: Id) -> Id {
    if text == 0 {
        return 0;
    }
    cleaned(&string::get(text)).map_or(0, |text| link(&text, base))
}

extern "C" fn url_init_with_string_relative(_this: Id, selector: Sel, text: Id, base: Id) -> Id {
    url_with_string_relative(0, selector, text, base)
}

extern "C" fn url_encode(this: Id, _: Sel, coder: Id) {
    for (key, value) in [
        ("NS.base", base_of(this)),
        ("NS.relative", url_relative_string(this, 0)),
    ] {
        runtime::send(coder, "encodeObject:forKey:", &[value, string::make(key)]);
    }
}

extern "C" fn url_decode(this: Id, selector: Sel, coder: Id) -> Id {
    let decode = |class, key| {
        runtime::send(
            coder,
            "decodeObjectOfClass:forKey:",
            &[runtime::class_named(class), string::make(key)],
        )
    };
    let base = decode("NSURL", "NS.base");
    let relative = decode("NSString", "NS.relative");
    if !string::is_string(relative) || (base != 0 && !runtime::is_kind_of(base, runtime::class_named("NSURL"))) {
        return 0;
    }
    url_init_with_string_relative(this, selector, relative, base)
}

extern "C" fn url_init_file(_this: Id, selector: Sel, path: Id) -> Id {
    url_file(0, selector, path)
}

extern "C" fn url_absolute_string(this: Id, _: Sel) -> Id {
    string::make(&url_text(this))
}

extern "C" fn url_relative_string(this: Id, _: Sel) -> Id {
    string::make(&own_text(this))
}

extern "C" fn url_description(this: Id, _: Sel) -> Id {
    match base_of(this) {
        0 => string::make(&own_text(this)),
        base => string::make(&format!(
            "{} -- {}",
            own_text(this),
            string::get(runtime::send(base, "description", &[]))
        )),
    }
}

extern "C" fn url_base(this: Id, _: Sel) -> Id {
    base_of(this)
}

extern "C" fn url_absolute(this: Id, _: Sel) -> Id {
    match base_of(this) {
        0 => this,
        _ => link(&url_text(this), 0),
    }
}

pub(super) extern "C" fn url_path(this: Id, _: Sel) -> Id {
    let text = url_text(this);
    // A library song is opened by its file.
    if let Some(file) = music_files::library_file(&text) {
        return string::make(&file);
    }
    // A library address of another shape must not open the file its path would name.
    if music_files::is_library_address(&text) && music_files::song_number(&text).is_none() {
        return string::make("/ipod-library/no-such-song");
    }
    plain_path(&text)
}

extern "C" fn url_relative_path(this: Id, _: Sel) -> Id {
    plain_path(&own_text(this))
}

extern "C" fn url_scheme(this: Id, _: Sel) -> Id {
    made(Pieces::of(&url_text(this)).scheme)
}

extern "C" fn url_user(this: Id, _: Sel) -> Id {
    made(Pieces::of(&url_text(this)).account().user)
}

extern "C" fn url_password(this: Id, _: Sel) -> Id {
    made(Pieces::of(&url_text(this)).account().password)
}

extern "C" fn url_host(this: Id, _: Sel) -> Id {
    let text = url_text(this);
    let host = Pieces::of(&text).account().host;
    host.map_or(0, |host| {
        string::make(&decode(host).unwrap_or_else(|| host.to_string()))
    })
}

extern "C" fn url_port(this: Id, _: Sel) -> Id {
    let text = url_text(this);
    let port = Pieces::of(&text).account().port;
    port.and_then(|port| port.parse().ok())
        .map_or(0, collections::number_int)
}

extern "C" fn url_query(this: Id, _: Sel) -> Id {
    made(Pieces::of(&url_text(this)).query)
}

extern "C" fn url_fragment(this: Id, _: Sel) -> Id {
    // A link without text of its own shares its base's path and query, but not the fragment.
    let text = if own_text(this).is_empty() {
        String::new()
    } else {
        url_text(this)
    };
    made(Pieces::of(&text).fragment)
}

/// Everything after the scheme's colon ("//host/path?query#fragment"), without an empty host's "//".
///
/// A link with a base only has the text it was made from.
extern "C" fn url_resource_specifier(this: Id, _: Sel) -> Id {
    let text = own_text(this);
    let pieces = Pieces::of(&text);
    if pieces.scheme.is_none() {
        return string::make(&text);
    }
    let authority = pieces.authority.filter(|authority| !authority.is_empty());
    if pieces.authority.is_some() && !pieces.has_path() {
        return 0;
    }
    let rest = Pieces {
        scheme: None,
        authority,
        ..pieces
    };
    string::make(&rest.joined())
}

extern "C" fn url_path_extension(this: Id, selector: Sel) -> Id {
    runtime::send(url_path(this, selector), "pathExtension", &[])
}

extern "C" fn url_path_components(this: Id, selector: Sel) -> Id {
    runtime::send(url_path(this, selector), "pathComponents", &[])
}

extern "C" fn url_last_component(this: Id, selector: Sel) -> Id {
    runtime::send(url_path(this, selector), "lastPathComponent", &[])
}

pub(super) extern "C" fn url_is_file(this: Id, _: Sel) -> bool {
    Pieces::of(&url_text(this))
        .scheme
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("file"))
}

extern "C" fn url_deleting_last(this: Id, _: Sel) -> Id {
    changed(this, |pieces| pieces.deleting_last())
}

/// Like Apple, a file link ends in "/" only when it now names a folder on disk.
extern "C" fn url_appending_component(this: Id, selector: Sel, part: Id) -> Id {
    let whole = string::get(part);
    let is_file = url_is_file(this, 0);
    let part = match whole.strip_suffix('/') {
        Some(name) if is_file && !name.is_empty() => name,
        _ => &whole,
    };
    let joined = changed(this, |pieces| pieces.appending(part));
    if joined == 0 || !is_file || part.is_empty() {
        return joined;
    }
    if Path::new(&string::get(url_path(joined, selector))).is_dir() {
        return changed(this, |pieces| pieces.appending(&format!("{part}/")));
    }
    joined
}

extern "C" fn url_appending_component_directory(this: Id, _: Sel, part: Id, is_directory: u8) -> Id {
    let part = string::get(part);
    let name = part.trim_end_matches('/');
    let end = if is_directory != 0 { "/" } else { "" };
    changed(this, |pieces| pieces.appending(&format!("{name}{end}")))
}

extern "C" fn url_appending_extension(this: Id, _: Sel, extension: Id) -> Id {
    let extension = string::get(extension);
    if extension.is_empty() {
        return this;
    }
    changed(this, |pieces| pieces.appending_extension(&extension))
}

extern "C" fn url_deleting_extension(this: Id, _: Sel) -> Id {
    changed(this, |pieces| pieces.deleting_extension())
}

extern "C" fn url_standardized(this: Id, _: Sel) -> Id {
    link(&Pieces::of(&own_text(this)).standardized(), base_of(this))
}

extern "C" fn url_hash(this: Id, _: Sel) -> usize {
    let units: Vec<u16> = own_text(this).encode_utf16().collect();
    string::cf_hash_units(&units) as usize
}

extern "C" fn url_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    let class = runtime::class_named("NSURL");
    let same_class = other != 0 && lock().class_of(other) == class;
    if !same_class || own_text(this) != own_text(other) {
        return false;
    }
    match (base_of(this), base_of(other)) {
        (0, 0) => true,
        (0, _) | (_, 0) => false,
        (first, second) => runtime::send(first, "isEqual:", &[second]) & 0xFF != 0,
    }
}

extern "C" fn url_file_with_components(_: Class, _: Sel, components: Id) -> Id {
    if components == 0 {
        return 0;
    }
    let path = runtime::send(runtime::class_named("NSString"), "pathWithComponents:", &[components]);
    if path == 0 {
        0
    } else {
        file_url(&string::get(path), None)
    }
}

extern "C" fn url_init_file_directory(_this: Id, selector: Sel, path: Id, directory: u8) -> Id {
    url_file_directory(0, selector, path, directory)
}

extern "C" fn url_init_scheme_host_path(_this: Id, _: Sel, scheme: Id, host: Id, path: Id) -> Id {
    let [scheme, host, path] =
        [scheme, host, path].map(|part| if part == 0 { String::new() } else { string::get(part) });
    if !path.is_empty() && !path.starts_with('/') {
        return 0;
    }
    let mut full = String::new();
    if !scheme.is_empty() {
        full.push_str(&scheme);
        full.push(':');
    }
    if !host.is_empty() {
        full.push_str("//");
        full.push_str(&host);
    }
    full.push_str(&path);
    url(&full)
}

extern "C" fn url_file_path_url(this: Id, _: Sel) -> Id {
    if url_is_file(this, 0) {
        this
    } else {
        0
    }
}

extern "C" fn url_file_reference_url(this: Id, _: Sel) -> Id {
    if url_is_file(this, 0) && Path::new(&string::get(url_path(this, 0))).exists() {
        this
    } else {
        0
    }
}

extern "C" fn url_standardizing_path(this: Id, selector: Sel) -> Id {
    if url_is_file(this, 0) {
        let standardized = runtime::send(url_path(this, 0), "stringByStandardizingPath", &[]);
        file_url(&string::get(standardized), Some(url_text(this).ends_with('/')))
    } else {
        url_standardized(this, selector)
    }
}

extern "C" fn url_resolving_symlinks(this: Id, _: Sel) -> Id {
    if url_is_file(this, 0) {
        let resolved = runtime::send(url_path(this, 0), "stringByResolvingSymlinksInPath", &[]);
        file_url(&string::get(resolved), Some(url_text(this).ends_with('/')))
    } else {
        this
    }
}
