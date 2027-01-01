//! File-backed `UIDocument` implementation with atomic saves, change tokens, and undo tracking.
//!
//! Used by `super::register` so iOS apps managing local or offline save files through `UIDocument`
//! can open, edit, track change counts from direct edits or `NSUndoManager`, atomically save,
//! revert, and close documents cleanly.
//!
//! Uses `super::helpers`, `document_changes`, `core_data::{data, string}`, `services::extras`,
//! `shared::{counted, object, properties, stubs, sweeper}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: state constants and atomic save counter, `register`, generated
//! properties, path/error helpers, and `UIDocument` file/lifecycle methods.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::helpers::{call_block_later, get_id, text_of, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::{data, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::{counted, stubs, sweeper};
use crate::apple_objects::runtime::{self, Id, Sel};

#[path = "document_changes.rs"]
mod changes;

const DOCUMENT_STATE_NORMAL: usize = 0;
const DOCUMENT_STATE_CLOSED: usize = 1 << 0;
const SAVE_FOR_OVERWRITING: isize = 1;
const MAX_CLOSE_SAVE_PASSES: usize = 4;
const BOOL_BYTE_MASK: usize = 0xFF;

static SAVE_SEQUENCE: AtomicUsize = AtomicUsize::new(1);

/// Registers the `UIDocument` class and its file-access methods.
pub(super) fn register() {
    let document = define_class("UIDocument", "NSObject", OBJECT_INSTANCE_SIZE);
    sweeper::sweep_releasing_class(document, changes::clean_up_document);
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
            ("hasUnsavedChanges", changes::document_has_unsaved as usize),
            ("updateChangeCount:", changes::document_update_change_count as usize),
            (
                "changeCountTokenForSaveOperation:",
                changes::document_change_token as usize,
            ),
            (
                "updateChangeCountWithToken:forSaveOperation:",
                changes::document_update_with_token as usize,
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
            ("undoManager", changes::document_undo_manager as usize),
            ("setUndoManager:", changes::document_set_undo_manager as usize),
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
            (
                "_gbDocumentUndoGroupClosed:",
                changes::document_undo_group_closed as usize,
            ),
            ("_gbDocumentDidUndo:", changes::document_did_undo as usize),
            ("_gbDocumentDidRedo:", changes::document_did_redo as usize),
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
            ) & BOOL_BYTE_MASK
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
    let succeeded =
        runtime::send(this, "readFromURL:error:", &[url, (&mut error as *mut Id) as usize]) & BOOL_BYTE_MASK != 0;
    if succeeded {
        property_set(this, "documentState", DOCUMENT_STATE_NORMAL as u64);
        runtime::send(this, "updateChangeCount:", &[changes::CHANGE_CLEARED as usize]);
    }
    call_block_later(completion, [usize::from(succeeded), 0, 0]);
}

fn save_once(document: Id, url: Id, original_url: Id, operation: isize) -> bool {
    let token = changes::capture_save_token(document, operation);
    let file_type = runtime::send(document, "savingFileType", &[]);
    let mut error: Id = 0;
    let contents = runtime::send(
        document,
        "contentsForType:error:",
        &[file_type, (&mut error as *mut Id) as usize],
    );
    let succeeded = contents != 0
        && runtime::send(
            document,
            "writeContents:toURL:forSaveOperation:originalContentsURL:error:",
            &[
                contents,
                url,
                operation as usize,
                original_url,
                (&mut error as *mut Id) as usize,
            ],
        ) & BOOL_BYTE_MASK
            != 0;
    if succeeded {
        runtime::send(
            document,
            "updateChangeCountWithToken:forSaveOperation:",
            &[token, operation as usize],
        );
    }
    if token != 0 {
        counted::release(token);
    }
    succeeded
}

extern "C" fn document_save(this: Id, _: Sel, url: Id, operation: isize, completion: usize) {
    let succeeded = save_once(this, url, get_id(this, "fileURL"), operation);
    if succeeded {
        property_set_object(this, "fileURL", url);
        property_set(this, "documentState", DOCUMENT_STATE_NORMAL as u64);
        property_set_object(this, "fileModificationDate", extras::date(extras::now_since_2001()));
    }
    call_block_later(completion, [usize::from(succeeded), 0, 0]);
}

extern "C" fn document_close(this: Id, _: Sel, completion: usize) {
    let url = get_id(this, "fileURL");
    let mut succeeded = true;
    for _ in 0..MAX_CLOSE_SAVE_PASSES {
        if !changes::document_has_unsaved(this, 0) {
            break;
        }
        if url == 0 || !save_once(this, url, url, SAVE_FOR_OVERWRITING) {
            succeeded = false;
            break;
        }
    }
    succeeded = succeeded && !changes::document_has_unsaved(this, 0);
    if succeeded {
        property_set(this, "documentState", DOCUMENT_STATE_CLOSED as u64);
    }
    call_block_later(completion, [usize::from(succeeded), 0, 0]);
}

extern "C" fn document_revert(this: Id, _: Sel, url: Id, completion: usize) {
    let mut error: Id = 0;
    let succeeded =
        runtime::send(this, "readFromURL:error:", &[url, (&mut error as *mut Id) as usize]) & BOOL_BYTE_MASK != 0;
    if succeeded {
        runtime::send(this, "updateChangeCount:", &[changes::CHANGE_CLEARED as usize]);
    }
    call_block_later(completion, [usize::from(succeeded), 0, 0]);
}

extern "C" fn document_autosave(this: Id, _: Sel, completion: usize) {
    if changes::document_has_unsaved(this, 0) {
        document_save(this, 0, get_id(this, "fileURL"), SAVE_FOR_OVERWRITING, completion);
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
