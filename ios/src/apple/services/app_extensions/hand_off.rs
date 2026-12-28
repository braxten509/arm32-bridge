//! The folder through which shared things pass between an app and an extension, each in a process of its own.
//!
//! Used by `sheet_activities` (the app's side) and `running` (the extension's side). Uses `item_providers`,
//! `services::file_kinds`, `shared::shared_folder`, the folder check of `foundation::bundle` and the run loop.
//!
//! A file crosses only when it lies in the sender's own folders, links followed: a path or a link may not hand
//! the other side what the sender could not read on an iPhone.
//!
//! Each thing is one entry, numbered in order: "0-text" (UTF-8), "1-link" (an address), or "2-file/<name>".
//! The reader hands each back as an `NSItemProvider`.
//!
//! Main parts, in order: a new folder, the sender's own files, writing (and what each thing is written as), and
//! reading.

use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::apple::core_data::foundation::bundle;
use crate::apple::core_data::run_loop::later::later;
use crate::apple::core_data::{collections, data, string};
use crate::apple::screens::controls::picture_bytes;
use crate::apple::services::file_kinds::{ending_of_kind, is_under};
use crate::apple::services::item_providers::{bytes_of, kinds_of, offered_of, Offered};
use crate::apple::shared::{counted, entitlements, shared_folder};
use crate::apple_objects::runtime::{self, Id};
use crate::loader;

/// The most one thing may weigh; an extension has little memory on an iPhone too.
const MOST_BYTES: u64 = 256 * 1024 * 1024;
/// How long the things of one request may take to load before it is given up.
const LOAD_LIMIT: Duration = Duration::from_secs(30);
/// How long a finished hand-off's files are left for who still reads them.
const KEPT: Duration = Duration::from_secs(24 * 60 * 60);
const FILE_LINK: &str = "public.file-url";

/// A folder for one request; folders of long ago are removed first.
pub(super) fn new_folder() -> Option<PathBuf> {
    static NUMBER: AtomicU64 = AtomicU64::new(0);
    let all = shared_folder::root().join("handoff");
    for old in std::fs::read_dir(&all).into_iter().flatten().flatten() {
        let age = old.metadata().and_then(|found| found.modified()).ok();
        if age.and_then(|time| time.elapsed().ok()).is_some_and(|age| age > KEPT) {
            let _ = std::fs::remove_dir_all(old.path());
        }
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let folder = all.join(format!("{}-{}-{number}", now.as_millis(), std::process::id()));
    std::fs::create_dir_all(&folder).ok()?;
    Some(folder)
}

/// The folders a sender may hand files from: its app, its home, its groups' and this request's own.
fn sender_folders(request: &Path) -> Vec<Option<String>> {
    let text = |folder: PathBuf| Some(folder.to_string_lossy().into_owned());
    let mut folders = vec![
        loader::try_app_folder(),
        shared_folder::containing_folder().and_then(text),
        Some(bundle::home()),
        text(request.to_path_buf()),
    ];
    match entitlements::own() {
        Some(_) => {
            let groups = entitlements::app_groups();
            folders.extend(groups.iter().map(|group| text(shared_folder::path("groups", group))));
        }
        // An app whose list can't be read is taken at its word for its groups, which are its maker's alone.
        None => folders.push(text(shared_folder::root().join(shared_folder::scope()).join("groups"))),
    }
    folders
}

/// The bytes of a file the sender names, counted while they are read: only a real file of the sender's own, and
/// not more than one thing may weigh.
fn own_file(path: &str, request: &Path) -> Option<Vec<u8>> {
    let real = bundle::lies_in(path, &sender_folders(request));
    let file = real.and_then(|real| {
        // Not through a link that was put there since, and never waiting for the other end of a pipe.
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(real)
            .ok()
    });
    let Some(file) = file.filter(|file| file.metadata().is_ok_and(|found| found.is_file())) else {
        crate::log!("extensions: a shared file is not one of the sender's own");
        return None;
    };
    let mut bytes = Vec::new();
    file.take(MOST_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MOST_BYTES {
        crate::log!("extensions: a shared file is too big");
        return None;
    }
    Some(bytes)
}

/// What a thing is written as.
#[derive(Clone)]
enum Form {
    Text,
    Link,
    File(String),
}

fn put(folder: &Path, number: usize, form: &Form, bytes: &[u8]) {
    if bytes.len() as u64 > MOST_BYTES {
        crate::log!("extensions: a shared thing is too big ({} bytes)", bytes.len());
        return;
    }
    let file = match form {
        Form::Text => folder.join(format!("{number}-text")),
        Form::Link => folder.join(format!("{number}-link")),
        Form::File(name) => folder.join(format!("{number}-file")).join(shared_folder::safe(name)),
    };
    if let Err(error) = shared_folder::write_atomically(&file, bytes, 0o600) {
        crate::log!("extensions: a shared thing could not be written: {error}");
    }
}

/// Waits for the things that are still being loaded, then runs `then` on the main thread: once, with `false`
/// when they took too long.
struct Waiting {
    left: AtomicUsize,
    then: Mutex<Option<Box<dyn FnOnce(bool) + Send>>>,
}

impl Waiting {
    fn one_done(&self) {
        if self.left.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.end(true);
        }
    }

    fn end(&self, written: bool) {
        let then = self.then.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
        if let Some(then) = then {
            later(move || then(written));
        }
    }

    /// Ends the wait when an item provider never answers.
    fn limit(self: Arc<Self>) {
        if self.left.load(Ordering::Acquire) == 0 {
            return;
        }
        // A thread and not a run loop timer, which would stand still while the app is in the background.
        let started = std::thread::Builder::new()
            .name("ios-share-limit".into())
            .spawn(move || {
                std::thread::sleep(LOAD_LIMIT);
                self.end(false);
            });
        if let Err(error) = started {
            crate::log!("extensions: no limit on loading what is shared: {error}");
        }
    }
}

fn is_kind(object: Id, class: &str) -> bool {
    runtime::is_kind_of(object, runtime::class_named(class))
}

fn text_of(object: Id, message: &str) -> String {
    match runtime::send(object, message, &[]) {
        0 => String::new(),
        text => string::get(text),
    }
}

/// The things `items` hold, with the attachments of `NSExtensionItem`s in their place.
pub(super) fn things(items: &[Id]) -> Vec<Id> {
    let mut found = Vec::new();
    for &item in items.iter().filter(|&&item| item != 0) {
        if is_kind(item, "NSExtensionItem") {
            match runtime::send(item, "attachments", &[]) {
                0 => {}
                list => found.extend(collections::array_items(list)),
            }
        } else {
            found.push(item);
        }
    }
    found
}

/// The kind a provider's thing is loaded as, and how it is written.
fn provider_form(provider: Id) -> Option<(String, Form)> {
    let kinds = kinds_of(provider);
    let is_file = kinds.iter().any(|kind| is_under(kind, FILE_LINK));
    if !is_file {
        if kinds.iter().any(|kind| is_under(kind, "public.url")) {
            return Some(("public.url".to_string(), Form::Link));
        }
        if let Some(kind) = kinds.iter().find(|kind| is_under(kind, "public.text")) {
            return Some((kind.clone(), Form::Text));
        }
    }
    let kind = kinds
        .into_iter()
        .find(|kind| kind != FILE_LINK && kind != "public.url")?;
    let mut name = match runtime::send(provider, "suggestedName", &[]) {
        0 => "item".to_string(),
        given => string::get(given),
    };
    if let Some(ending) = ending_of_kind(&kind) {
        if !name.to_lowercase().ends_with(&format!(".{ending}")) {
            name = format!("{name}.{ending}");
        }
    }
    Some((kind, Form::File(name)))
}

/// Writes `items` into `folder`; `then` runs once on the main thread: with `true` when all are written, with
/// `false` when a provider did not answer in time.
pub(super) fn write(folder: &Path, items: &[Id], then: impl FnOnce(bool) + Send + 'static) {
    let _ = std::fs::create_dir_all(folder);
    let waiting = Arc::new(Waiting {
        left: AtomicUsize::new(1),
        then: Mutex::new(Some(Box::new(then))),
    });
    // The folder of the whole request, which holds both what is sent and what is sent back.
    let request = folder.parent().unwrap_or(folder).to_path_buf();
    for (number, thing) in things(items).into_iter().enumerate() {
        if is_kind(thing, "NSItemProvider") {
            let Some((kind, form)) = provider_form(thing) else {
                continue;
            };
            waiting.left.fetch_add(1, Ordering::AcqRel);
            let folder = folder.to_path_buf();
            let waiting = waiting.clone();
            let is_file = matches!(form, Form::File(_));
            let written = move |bytes: Option<Vec<u8>>| {
                if let Some(bytes) = bytes {
                    put(&folder, number, &form, &bytes);
                }
                waiting.one_done();
            };
            if is_file {
                let request = request.clone();
                offered_of(thing, &kind, move |offered| {
                    written(match offered {
                        Some(Offered::File(path)) => own_file(&path, &request),
                        Some(Offered::Bytes(bytes)) => Some(bytes),
                        None => None,
                    });
                });
            } else {
                bytes_of(thing, &kind, written);
            }
        } else {
            write_object(folder, number, thing, &request);
        }
    }
    waiting.one_done();
    waiting.limit();
}

fn write_object(folder: &Path, number: usize, thing: Id, request: &Path) {
    if string::is_string(thing) {
        put(folder, number, &Form::Text, string::get(thing).as_bytes());
    } else if is_kind(thing, "NSAttributedString") {
        put(folder, number, &Form::Text, text_of(thing, "string").as_bytes());
    } else if is_kind(thing, "NSURL") {
        if runtime::send(thing, "isFileURL", &[]) & 0xFF == 0 {
            put(folder, number, &Form::Link, text_of(thing, "absoluteString").as_bytes());
            return;
        }
        let path = text_of(thing, "path");
        let name = Path::new(&path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        if let (Some(name), Some(bytes)) = (name, own_file(&path, request)) {
            put(folder, number, &Form::File(name), &bytes);
        }
    } else if is_kind(thing, "UIImage") {
        if let Some(bytes) = picture_bytes(thing) {
            put(folder, number, &Form::File("image.png".to_string()), &bytes);
        }
    } else if data::is_data(thing) {
        put(folder, number, &Form::File("data".to_string()), &data::bytes(thing));
    }
}

/// What a folder holds, as providers, and its first text.
pub(super) struct Shared {
    pub providers: Vec<Id>,
    pub text: Option<String>,
}

impl Shared {
    /// One `NSExtensionItem` with these attachments, autoreleased; `None` when there is nothing.
    pub(super) fn item(&self) -> Option<Id> {
        if self.providers.is_empty() {
            return None;
        }
        let item = runtime::send(runtime::class_named("NSExtensionItem"), "alloc", &[]);
        let item = counted::autorelease(runtime::send(item, "init", &[]));
        let attachments = collections::array_autoreleased(&self.providers);
        runtime::send(item, "setAttachments:", &[attachments]);
        if let Some(text) = &self.text {
            let styled = runtime::send(runtime::class_named("NSAttributedString"), "alloc", &[]);
            let styled = runtime::send(styled, "initWithString:", &[string::hand_out(text)]);
            runtime::send(item, "setAttributedContentText:", &[styled]);
            counted::release(styled);
        }
        Some(item)
    }
}

fn provider(message: &str, object: Id) -> Id {
    let made = runtime::send(runtime::class_named("NSItemProvider"), "alloc", &[]);
    counted::autorelease(runtime::send(made, message, &[object]))
}

fn url(message: &str, text: &str) -> Id {
    runtime::send(runtime::class_named("NSURL"), message, &[string::hand_out(text)])
}

/// Reads what `write` wrote, in its order.
pub(super) fn read(folder: &Path) -> Shared {
    let mut entries: Vec<(usize, String, PathBuf)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let (number, form) = name.split_once('-')?;
            Some((number.parse().ok()?, form.to_string(), entry.path()))
        })
        .collect();
    entries.sort();
    let mut shared = Shared {
        providers: Vec::new(),
        text: None,
    };
    for (_, form, path) in entries {
        let made = match form.as_str() {
            "text" => std::fs::read_to_string(&path).ok().map(|text| {
                shared.text.get_or_insert_with(|| text.clone());
                provider("initWithObject:", string::hand_out(&text))
            }),
            "link" => std::fs::read_to_string(&path).ok().and_then(|text| {
                let link = url("URLWithString:", &text);
                (link != 0).then(|| provider("initWithObject:", link))
            }),
            "file" => std::fs::read_dir(&path)
                .ok()
                .and_then(|mut inside| inside.next()?.ok())
                .map(|file| {
                    let link = url("fileURLWithPath:", &file.path().to_string_lossy());
                    provider("initWithContentsOfURL:", link)
                }),
            _ => None,
        };
        shared.providers.extend(made.filter(|&made| made != 0));
    }
    shared
}
