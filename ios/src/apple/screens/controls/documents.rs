//! File-backed `UIDocument` implementation with atomic saves and deferred completion callbacks.
//!
//! Used by `super::register` so iOS apps managing local or offline save files through `UIDocument`
//! can open, edit, track change counts, atomically save, revert, and close documents cleanly.
//!
//! Uses `super::helpers`, `core_data::{collections, data, string}`, `services::extras`,
//! `shared::{counted, object, properties, stubs}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: state constants and atomic save counter, `register`, generated
//! properties, path/error helpers, and `UIDocument` Objective-C methods.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::helpers::{call_block_later, get_id, text_of, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

const DOCUMENT_STATE_NORMAL: usize = 0;
const DOCUMENT_STATE_CLOSED: usize = 1 << 0;
const CHANGE_CLEARED: isize = 3;

static SAVE_SEQUENCE: AtomicUsize = AtomicUsize::new(1);

/// Registers the `UIDocument` class and its file-access methods.
pub(super) fn register() {
    let document = define_class("UIDocument", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        document,
        &[
            ("initWithFileURL:", document_init_url as usize),
            ("fileURL", document_file_url as usize),
            ("localizedName", document_localized_name as usize),
            ("fileType", document_file_type as usize),
            ("fileModificationDate", document_modification_date as usize),
            ("setFileModificationDate:", document_set_modification_date as usize),
            ("documentState", document_state as usize),
            ("hasUnsavedChanges", document_has_unsaved as usize),
            ("updateChangeCount:", document_update_change_count as usize),
            ("changeCountTokenForSaveOperation:", document_change_token as usize),
            (
                "updateChangeCountWithToken:forSaveOperation:",
                document_update_with_token as usize,
            ),
            ("openWithCompletionHandler:", document_open as usize),
            ("saveToURL:forSaveOperation:completionHandler:", document_save as usize),
            ("closeWithCompletionHandler:", document_close as usize),
            ("revertToContentsOfURL:completionHandler:", document_revert as usize),
            ("autosaveWithCompletionHandler:", document_autosave as usize),
            ("readFromURL:error:", document_read_url as usize),
            (
                "writeContents:toURL:forSaveOperation:originalContentsURL:error:",
                document_write_contents as usize,
            ),
            (
                "writeContents:andAttributes:safelyToURL:forSaveOperation:error:",
                document_write_contents_safe as usize,
            ),
            ("contentsForType:error:", document_contents_for_type as usize),
            ("loadFromContents:ofType:error:", document_load_from_contents as usize),
            ("savingFileType", document_file_type as usize),
            ("fileNameExtensionForType:saveOperation:", document_extension as usize),
            ("undoManager", document_undo_manager as usize),
            ("setUndoManager:", document_set_undo_manager as usize),
            ("handleError:userInteractionPermitted:", document_handle_error as usize),
            ("finishedHandlingError:recovered:", document_finished_error as usize),
            (
                "userInteractionNoLongerPermittedForError:",
                stubs::ignore_object as usize,
            ),
            ("disableEditing", stubs::return_nothing as usize),
            ("enableEditing", stubs::return_nothing as usize),
            (
                "performAsynchronousFileAccessUsingBlock:",
                document_async_access as usize,
            ),
        ],
    );
}

define_property!(
    document_modification_date,
    document_set_modification_date,
    "fileModificationDate",
    copy,
    0
);
define_property!(document_undo_manager, document_set_undo_manager, "undoManager", id, 0);

fn url_to_path(url: Id) -> String {
    if url == 0 {
        String::new()
    } else {
        text_of(runtime::send(url, "path", &[]))
    }
}

fn write_error(out: *mut Id, message: &str) {
    if !out.is_null() {
        unsafe { *out = extras::error_autoreleased("NSCocoaErrorDomain", 256, message) };
    }
}

extern "C" fn document_init_url(this: Id, _: Sel, url: Id) -> Id {
    if url == 0 {
        counted::release(this);
        return 0;
    }
    property_set_object(this, "fileURL", url);
    property_set(this, "documentState", DOCUMENT_STATE_CLOSED as u64);
    this
}

extern "C" fn document_file_url(this: Id, _: Sel) -> Id {
    get_id(this, "fileURL")
}

extern "C" fn document_localized_name(this: Id, _: Sel) -> Id {
    let path = url_to_path(get_id(this, "fileURL"));
    let stem = Path::new(&path)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    string::make(stem)
}

extern "C" fn document_file_type(this: Id, _: Sel) -> Id {
    let path = url_to_path(get_id(this, "fileURL"));
    let extension = Path::new(&path)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("public.data");
    string::make(extension)
}

extern "C" fn document_state(this: Id, _: Sel) -> usize {
    property_get(this, "documentState").unwrap_or(DOCUMENT_STATE_CLOSED as u64) as usize
}

extern "C" fn document_has_unsaved(this: Id, _: Sel) -> bool {
    property_get(this, "changeCount").unwrap_or(0) != 0
}

extern "C" fn document_update_change_count(this: Id, _: Sel, change: isize) {
    let current = property_get(this, "changeCount").unwrap_or(0) as isize;
    let updated = match change {
        CHANGE_CLEARED => 0,
        1 => (current - 1).max(0),
        _ => current.saturating_add(1),
    };
    property_set(this, "changeCount", updated as u64);
}

extern "C" fn document_change_token(this: Id, _: Sel, _operation: isize) -> Id {
    collections::number_int(property_get(this, "changeCount").unwrap_or(0) as i64)
}

extern "C" fn document_update_with_token(this: Id, _: Sel, _token: Id, _operation: isize) {
    property_set(this, "changeCount", 0);
}

extern "C" fn document_read_url(this: Id, _: Sel, url: Id, error_out: *mut Id) -> bool {
    let path = url_to_path(url);
    match std::fs::read(&path) {
        Ok(bytes) => {
            let payload = counted::autorelease(data::make(&bytes));
            let file_type = runtime::send(this, "fileType", &[]);
            runtime::send(
                this,
                "loadFromContents:ofType:error:",
                &[payload, file_type, error_out as usize],
            ) & 0xFF
                != 0
        }
        Err(io_error) => {
            write_error(error_out, &format!("UIDocument read {path}: {io_error}"));
            false
        }
    }
}

extern "C" fn document_write_contents(
    _this: Id,
    _: Sel,
    contents: Id,
    url: Id,
    _operation: isize,
    _original: Id,
    error_out: *mut Id,
) -> bool {
    let path = url_to_path(url);
    if path.is_empty() || contents == 0 {
        write_error(error_out, "UIDocument missing URL or contents");
        return false;
    }
    let target = Path::new(&path);
    let Some(parent) = target.parent() else {
        write_error(error_out, "UIDocument invalid destination path");
        return false;
    };
    if let Err(io_error) = std::fs::create_dir_all(parent) {
        write_error(error_out, &format!("UIDocument create folder failed: {io_error}"));
        return false;
    }
    let sequence = SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let staged = parent.join(format!(".gamebridge-document-{}-{sequence}", std::process::id()));
    let bytes = data::bytes(contents);
    if let Err(io_error) = std::fs::write(&staged, &bytes).and_then(|()| std::fs::rename(&staged, target)) {
        let _ = std::fs::remove_file(&staged);
        write_error(error_out, &format!("UIDocument write {path}: {io_error}"));
        return false;
    }
    true
}

extern "C" fn document_write_contents_safe(
    this: Id,
    selector: Sel,
    contents: Id,
    _attributes: Id,
    url: Id,
    operation: isize,
    error_out: *mut Id,
) -> bool {
    document_write_contents(this, selector, contents, url, operation, 0, error_out)
}

extern "C" fn document_contents_for_type(_this: Id, _: Sel, _type_name: Id, _error_out: *mut Id) -> Id {
    counted::autorelease(data::make(&[]))
}

extern "C" fn document_load_from_contents(
    _this: Id,
    _: Sel,
    _contents: Id,
    _type_name: Id,
    _error_out: *mut Id,
) -> bool {
    true
}

extern "C" fn document_extension(_this: Id, _: Sel, type_name: Id, _operation: isize) -> Id {
    let text = text_of(type_name);
    string::make(text.rsplit('.').next().unwrap_or(&text))
}

extern "C" fn document_open(this: Id, _: Sel, completion: usize) {
    let url = get_id(this, "fileURL");
    let mut error: Id = 0;
    let ok = runtime::send(this, "readFromURL:error:", &[url, (&mut error as *mut Id) as usize]) & 0xFF != 0;
    if ok {
        property_set(this, "documentState", DOCUMENT_STATE_NORMAL as u64);
        property_set(this, "changeCount", 0);
    }
    call_block_later(completion, [usize::from(ok), 0, 0]);
}

extern "C" fn document_save(this: Id, _: Sel, url: Id, operation: isize, completion: usize) {
    let file_type = runtime::send(this, "savingFileType", &[]);
    let mut error: Id = 0;
    let contents = runtime::send(
        this,
        "contentsForType:error:",
        &[file_type, (&mut error as *mut Id) as usize],
    );
    let ok = contents != 0
        && runtime::send(
            this,
            "writeContents:toURL:forSaveOperation:originalContentsURL:error:",
            &[
                contents,
                url,
                operation as usize,
                get_id(this, "fileURL"),
                (&mut error as *mut Id) as usize,
            ],
        ) & 0xFF
            != 0;
    if ok {
        property_set_object(this, "fileURL", url);
        property_set(this, "documentState", DOCUMENT_STATE_NORMAL as u64);
        property_set(this, "changeCount", 0);
        property_set_object(this, "fileModificationDate", extras::date(extras::now_since_2001()));
    }
    call_block_later(completion, [usize::from(ok), 0, 0]);
}

extern "C" fn document_close(this: Id, _: Sel, completion: usize) {
    let url = get_id(this, "fileURL");
    let mut ok = true;
    if document_has_unsaved(this, 0) && url != 0 {
        let mut error: Id = 0;
        let file_type = runtime::send(this, "savingFileType", &[]);
        let contents = runtime::send(
            this,
            "contentsForType:error:",
            &[file_type, (&mut error as *mut Id) as usize],
        );
        ok = contents != 0
            && runtime::send(
                this,
                "writeContents:toURL:forSaveOperation:originalContentsURL:error:",
                &[contents, url, 1, url, (&mut error as *mut Id) as usize],
            ) & 0xFF
                != 0;
        if ok {
            property_set(this, "changeCount", 0);
        }
    }
    if ok {
        property_set(this, "documentState", DOCUMENT_STATE_CLOSED as u64);
    }
    call_block_later(completion, [usize::from(ok), 0, 0]);
}

extern "C" fn document_revert(this: Id, _: Sel, url: Id, completion: usize) {
    let mut error: Id = 0;
    let ok = runtime::send(this, "readFromURL:error:", &[url, (&mut error as *mut Id) as usize]) & 0xFF != 0;
    if ok {
        property_set(this, "changeCount", 0);
    }
    call_block_later(completion, [usize::from(ok), 0, 0]);
}

extern "C" fn document_autosave(this: Id, _: Sel, completion: usize) {
    if document_has_unsaved(this, 0) {
        document_save(this, 0, get_id(this, "fileURL"), 1, completion);
    } else {
        call_block_later(completion, [1, 0, 0]);
    }
}

extern "C" fn document_handle_error(this: Id, _: Sel, error: Id, _permitted: u8) {
    runtime::send(this, "finishedHandlingError:recovered:", &[error, 0]);
}

extern "C" fn document_finished_error(_this: Id, _: Sel, _error: Id, _recovered: u8) {}

extern "C" fn document_async_access(_this: Id, _: Sel, block: usize) {
    call_block_later(block, [0, 0, 0]);
}
