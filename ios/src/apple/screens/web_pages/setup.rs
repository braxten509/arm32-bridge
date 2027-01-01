//! Page setup, content-world script injection, and JavaScript text quoting for real web pages.
//!
//! Used by `super` (`load`, `start_script`, `names_changed`) and by `services::web_kit` (`quoted`).
//! Uses `super::{ask, flag, requests, schemes, token_of, with_page, Load, Settings}` and the
//! bundled start scripts (`start.js`, `page_schemes.js`, `page_bodies.js`, `page_media.js`).
//!
//! Main parts, in order: script text quoting, world setup helpers, `set_up`, and `names_changed`.

use super::{ask, flag, requests, schemes, token_of, with_page, Load, Settings};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// A character by its number, as a script writes one.
fn escaped(character: char) -> String {
    let start = "\\u";
    format!("{start}{:04x}", character as u32)
}

/// A text as a script writes it.
pub fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '<' => out.push_str(&escaped(character)),
            // Control characters, and the two line ends a script's text may not hold.
            other if matches!(other as u32, 0..0x20 | 0x2028 | 0x2029) => out.push_str(&escaped(other)),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn name_list(names: &[String]) -> String {
    let names: Vec<String> = names.iter().map(|name| quoted(name)).collect();
    format!("[{}]", names.join(","))
}

/// The place of a world in the page's list, which is its name in the viewer.
pub(super) fn world_name(token: u64, world: Id) -> String {
    with_page(token, |page| {
        let known = page.worlds.iter().position(|&known| known == world);
        known.unwrap_or_else(|| {
            page.worlds.push(world);
            page.worlds.len() - 1
        })
    })
    .unwrap_or(0)
    .to_string()
}

/// Takes from a world's scripts what would only fail while the game's internet is switched off.
fn cut_off(token: u64, world: &str) {
    let names = "[\"WebSocket\", \"WebTransport\", \"RTCPeerConnection\", \"webkitRTCPeerConnection\"]";
    if !requests::phone_may_load() {
        let script = format!("for (const name of {names}) delete window[name];");
        ask(token, "start", &[world, "0", &script]);
    }
}

fn start_script_for(names: &[String], is_page_world: bool) -> String {
    include_str!("start.js")
        .replace("NAMES", &name_list(names))
        .replace("IS_PAGE_WORLD", if is_page_world { "true" } else { "false" })
}

fn schemes_script_for(settings: &Settings) -> String {
    let config = format!(
        "{{\"schemes\":{},\"captureAll\":{}}}",
        name_list(&settings.schemes),
        if requests::phone_may_load() { "false" } else { "true" },
    );
    include_str!("page_schemes.js").replace("BRIDGE_CONFIG", &config)
}

fn media_script_for(settings: &Settings) -> String {
    let config = format!(
        "{{\"mediaMask\":{},\"inlineMedia\":{}}}",
        settings.media_needs_tap_mask,
        if settings.inline_media { "true" } else { "false" },
    );
    include_str!("page_media.js").replace("MEDIA_CONFIG", &config)
}

/// Sends settings, document-start scripts for every active world, user scripts, and cookies.
///
/// Ordinary online pages with no registered own schemes skip `page_schemes.js` and `page_bodies.js`
/// so `fetch`, `XMLHttpRequest`, and `Function.prototype.toString` remain completely untouched.
pub(super) fn set_up(token: u64, load: &Load) {
    let settings = &load.settings;
    let next_origin = schemes::origin_part(&load.address).unwrap_or_default();
    let old_storage = with_page(token, |page| {
        page.schemes = settings.schemes.clone();
        page.file_access_root = load.file_access_root.clone();
        page.profile = settings.profile.clone();
        page.page_origin = next_origin;
        page.prepared_worlds.clear();
        if page.cookie_storage != settings.cookie_storage {
            if settings.cookie_storage != 0 {
                counted::retain(settings.cookie_storage);
            }
            std::mem::replace(&mut page.cookie_storage, settings.cookie_storage)
        } else {
            0
        }
    })
    .unwrap_or(0);
    if old_storage != 0 {
        counted::release(old_storage);
    }

    let media_mask_text = settings.media_needs_tap_mask.to_string();
    let schemes_text = settings.schemes.join(",");
    let words = [
        flag(settings.clear),
        flag(settings.scripts),
        flag(settings.inline_media),
        &media_mask_text,
        flag(settings.zooms),
        &settings.profile,
        flag(requests::phone_may_load()),
        &settings.browser_name,
        &schemes_text,
        flag(settings.allow_file_access_from_file_urls),
        flag(settings.allow_universal_access_from_file_urls),
    ];
    ask(token, "open", &words);

    // Prepare every world referenced by handlers, user scripts, or known content worlds.
    let mut prepared: Vec<(Id, Vec<String>)> = load.handlers.clone();
    let mut add_world = |world: Id| {
        if world != 0 && !prepared.iter().any(|(existing, _)| *existing == world) {
            prepared.push((world, Vec::new()));
        }
    };
    for script in &load.scripts {
        add_world(script.world);
    }
    for &world in &load.extra_worlds {
        add_world(world);
    }
    if prepared.is_empty() {
        cut_off(token, "0");
        ask(token, "start", &["0", "0", &start_script_for(&[], true)]);
    } else {
        for (world, names) in &prepared {
            let label = world_name(token, *world);
            cut_off(token, &label);
            ask(token, "start", &[&label, "0", &start_script_for(names, label == "0")]);
            with_page(token, |page| {
                page.prepared_worlds.insert(*world);
            });
        }
    }

    // Only inject scheme/body wrappers when own schemes or offline/record mode require them.
    let needs_request_bridge = !settings.schemes.is_empty() || !requests::phone_may_load();
    if needs_request_bridge {
        ask(token, "start", &["0", "0", &schemes_script_for(settings)]);
        ask(token, "start", &["0", "0", include_str!("page_bodies.js")]);
        ask(token, "start", &["0", "0", include_str!("page_forms.js")]);
    }
    ask(token, "start", &["0", "0", &media_script_for(settings)]);

    for script in &load.scripts {
        let source = if script.main_only {
            format!("if (window.top === window) {{\n{}\n}}", script.source)
        } else {
            script.source.clone()
        };
        let world = world_name(token, script.world);
        ask(token, "start", &[&world, flag(script.at_end), &source]);
    }
    for (address, line) in &load.cookies {
        let (mapped_address, mapped_line) = schemes::translate_cookie_outbound(address, line, &settings.schemes);
        ask(token, "cookie", &[&mapped_address, &mapped_line]);
    }
}

/// Ensures `world` has been registered on Android so future loads and evaluations reach it.
pub(super) fn ensure_world(token: u64, world: Id) -> String {
    let label = world_name(token, world);
    let needs_setup = with_page(token, |page| page.prepared_worlds.insert(world)).unwrap_or(false);
    if needs_setup && label != "0" {
        ask(token, "world", &[&label, &start_script_for(&[], false)]);
    }
    label
}

/// Tells an open page which names its scripts can post to now.
pub fn names_changed(view: Id, world: Id, names: &[String]) {
    let token = token_of(view);
    if token != 0 {
        let label = ensure_world(token, world);
        let script = format!("window.gamebridgeNames&&gamebridgeNames({})", name_list(names));
        ask(token, "run", &["0", &label, "main", &script, "0"]);
    }
}
