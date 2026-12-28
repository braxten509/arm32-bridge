//! `UIDocumentPickerViewController` and `UIDocumentMenuViewController` through Android's own file screens.
//!
//! Used by `super::register_late`, after the tables of `super::modern` that stand in for these classes where
//! there is no phone. Uses the phone service "share" (`IosSharing.kt`) and `core_data`.
//!
//! What the initializers keep is the same everywhere, so the picker tells the same mode on a PC.
//!
//! The game gets copies of the chosen files in its `tmp`, also when it asked to open them where they are, so
//! what it writes does not go back to the file the player chose.
//!
//! Main parts, in order: `register`, what the initializers keep, the picker, the menu, and file kinds.

use std::fs::OpenOptions;
use std::io::ErrorKind;

use super::phone_share::{self, SERVICE};
use crate::apple::core_data::foundation::bundle;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::services::file_kinds;
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIDocumentPickerMode`: import a copy, open in place, export a copy, and move.
const IMPORT: u64 = 0;
const OPEN: u64 = 1;
const EXPORT: u64 = 2;
const MOVE: u64 = 3;
const MODE: &str = "documentPickerMode";
const SHOWN: &str = "gamebridgeAnswerShown";
/// How many files of one name the inbox takes.
const MOST_SAME_NAMES: usize = 10_000;

pub(super) fn register() {
    let picker = runtime::class_named("UIDocumentPickerViewController");
    let menu = runtime::class_named("UIDocumentMenuViewController");
    methods(
        picker,
        &[
            ("initWithDocumentTypes:inMode:", init_types as usize),
            ("initForOpeningContentTypes:", init_content_types as usize),
            ("initForOpeningContentTypes:asCopy:", init_content_types_copy as usize),
            ("initWithURL:inMode:", init_url as usize),
            ("initWithURLs:inMode:", init_urls as usize),
            ("initForExportingURLs:", init_export as usize),
            ("initForExportingURLs:asCopy:", init_export_copy as usize),
        ],
    );
    methods(menu, &[("initWithDocumentTypes:inMode:", init_types as usize)]);
    if phone_share::on_phone() {
        methods(picker, &[(SHOWN, picker_shown as usize)]);
        methods(menu, &[(SHOWN, menu_shown as usize)]);
    }
}

// ----- What the initializers keep -----

fn keep_texts(this: Id, key: &'static str, list: &[Id]) {
    let copy = collections::array_from(list);
    property_set_object(this, key, copy);
    counted::release(copy);
}

fn items(list: Id) -> Vec<Id> {
    match list {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
}

extern "C" fn init_types(this: Id, _: Sel, types: Id, mode: u64) -> Id {
    keep_texts(this, "documentTypes", &items(types));
    property_set(this, MODE, mode);
    this
}

/// As `init_types`, for a list of `UTType` rather than of their names.
fn init_kinds(this: Id, selector: Sel, types: Id, mode: u64) -> Id {
    let names: Vec<Id> = items(types)
        .into_iter()
        .map(|kind| runtime::send(kind, "identifier", &[]))
        .filter(|&name| name != 0)
        .collect();
    init_types(this, selector, collections::array_autoreleased(&names), mode)
}

extern "C" fn init_content_types(this: Id, selector: Sel, types: Id) -> Id {
    init_kinds(this, selector, types, OPEN)
}

extern "C" fn init_content_types_copy(this: Id, selector: Sel, types: Id, copy: u8) -> Id {
    init_kinds(this, selector, types, if copy & 1 != 0 { IMPORT } else { OPEN })
}

extern "C" fn init_urls(this: Id, _: Sel, urls: Id, mode: u64) -> Id {
    keep_texts(this, "exported", &items(urls));
    property_set(this, MODE, mode);
    this
}

extern "C" fn init_url(this: Id, selector: Sel, url: Id, mode: u64) -> Id {
    let one = if url == 0 { Vec::new() } else { vec![url] };
    init_urls(this, selector, collections::array_autoreleased(&one), mode)
}

extern "C" fn init_export(this: Id, selector: Sel, urls: Id) -> Id {
    init_urls(this, selector, urls, MOVE)
}

extern "C" fn init_export_copy(this: Id, selector: Sel, urls: Id, copy: u8) -> Id {
    init_urls(this, selector, urls, if copy & 1 != 0 { EXPORT } else { MOVE })
}

// ----- The picker -----

fn flag(this: Id, getter: &str) -> bool {
    runtime::send(this, getter, &[]) & 0xFF != 0
}

extern "C" fn picker_shown(this: Id, _: Sel) {
    let mode = property_get(this, MODE).unwrap_or(0);
    let exports = mode == EXPORT || mode == MOVE;
    let kept = property_get(this, if exports { "exported" } else { "documentTypes" }).unwrap_or(0) as Id;
    let mut words = Vec::new();
    if exports {
        words.extend(
            items(kept)
                .into_iter()
                .map(|url| match runtime::send(url, "path", &[]) {
                    0 => String::new(),
                    path => string::get(path),
                }),
        );
    } else {
        words.push(
            if flag(this, "allowsMultipleSelection") {
                "1"
            } else {
                "0"
            }
            .to_string(),
        );
        words.extend(
            items(kept)
                .into_iter()
                .filter(|&kind| kind != 0)
                .map(|kind| mime_of(&string::get(kind))),
        );
    }
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let command = if exports { "export" } else { "pick" };
    counted::retain(this);
    let sent = phone_services::ask_and_wait_for_news(SERVICE, command, &words, None, move |news| {
        run_loop::later::later(move || picker_answered(this, exports, news));
    });
    if !sent {
        picker_answered(this, exports, None);
    }
}

/// Takes a new, empty file in `folder` for `name`: under that name, or when it is taken, as an iPhone does
/// with `-1`, `-2` and so on before the ending.
fn free_file(folder: &str, name: &str) -> Option<String> {
    let (stem, ending) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    for turn in 0..MOST_SAME_NAMES {
        let file = match turn {
            0 => format!("{folder}/{name}"),
            turn => format!("{folder}/{stem}-{turn}{ending}"),
        };
        match OpenOptions::new().write(true).create_new(true).open(&file) {
            Ok(_) => return Some(file),
            Err(problem) if problem.kind() == ErrorKind::AlreadyExists => {}
            Err(_) => return None,
        }
    }
    None
}

/// Moves a picked copy into the game's inbox, as an iPhone puts an imported file there.
fn into_inbox(path: &str) -> Option<Id> {
    let name = std::path::Path::new(path).file_name()?.to_str()?;
    let inbox = format!("{}/tmp/{}-Inbox", bundle::home(), bundle::bundle_identifier());
    std::fs::create_dir_all(&inbox).ok()?;
    let file = free_file(&inbox, name)?;
    std::fs::rename(path, &file)
        .or_else(|_| std::fs::copy(path, &file).map(|_| ()))
        .ok()?;
    let class = runtime::class_named("NSURL");
    Some(runtime::send(class, "fileURLWithPath:", &[string::hand_out(&file)]))
}

/// Dismisses the screen, as an iPhone does before it tells what was chosen.
fn leave(screen: Id) {
    if runtime::send(screen, "presentingViewController", &[]) != 0 {
        runtime::send(screen, "dismissViewControllerAnimated:completion:", &[1, 0]);
    }
}

fn picker_answered(picker: Id, exports: bool, news: Option<News>) {
    let urls: Vec<Id> = match news {
        Some(news) if news.event == "done" && exports => items(property_get(picker, "exported").unwrap_or(0) as Id),
        Some(news) if news.event == "picked" => news.words.iter().filter_map(|path| into_inbox(path)).collect(),
        _ => Vec::new(),
    };
    let delegate = runtime::send(picker, "delegate", &[]);
    leave(picker);
    let answers = |message: &str| delegate != 0 && runtime::responds(delegate, message);
    let many = "documentPicker:didPickDocumentsAtURLs:";
    let one = "documentPicker:didPickDocumentAtURL:";
    match urls.first() {
        None => {
            let cancelled = "documentPickerWasCancelled:";
            if answers(cancelled) {
                runtime::send(delegate, cancelled, &[picker]);
            }
        }
        Some(&first) => {
            if answers(many) {
                runtime::send(delegate, many, &[picker, collections::array_autoreleased(&urls)]);
            } else if answers(one) {
                runtime::send(delegate, one, &[picker, first]);
            }
        }
    }
    counted::release(picker);
}

// ----- The menu -----

/// The menu only chose among places to pick from; here there is one, Android's, so its picker is handed over.
extern "C" fn menu_shown(this: Id, _: Sel) {
    counted::retain(this);
    run_loop::later::later(move || {
        let delegate = runtime::send(this, "delegate", &[]);
        let types = property_get(this, "documentTypes").unwrap_or(0) as Id;
        let mode = property_get(this, MODE).unwrap_or(0) as usize;
        let class = runtime::class_named("UIDocumentPickerViewController");
        let made = runtime::send(class, "alloc", &[]);
        let picker = runtime::send(made, "initWithDocumentTypes:inMode:", &[types, mode]);
        leave(this);
        let message = "documentMenu:didPickDocumentPicker:";
        if delegate != 0 && runtime::responds(delegate, message) {
            runtime::send(delegate, message, &[this, picker]);
        }
        counted::release(picker);
        counted::release(this);
    });
}

// ----- File kinds -----

/// What Android calls files of this kind.
pub fn mime_of(kind: &str) -> String {
    let named = match kind {
        "public.image" => Some("image/*"),
        "public.movie" | "public.video" => Some("video/*"),
        "public.audio" => Some("audio/*"),
        "public.text" => Some("text/*"),
        _ => file_kinds::mime_name_of_kind(kind)
            .or_else(|| file_kinds::ending_of_kind(kind).and_then(file_kinds::mime_name_of_ending)),
    };
    named.unwrap_or("*/*").to_string()
}
