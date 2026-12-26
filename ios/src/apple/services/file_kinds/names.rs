//! File names and addresses that get the right ending for a kind of file.
//!
//! Used by `super::register`.
//! Uses `super`'s list and `NSURL`'s own calls.
//!
//! Main parts, in order: `register`, the ending a name needs, text, and addresses.

use super::objects::name_of;
use super::{ending_of_kind, is_under, with_tag, ENDING_CLASS};
use crate::apple::core_data::string;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

const FOLDER: &str = "public.directory";

pub(super) fn register() {
    methods(
        runtime::class_named("NSString"),
        &[
            (
                "stringByAppendingPathComponent:conformingToType:",
                path_with_name as usize,
            ),
            ("stringByAppendingPathExtensionForType:", path_with_ending as usize),
        ],
    );
    methods(
        runtime::class_named("NSURL"),
        &[
            ("URLByAppendingPathComponent:conformingToType:", url_with_name as usize),
            ("URLByAppendingPathExtensionForType:", url_with_ending as usize),
        ],
    );
}

/// The ending to add to `path` for a kind; nothing if its own ending already says that kind.
fn missing_ending(path: &str, kind: &str) -> Option<&'static str> {
    let own = path
        .rsplit('/')
        .next()?
        .rsplit_once('.')
        .map_or("", |(_, ending)| ending);
    let says_kind = !own.is_empty() && with_tag(ENDING_CLASS, own).any(|known| is_under(known.identifier, kind));
    ending_of_kind(kind).filter(|_| !says_kind)
}

extern "C" fn path_with_name(this: Id, selector: Sel, name: Id, kind: Id) -> Id {
    let path = runtime::send(this, "stringByAppendingPathComponent:", &[name]);
    if name == 0 || string::get(name).is_empty() {
        return path;
    }
    path_with_ending(path, selector, kind)
}

extern "C" fn path_with_ending(this: Id, _: Sel, kind: Id) -> Id {
    match missing_ending(&string::get(this), name_of(kind)) {
        Some(ending) => match runtime::send(this, "stringByAppendingPathExtension:", &[string::hand_out(ending)]) {
            0 => this,
            path => path,
        },
        None => this,
    }
}

extern "C" fn url_with_name(this: Id, selector: Sel, name: Id, kind: Id) -> Id {
    let is_folder = usize::from(is_under(name_of(kind), FOLDER));
    let name = path_with_ending(name, selector, kind);
    runtime::send(this, "URLByAppendingPathComponent:isDirectory:", &[name, is_folder])
}

extern "C" fn url_with_ending(this: Id, _: Sel, kind: Id) -> Id {
    let path = string::get(runtime::send(this, "path", &[]));
    let kind = name_of(kind);
    let url = match missing_ending(&path, kind) {
        Some(ending) => {
            let url = runtime::send(this, "URLByAppendingPathExtension:", &[string::hand_out(ending)]);
            if is_under(kind, FOLDER) {
                url
            } else {
                without_last_slash(url)
            }
        }
        None => this,
    };
    if is_under(kind, FOLDER) && !path.ends_with('/') {
        return runtime::send(url, "URLByAppendingPathComponent:", &[string::hand_out("/")]);
    }
    url
}

/// The address of a file where the address of a folder was: `h/p.png/?q` becomes `h/p.png?q`.
fn without_last_slash(url: Id) -> Id {
    let text = string::get(runtime::send(url, "absoluteString", &[]));
    let (path, rest) = text.split_at(text.find(['?', '#']).unwrap_or(text.len()));
    match path.strip_suffix('/') {
        Some(path) => {
            let text = string::hand_out(&format!("{path}{rest}"));
            runtime::send(runtime::class_named("NSURL"), "URLWithString:", &[text])
        }
        None => url,
    }
}
