//! `WKWebExtension`: an extension's folder, its manifest and what the manifest asks for.
//!
//! Used by `super` and its context. Uses `NSJSONSerialization` for the manifest and message files.
//!
//! Main parts, in order: `register`, reading a folder, texts with translations, what the manifest
//! asks for, and icons.

use crate::apple::core_data::{collections, data, string};
use crate::apple::screens::controls::call_block_later_releasing;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

use super::match_patterns::{parse, pattern_object};
use super::{keep_new, part, set_of, set_of_texts, EXTENSION_ERRORS, INVALID_MANIFEST};
use super::{RESOURCE_NOT_FOUND, UNSUPPORTED_VERSION};

pub(super) fn register() {
    let class = define_class("WKWebExtension", "NSObject", 8);
    class_methods(
        class,
        &[
            (
                "extensionWithAppExtensionBundle:completionHandler:",
                from_bundle as usize,
            ),
            ("extensionWithResourceBaseURL:completionHandler:", from_folder as usize),
        ],
    );
    methods(
        class,
        &[
            ("manifest", manifest as usize),
            ("manifestVersion", manifest_version as usize),
            ("supportsManifestVersion:", supports_version as usize),
            ("errors", errors as usize),
            ("defaultLocale", default_locale as usize),
            ("displayName", display_name as usize),
            ("displayShortName", short_name as usize),
            ("version", version as usize),
            ("displayVersion", display_version as usize),
            ("displayDescription", description as usize),
            ("displayActionLabel", action_label as usize),
            ("requestedPermissions", requested as usize),
            ("optionalPermissions", optional as usize),
            ("requestedPermissionMatchPatterns", requested_patterns as usize),
            ("optionalPermissionMatchPatterns", optional_patterns as usize),
            ("allRequestedMatchPatterns", all_patterns as usize),
            ("hasBackgroundContent", has_background as usize),
            ("hasPersistentBackgroundContent", has_persistent as usize),
            ("hasInjectedContent", has_injected as usize),
            ("hasOptionsPage", has_options as usize),
            ("hasOverrideNewTabPage", has_new_tab as usize),
            ("hasCommands", has_commands as usize),
            ("hasContentModificationRules", has_rules as usize),
            ("iconForSize:", icon as usize),
            ("actionIconForSize:", action_icon as usize),
        ],
    );
}

fn entry(dictionary: Id, name: &str) -> Id {
    collections::dictionary_named(dictionary, name)
}

fn read_json(path: &str) -> Option<Id> {
    let bytes = std::fs::read(path).ok()?;
    let held = data::make(&bytes);
    let parsed = runtime::send(
        runtime::class_named("NSJSONSerialization"),
        "JSONObjectWithData:options:error:",
        &[held, 0, 0],
    );
    counted::release(held);
    (parsed != 0 && collections::is_dictionary(parsed)).then_some(parsed)
}

/// Reads the manifest of an extension's folder into a new extension object.
fn load(folder: &str) -> Result<Id, (isize, String)> {
    let path = format!("{folder}/manifest.json");
    if !std::path::Path::new(&path).is_file() {
        return Err((RESOURCE_NOT_FOUND, format!("no manifest.json in {folder}")));
    }
    let manifest = read_json(&path).ok_or((INVALID_MANIFEST, "the manifest is not a JSON object".to_string()))?;
    let number = entry(manifest, "manifest_version");
    let number = if number == 0 {
        0
    } else {
        runtime::send(number, "integerValue", &[])
    };
    if !(2..=3).contains(&number) {
        return Err((
            UNSUPPORTED_VERSION,
            format!("manifest version {number} is not supported"),
        ));
    }
    let extension = crate::apple::services::web_kit::new_of("WKWebExtension");
    property_set_object(extension, "manifest", manifest);
    property_set(extension, "manifestVersion", number as u64);
    keep_new(extension, "folder", string::make(folder));
    Ok(extension)
}

/// Hands the handler the extension or why there is none, later on the main thread.
fn finish(handler: usize, loaded: Result<Id, (isize, String)>) {
    let (extension, error) = match loaded {
        Ok(extension) => (extension, 0),
        Err((code, text)) => (0, crate::apple::services::extras::error(EXTENSION_ERRORS, code, &text)),
    };
    // Both are new objects, let go of after the handler had them.
    call_block_later_releasing(
        handler,
        [extension, error, 0],
        [extension, error].into_iter().filter(|&object| object != 0).collect(),
    );
}

extern "C" fn from_folder(_: Class, _: Sel, url: Id, handler: usize) {
    let folder = string::get(runtime::send(url, "path", &[]));
    finish(handler, load(folder.trim_end_matches('/')));
}

/// An app extension bundle keeps the web extension's files among its resources.
extern "C" fn from_bundle(_: Class, _: Sel, bundle: Id, handler: usize) {
    let resources = string::get(runtime::send(bundle, "resourcePath", &[]));
    finish(handler, load(resources.trim_end_matches('/')));
}

extern "C" fn manifest(this: Id, _: Sel) -> Id {
    part(this, "manifest")
}

extern "C" fn manifest_version(this: Id, _: Sel) -> f64 {
    property_get(this, "manifestVersion").unwrap_or(0) as f64
}

extern "C" fn supports_version(this: Id, _: Sel, version: f64) -> bool {
    property_get(this, "manifestVersion").unwrap_or(0) as f64 >= version
}

extern "C" fn errors(_: Id, _: Sel) -> Id {
    counted::autorelease(collections::array_from(&[]))
}

extern "C" fn default_locale(this: Id, _: Sel) -> Id {
    let tag = entry(part(this, "manifest"), "default_locale");
    if tag == 0 {
        return 0;
    }
    let locale = runtime::send(runtime::class_named("NSLocale"), "alloc", &[]);
    counted::autorelease(runtime::send(locale, "initWithLocaleIdentifier:", &[tag]))
}

/// A manifest text, with `__MSG_name__` replaced by the default language's message.
fn translated(extension: Id, value: Id) -> Id {
    if value == 0 || !super::is_kind(value, "NSString") {
        return 0;
    }
    let text = string::get(value);
    let Some(key) = text.strip_prefix("__MSG_").and_then(|rest| rest.strip_suffix("__")) else {
        return value;
    };
    let locale = entry(part(extension, "manifest"), "default_locale");
    let folder = string::get(part(extension, "folder"));
    let path = format!("{folder}/_locales/{}/messages.json", string::get(locale));
    let message = read_json(&path).map_or(0, |messages| entry(entry(messages, key), "message"));
    if message == 0 {
        value
    } else {
        message
    }
}

fn named_text(this: Id, name: &str) -> Id {
    translated(this, entry(part(this, "manifest"), name))
}

extern "C" fn display_name(this: Id, _: Sel) -> Id {
    named_text(this, "name")
}

extern "C" fn short_name(this: Id, _: Sel) -> Id {
    match named_text(this, "short_name") {
        0 => named_text(this, "name"),
        name => name,
    }
}

extern "C" fn version(this: Id, _: Sel) -> Id {
    entry(part(this, "manifest"), "version")
}

extern "C" fn display_version(this: Id, _: Sel) -> Id {
    match named_text(this, "version_name") {
        0 => entry(part(this, "manifest"), "version"),
        name => name,
    }
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    named_text(this, "description")
}

/// The manifest's action, under either of the names its versions use.
fn action(this: Id) -> Id {
    let manifest = part(this, "manifest");
    ["action", "browser_action", "page_action"]
        .into_iter()
        .map(|name| entry(manifest, name))
        .find(|&found| found != 0)
        .unwrap_or(0)
}

extern "C" fn action_label(this: Id, _: Sel) -> Id {
    match translated(this, entry(action(this), "default_title")) {
        0 => display_name(this, 0),
        title => title,
    }
}

/// The permissions of one manifest list: names (`patterns` false) or match patterns (true).
pub(super) fn permission_list(extension: Id, name: &str, patterns: bool) -> Vec<String> {
    collections::array_items(entry(part(extension, "manifest"), name))
        .into_iter()
        .map(string::get)
        .filter(|text| parse(text).is_ok() == patterns)
        .collect()
}

/// Every address the manifest names, in host permissions, permissions and content scripts.
pub(super) fn all_pattern_texts(extension: Id) -> Vec<String> {
    let mut all = permission_list(extension, "permissions", true);
    all.extend(permission_list(extension, "host_permissions", true));
    for script in collections::array_items(entry(part(extension, "manifest"), "content_scripts")) {
        let matches = collections::array_items(entry(script, "matches"));
        all.extend(matches.into_iter().map(string::get));
    }
    all.sort();
    all.dedup();
    all
}

fn pattern_set(texts: &[String]) -> Id {
    let patterns: Vec<Id> = texts
        .iter()
        .filter(|text| parse(text).is_ok())
        .map(|text| pattern_object(text))
        .collect();
    set_of(&patterns)
}

extern "C" fn requested(this: Id, _: Sel) -> Id {
    set_of_texts(&permission_list(this, "permissions", false))
}

extern "C" fn optional(this: Id, _: Sel) -> Id {
    set_of_texts(&permission_list(this, "optional_permissions", false))
}

extern "C" fn requested_patterns(this: Id, _: Sel) -> Id {
    let mut texts = permission_list(this, "permissions", true);
    texts.extend(permission_list(this, "host_permissions", true));
    pattern_set(&texts)
}

extern "C" fn optional_patterns(this: Id, _: Sel) -> Id {
    let mut texts = permission_list(this, "optional_permissions", true);
    texts.extend(permission_list(this, "optional_host_permissions", true));
    pattern_set(&texts)
}

extern "C" fn all_patterns(this: Id, _: Sel) -> Id {
    pattern_set(&all_pattern_texts(this))
}

fn has(this: Id, name: &str) -> bool {
    entry(part(this, "manifest"), name) != 0
}

extern "C" fn has_background(this: Id, _: Sel) -> bool {
    has(this, "background")
}

extern "C" fn has_persistent(this: Id, _: Sel) -> bool {
    let background = entry(part(this, "manifest"), "background");
    if background == 0 || property_get(this, "manifestVersion") != Some(2) {
        return false;
    }
    let persistent = entry(background, "persistent");
    persistent == 0 || runtime::send(persistent, "boolValue", &[]) & 0xFF != 0
}

extern "C" fn has_injected(this: Id, _: Sel) -> bool {
    has(this, "content_scripts")
}

extern "C" fn has_options(this: Id, _: Sel) -> bool {
    has(this, "options_ui") || has(this, "options_page")
}

extern "C" fn has_new_tab(this: Id, _: Sel) -> bool {
    entry(entry(part(this, "manifest"), "chrome_url_overrides"), "newtab") != 0
}

extern "C" fn has_commands(this: Id, _: Sel) -> bool {
    has(this, "commands")
}

extern "C" fn has_rules(this: Id, _: Sel) -> bool {
    has(this, "declarative_net_request")
}

/// The picture of an icon list closest to `wanted` points, the next larger one first.
pub(super) fn icon_from(extension: Id, icons: Id, wanted: f64) -> Id {
    let folder = string::get(part(extension, "folder"));
    let pick = if icons != 0 && super::is_kind(icons, "NSString") {
        icons
    } else {
        let mut sizes: Vec<(f64, Id)> = collections::dictionary_pairs(icons)
            .into_iter()
            .filter_map(|(size, file)| Some((string::get(size).parse().ok()?, file)))
            .collect();
        sizes.sort_by(|one, two| one.0.total_cmp(&two.0));
        sizes
            .iter()
            .find(|(size, _)| *size >= wanted)
            .or(sizes.last())
            .map_or(0, |&(_, file)| file)
    };
    if pick == 0 {
        return 0;
    }
    let path = format!("{folder}/{}", string::get(pick).trim_start_matches('/'));
    runtime::send(
        runtime::class_named("UIImage"),
        "imageWithContentsOfFile:",
        &[string::hand_out(&path)],
    )
}

extern "C" fn icon(this: Id, _: Sel, width: f64, height: f64) -> Id {
    let icons = entry(part(this, "manifest"), "icons");
    icon_from(this, icons, width.max(height))
}

extern "C" fn action_icon(this: Id, _: Sel, width: f64, height: f64) -> Id {
    match entry(action(this), "default_icon") {
        0 => icon(this, 0, width, height),
        icons => icon_from(this, icons, width.max(height)),
    }
}
