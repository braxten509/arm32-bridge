//! The document browser's file work: listing, renaming, importing and revealing documents.
//!
//! Used by `super::browser`. Uses `super::{path_of, url_of}`, `controls::helpers`, `core_data`,
//! `services::extras`, `shared::object` and `apple_objects::runtime`.
//!
//! The app's documents folder is what the browser shows. Names that are taken get a number, as Files does.
//!
//! Main parts, in order: listing, moving and copying, and the browser's file methods.

use std::path::{Path, PathBuf};

use super::{path_of, url_of};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::helpers::{call_block_later_releasing, get_id, text_of};
use crate::apple::services::extras;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `NSDocumentDirectory` and `NSUserDomainMask`.
const DOCUMENTS: usize = 9;
const USER: usize = 1;
/// `UIDocumentBrowserImportMode`.
const COPY: usize = 1;
const MOVE: usize = 2;
/// Types that take any file.
const ANY_TYPES: [&str; 3] = ["public.item", "public.data", "public.content"];

pub(super) fn register() {
    methods(
        runtime::class_named("UIDocumentBrowserViewController"),
        &[
            ("renameDocumentAtURL:proposedName:completionHandler:", rename as usize),
            ("revealDocumentAtURL:importIfNeeded:completion:", reveal as usize),
            (
                "importDocumentAtURL:nextToDocumentAtURL:mode:completionHandler:",
                import as usize,
            ),
        ],
    );
}

pub(super) fn documents_folder() -> PathBuf {
    let manager = runtime::send(runtime::class_named("NSFileManager"), "defaultManager", &[]);
    let urls = runtime::send(manager, "URLsForDirectory:inDomains:", &[DOCUMENTS, USER]);
    let first = collections::array_items(urls).first().copied().unwrap_or(0);
    PathBuf::from(path_of(first))
}

/// The file name extensions a browser shows, or `None` for every file.
fn extensions(browser: Id) -> Option<Vec<String>> {
    let types = collections::array_items(get_id(browser, "contentTypes"));
    let mut found = Vec::new();
    for kind in types {
        let kind = if string::is_string(kind) {
            let class = runtime::class_named("UTType");
            let known = if class == 0 {
                0
            } else {
                runtime::send(class, "typeWithIdentifier:", &[kind])
            };
            if known == 0 {
                if ANY_TYPES.contains(&text_of(kind).as_str()) {
                    return None;
                }
                found.push(text_of(kind).rsplit('.').next().unwrap_or_default().to_lowercase());
                continue;
            }
            known
        } else {
            kind
        };
        if ANY_TYPES.contains(&text_of(runtime::send(kind, "identifier", &[])).as_str()) {
            return None;
        }
        let extension = runtime::send(kind, "preferredFilenameExtension", &[]);
        if extension != 0 {
            found.push(text_of(extension).to_lowercase());
        }
    }
    (!found.is_empty()).then_some(found)
}

/// The paths of the documents the browser shows, by name.
pub(super) fn listed(browser: Id) -> Vec<String> {
    let wanted = extensions(browser);
    let Ok(entries) = std::fs::read_dir(documents_folder()) else {
        return Vec::new();
    };
    let mut found: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().and_then(|name| name.to_str()).unwrap_or(".");
            let extension = path
                .extension()
                .and_then(|own| own.to_str())
                .unwrap_or("")
                .to_lowercase();
            let fits = wanted.as_ref().is_none_or(|wanted| wanted.contains(&extension));
            !name.starts_with('.') && fits
        })
        .filter_map(|path| path.to_str().map(str::to_string))
        .collect();
    found.sort_by_key(|path| path.to_lowercase());
    found
}

/// A path in `folder` for `name` that nothing has yet.
fn free_name(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let wanted = folder.join(name);
    if !wanted.exists() {
        return Ok(wanted);
    }
    let path = Path::new(name);
    let stem = path.file_stem().and_then(|own| own.to_str()).unwrap_or(name);
    let extension = path.extension().and_then(|own| own.to_str());
    (2..=1_000_000u64)
        .map(|number| match extension {
            Some(extension) => folder.join(format!("{stem} {number}.{extension}")),
            None => folder.join(format!("{stem} {number}")),
        })
        .find(|candidate| !candidate.exists())
        .ok_or_else(|| "no free file name available".to_string())
}

/// Copies a file or a folder of files.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

/// Puts the document at `source` into `folder` by the import mode; says where it went.
pub(super) fn bring(source: &str, folder: &Path, mode: usize) -> Result<PathBuf, String> {
    let from = Path::new(source);
    let name = from.file_name().and_then(|name| name.to_str()).ok_or("no file name")?;
    if mode != COPY && mode != MOVE {
        return Ok(from.to_path_buf());
    }
    let to = free_name(folder, name)?;
    let done = match mode {
        MOVE => std::fs::rename(from, &to),
        _ => copy_tree(from, &to),
    };
    done.map(|()| to).map_err(|error| error.to_string())
}

fn failure(text: &str) -> Id {
    extras::error("NSCocoaErrorDomain", 512, text)
}

/// Calls a completion of the form `(NSURL *, NSError *)`.
fn finish(completion: usize, outcome: Result<PathBuf, String>) {
    let (url, error) = match outcome {
        Ok(path) => (url_of(&path.to_string_lossy()), 0),
        Err(text) => (0, failure(&text)),
    };
    // Both are released after the block has had them.
    runtime::send(url, "retain", &[]);
    call_block_later_releasing(completion, [url, error, 0], vec![url, error]);
}

extern "C" fn rename(_this: Id, _: Sel, url: Id, proposed: Id, completion: usize) {
    let from = PathBuf::from(path_of(url));
    let name = text_of(proposed);
    let folder = from.parent().map(Path::to_path_buf).unwrap_or_else(documents_folder);
    let outcome = if name.is_empty() || name.contains('/') {
        Err("not a file name".to_string())
    } else {
        let name = match from.extension().and_then(|own| own.to_str()) {
            Some(extension) if !name.ends_with(&format!(".{extension}")) => format!("{name}.{extension}"),
            _ => name,
        };
        let to = free_name(&folder, &name);
        to.and_then(|destination| {
            std::fs::rename(&from, &destination)
                .map(|()| destination)
                .map_err(|error| error.to_string())
        })
    };
    finish(completion, outcome);
}

extern "C" fn reveal(_this: Id, _: Sel, url: Id, import_if_needed: bool, completion: usize) {
    let source = path_of(url);
    let folder = documents_folder();
    let outcome = if Path::new(&source).starts_with(&folder) {
        Ok(PathBuf::from(source))
    } else if import_if_needed {
        bring(&source, &folder, COPY)
    } else {
        Err("the document is not among the app's".to_string())
    };
    finish(completion, outcome);
}

extern "C" fn import(_this: Id, _: Sel, url: Id, neighbor: Id, mode: usize, completion: usize) {
    let folder = Path::new(&path_of(neighbor))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(documents_folder);
    finish(completion, bring(&path_of(url), &folder, mode));
}
