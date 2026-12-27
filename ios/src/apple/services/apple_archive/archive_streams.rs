//! Apple Archive entry streams (`AAArchiveStream*`, `AACustomArchiveStream*`).
//!
//! Used by `super::register` and `super::directory_archive`. Uses
//! `super::{byte_streams, directory_archive, headers, metadata}` and `crate::loader::symbols`.
//!
//! Main parts, in order: `register`, callback and stream state types, encode/decode/convert/custom
//! C entry points, and `AAArchiveStreamProcess`.

use super::byte_streams::{read_exact_or_eof, write_all_bytes, ByteStream};
use super::directory_archive::{ExtractState, KEY_PATH};
use super::headers::{into_header_pointer, ArchiveHeaderData, HeaderValue};
use super::metadata::FieldKeySetData;
use super::{
    host_path_from_pointer, MESSAGE_CONVERT_EXCLUDE, MESSAGE_DECODE_READING, MESSAGE_ENCODE_WRITING,
    MESSAGE_PROCESS_EXCLUDE, MESSAGE_STATUS_CANCEL, MESSAGE_STATUS_OK, MESSAGE_STATUS_SKIP, STATUS_ERROR, STATUS_OK,
};
use crate::loader::symbols::Registry;
use std::collections::VecDeque;
use std::ffi::CString;
use std::sync::atomic::{AtomicBool, Ordering};

/// Registers Apple Archive entry-stream and directory-archiving C entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AAEncodeArchiveOutputStreamOpen", encode_archive_stream_open as usize);
    registry.function("AADecodeArchiveInputStreamOpen", decode_archive_stream_open as usize);
    registry.function("AAExtractArchiveOutputStreamOpen", extract_archive_stream_open as usize);
    registry.function("AAConvertArchiveOutputStreamOpen", convert_archive_stream_open as usize);
    registry.function("AAArchiveStreamWriteHeader", archive_stream_write_header as usize);
    registry.function("AAArchiveStreamWriteBlob", archive_stream_write_blob as usize);
    registry.function("AAArchiveStreamReadHeader", archive_stream_read_header as usize);
    registry.function("AAArchiveStreamReadBlob", archive_stream_read_blob as usize);
    registry.function("AAArchiveStreamCancel", archive_stream_cancel as usize);
    registry.function("AAArchiveStreamClose", archive_stream_close as usize);
    registry.function("AAArchiveStreamProcess", archive_stream_process as usize);
    registry.function("AACustomArchiveStreamOpen", custom_archive_stream_open as usize);
    registry.function("AACustomArchiveStreamSetData", custom_archive_stream_set_data as usize);
    registry.function(
        "AACustomArchiveStreamSetCloseProc",
        custom_archive_stream_set_close as usize,
    );
    registry.function(
        "AACustomArchiveStreamSetCancelProc",
        custom_archive_stream_set_cancel as usize,
    );
    registry.function(
        "AACustomArchiveStreamSetWriteHeaderProc",
        custom_archive_stream_set_write_header as usize,
    );
    registry.function(
        "AACustomArchiveStreamSetWriteBlobProc",
        custom_archive_stream_set_write_blob as usize,
    );
    registry.function(
        "AACustomArchiveStreamSetReadHeaderProc",
        custom_archive_stream_set_read_header as usize,
    );
    registry.function(
        "AACustomArchiveStreamSetReadBlobProc",
        custom_archive_stream_set_read_blob as usize,
    );
    super::directory_archive::register(registry);
}

pub(super) type MessageProc =
    unsafe extern "C" fn(*mut libc::c_void, u32, *const libc::c_char, *mut libc::c_void) -> i32;
type CloseProc = unsafe extern "C" fn(*mut libc::c_void) -> i32;
type CancelProc = unsafe extern "C" fn(*mut libc::c_void);
type WriteHeaderProc = unsafe extern "C" fn(*mut libc::c_void, *mut ArchiveHeaderData) -> i32;
type WriteBlobProc = unsafe extern "C" fn(*mut libc::c_void, u32, *const u8, usize) -> i32;
type ReadHeaderProc = unsafe extern "C" fn(*mut libc::c_void, *mut *mut ArchiveHeaderData) -> i32;
type ReadBlobProc = unsafe extern "C" fn(*mut libc::c_void, u32, *mut u8, usize) -> i32;

#[derive(Clone, Copy)]
pub(super) struct FilterHook {
    pub(super) context: *mut libc::c_void,
    pub(super) callback: Option<MessageProc>,
}

impl FilterHook {
    /// Invokes the optional entry filter callback, returning `MESSAGE_STATUS_OK` when absent.
    pub(super) unsafe fn send(&self, message: u32, path: &str, data: *mut libc::c_void) -> i32 {
        let Some(callback) = self.callback else {
            return MESSAGE_STATUS_OK;
        };
        let path_text = CString::new(path).unwrap_or_default();
        callback(self.context, message, path_text.as_ptr(), data)
    }
}

#[derive(Default)]
struct CustomArchiveCallbacks {
    data: *mut libc::c_void,
    close: Option<CloseProc>,
    cancel: Option<CancelProc>,
    write_header: Option<WriteHeaderProc>,
    write_blob: Option<WriteBlobProc>,
    read_header: Option<ReadHeaderProc>,
    read_blob: Option<ReadBlobProc>,
}

enum ArchiveStreamKind {
    Encode {
        target: *mut ByteStream,
        filter: FilterHook,
        pending_blobs: VecDeque<(u32, u64)>,
    },
    Decode {
        source: *mut ByteStream,
        filter: FilterHook,
        pending_blobs: VecDeque<(u32, u64)>,
    },
    Extract(ExtractState),
    Convert {
        target: *mut ArchiveStream,
        inserted: Vec<u32>,
        removed: Vec<u32>,
        filter: FilterHook,
        skip_current: bool,
    },
    Custom(CustomArchiveCallbacks),
}

pub(super) struct ArchiveStream {
    cancelled: AtomicBool,
    kind: ArchiveStreamKind,
}

fn wrap_archive_stream(kind: ArchiveStreamKind) -> *mut ArchiveStream {
    Box::into_raw(Box::new(ArchiveStream {
        cancelled: AtomicBool::new(false),
        kind,
    }))
}

unsafe extern "C" fn encode_archive_stream_open(
    target: *mut ByteStream,
    context: *mut libc::c_void,
    callback: Option<MessageProc>,
    _flags: u64,
    _threads: i32,
) -> *mut ArchiveStream {
    if target.is_null() {
        return std::ptr::null_mut();
    }
    wrap_archive_stream(ArchiveStreamKind::Encode {
        target,
        filter: FilterHook { context, callback },
        pending_blobs: VecDeque::new(),
    })
}

unsafe extern "C" fn decode_archive_stream_open(
    source: *mut ByteStream,
    context: *mut libc::c_void,
    callback: Option<MessageProc>,
    _flags: u64,
    _threads: i32,
) -> *mut ArchiveStream {
    if source.is_null() {
        return std::ptr::null_mut();
    }
    wrap_archive_stream(ArchiveStreamKind::Decode {
        source,
        filter: FilterHook { context, callback },
        pending_blobs: VecDeque::new(),
    })
}

unsafe extern "C" fn extract_archive_stream_open(
    directory: *const libc::c_char,
    context: *mut libc::c_void,
    callback: Option<MessageProc>,
    flags: u64,
    _threads: i32,
) -> *mut ArchiveStream {
    let Some(base) = host_path_from_pointer(directory) else {
        return std::ptr::null_mut();
    };
    let Some(state) = ExtractState::new(base, FilterHook { context, callback }, flags) else {
        return std::ptr::null_mut();
    };
    wrap_archive_stream(ArchiveStreamKind::Extract(state))
}

unsafe extern "C" fn convert_archive_stream_open(
    target: *mut ArchiveStream,
    inserted: *const FieldKeySetData,
    removed: *const FieldKeySetData,
    context: *mut libc::c_void,
    callback: Option<MessageProc>,
    _flags: u64,
    _threads: i32,
) -> *mut ArchiveStream {
    if target.is_null() {
        return std::ptr::null_mut();
    }
    let inserted_keys = if inserted.is_null() {
        Vec::new()
    } else {
        (*inserted).keys.clone()
    };
    let removed_keys = if removed.is_null() {
        Vec::new()
    } else {
        (*removed).keys.clone()
    };
    wrap_archive_stream(ArchiveStreamKind::Convert {
        target,
        inserted: inserted_keys,
        removed: removed_keys,
        filter: FilterHook { context, callback },
        skip_current: false,
    })
}

pub(super) unsafe extern "C" fn archive_stream_write_header(
    stream: *mut ArchiveStream,
    header: *mut ArchiveHeaderData,
) -> i32 {
    if stream.is_null() || header.is_null() || (*stream).cancelled.load(Ordering::Relaxed) {
        return STATUS_ERROR;
    }
    match &mut (*stream).kind {
        ArchiveStreamKind::Encode {
            target,
            filter,
            pending_blobs,
        } => {
            let relative = (*header).string_for_key(KEY_PATH).unwrap_or_default();
            let decision = filter.send(MESSAGE_ENCODE_WRITING, &relative, header.cast());
            if decision == MESSAGE_STATUS_CANCEL {
                return STATUS_ERROR;
            }
            let encoded = (*header).encoded_bytes().to_vec();
            if write_all_bytes(*target, &encoded).is_err() {
                return STATUS_ERROR;
            }
            pending_blobs.clear();
            for entry in (*header).blob_fields() {
                if entry.1 > 0 {
                    pending_blobs.push_back(entry);
                }
            }
            STATUS_OK
        }
        ArchiveStreamKind::Extract(state) => state.begin_entry(&*header),
        ArchiveStreamKind::Convert {
            target,
            inserted,
            removed,
            filter,
            skip_current,
        } => {
            let mut converted = (*header).clone();
            for &key in removed.iter() {
                converted.remove_by_key(key);
            }
            for &key in inserted.iter() {
                if converted.index_of_key(key).is_none() {
                    converted.set_field(u32::MAX, key, HeaderValue::Flag);
                }
            }
            let relative = converted.string_for_key(KEY_PATH).unwrap_or_default();
            let decision = filter.send(
                MESSAGE_CONVERT_EXCLUDE,
                &relative,
                (&mut converted as *mut ArchiveHeaderData).cast(),
            );
            if decision == MESSAGE_STATUS_CANCEL {
                return STATUS_ERROR;
            }
            if decision == MESSAGE_STATUS_SKIP {
                *skip_current = true;
                return STATUS_OK;
            }
            *skip_current = false;
            archive_stream_write_header(*target, &mut converted)
        }
        ArchiveStreamKind::Custom(custom) => custom
            .write_header
            .map_or(STATUS_ERROR, |callback| callback(custom.data, header)),
        ArchiveStreamKind::Decode { .. } => STATUS_ERROR,
    }
}

pub(super) unsafe extern "C" fn archive_stream_write_blob(
    stream: *mut ArchiveStream,
    key: u32,
    buffer: *const u8,
    count: usize,
) -> i32 {
    if stream.is_null() || (buffer.is_null() && count > 0) || (*stream).cancelled.load(Ordering::Relaxed) {
        return STATUS_ERROR;
    }
    let slice = if count == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(buffer, count)
    };
    match &mut (*stream).kind {
        ArchiveStreamKind::Encode {
            target, pending_blobs, ..
        } => {
            if write_all_bytes(*target, slice).is_err() {
                return STATUS_ERROR;
            }
            if let Some(front) = pending_blobs.front_mut() {
                if front.0 == key {
                    front.1 = front.1.saturating_sub(count as u64);
                    if front.1 == 0 {
                        pending_blobs.pop_front();
                    }
                }
            }
            STATUS_OK
        }
        ArchiveStreamKind::Extract(state) => state.write_blob(key, slice),
        ArchiveStreamKind::Convert {
            target,
            removed,
            skip_current,
            ..
        } => {
            if *skip_current || removed.contains(&key) {
                return STATUS_OK;
            }
            archive_stream_write_blob(*target, key, buffer, count)
        }
        ArchiveStreamKind::Custom(custom) => custom
            .write_blob
            .map_or(STATUS_ERROR, |callback| callback(custom.data, key, buffer, count)),
        ArchiveStreamKind::Decode { .. } => STATUS_ERROR,
    }
}

unsafe extern "C" fn archive_stream_read_header(
    stream: *mut ArchiveStream,
    header_out: *mut *mut ArchiveHeaderData,
) -> i32 {
    if stream.is_null() || header_out.is_null() || (*stream).cancelled.load(Ordering::Relaxed) {
        return STATUS_ERROR;
    }
    *header_out = std::ptr::null_mut();
    match &mut (*stream).kind {
        ArchiveStreamKind::Decode {
            source,
            filter,
            pending_blobs,
        } => {
            while let Some((_, mut remaining)) = pending_blobs.pop_front() {
                while remaining > 0 {
                    let chunk = remaining.min(16_384) as usize;
                    if read_exact_or_eof(*source, chunk).ok().flatten().is_none() {
                        return STATUS_ERROR;
                    }
                    remaining -= chunk as u64;
                }
            }
            let Some(prefix) = (match read_exact_or_eof(*source, 6) {
                Ok(value) => value,
                Err(()) => return STATUS_ERROR,
            }) else {
                return 0;
            };
            let declared_size = usize::from(u16::from_le_bytes([prefix[4], prefix[5]]));
            if declared_size < 6 {
                return STATUS_ERROR;
            }
            let mut full = prefix;
            if declared_size > 6 {
                let Ok(Some(body)) = read_exact_or_eof(*source, declared_size - 6) else {
                    return STATUS_ERROR;
                };
                full.extend_from_slice(&body);
            }
            let Some(mut header) = ArchiveHeaderData::decode(&full) else {
                return STATUS_ERROR;
            };
            let relative = header.string_for_key(KEY_PATH).unwrap_or_default();
            let decision = filter.send(
                MESSAGE_DECODE_READING,
                &relative,
                (&mut header as *mut ArchiveHeaderData).cast(),
            );
            if decision == MESSAGE_STATUS_CANCEL {
                return STATUS_ERROR;
            }
            for entry in header.blob_fields() {
                if entry.1 > 0 {
                    pending_blobs.push_back(entry);
                }
            }
            *header_out = into_header_pointer(header);
            1
        }
        ArchiveStreamKind::Custom(custom) => custom
            .read_header
            .map_or(STATUS_ERROR, |callback| callback(custom.data, header_out)),
        _ => STATUS_ERROR,
    }
}

unsafe extern "C" fn archive_stream_read_blob(
    stream: *mut ArchiveStream,
    key: u32,
    buffer: *mut u8,
    count: usize,
) -> i32 {
    if stream.is_null() || (buffer.is_null() && count > 0) || (*stream).cancelled.load(Ordering::Relaxed) {
        return STATUS_ERROR;
    }
    match &mut (*stream).kind {
        ArchiveStreamKind::Decode {
            source, pending_blobs, ..
        } => {
            if count == 0 {
                return STATUS_OK;
            }
            let Ok(Some(bytes)) = read_exact_or_eof(*source, count) else {
                return STATUS_ERROR;
            };
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, count);
            if let Some(front) = pending_blobs.front_mut() {
                if front.0 == key {
                    front.1 = front.1.saturating_sub(count as u64);
                    if front.1 == 0 {
                        pending_blobs.pop_front();
                    }
                }
            }
            STATUS_OK
        }
        ArchiveStreamKind::Custom(custom) => custom
            .read_blob
            .map_or(STATUS_ERROR, |callback| callback(custom.data, key, buffer, count)),
        _ => STATUS_ERROR,
    }
}

unsafe extern "C" fn archive_stream_cancel(stream: *mut ArchiveStream) {
    if stream.is_null() {
        return;
    }
    (*stream).cancelled.store(true, Ordering::Relaxed);
    if let ArchiveStreamKind::Custom(custom) = &(*stream).kind {
        if let Some(callback) = custom.cancel {
            callback(custom.data);
        }
    }
}

unsafe extern "C" fn archive_stream_close(stream: *mut ArchiveStream) -> i32 {
    if stream.is_null() {
        return STATUS_OK;
    }
    let mut boxed = Box::from_raw(stream);
    match &mut boxed.kind {
        ArchiveStreamKind::Extract(state) => state.finish_active(),
        ArchiveStreamKind::Custom(custom) => custom.close.map_or(STATUS_OK, |callback| callback(custom.data)),
        _ => STATUS_OK,
    }
}

unsafe extern "C" fn archive_stream_process(
    input: *mut ArchiveStream,
    output: *mut ArchiveStream,
    context: *mut libc::c_void,
    callback: Option<MessageProc>,
    _flags: u64,
    _threads: i32,
) -> isize {
    if input.is_null() || output.is_null() {
        return -1;
    }
    let filter = FilterHook { context, callback };
    let mut processed = 0isize;
    let mut scratch = vec![0u8; 65_536];
    loop {
        let mut header: *mut ArchiveHeaderData = std::ptr::null_mut();
        let status = archive_stream_read_header(input, &mut header);
        if status < 0 {
            return -1;
        }
        if status == 0 || header.is_null() {
            return processed;
        }
        let mut mutable_header = *Box::from_raw(header);
        let relative = mutable_header.string_for_key(KEY_PATH).unwrap_or_default();
        let decision = filter.send(
            MESSAGE_PROCESS_EXCLUDE,
            &relative,
            (&mut mutable_header as *mut ArchiveHeaderData).cast(),
        );
        if decision == MESSAGE_STATUS_CANCEL {
            return -1;
        }
        let blobs = mutable_header.blob_fields();
        if decision == MESSAGE_STATUS_SKIP {
            for (key, mut remaining) in blobs {
                while remaining > 0 {
                    let take = remaining.min(scratch.len() as u64) as usize;
                    if archive_stream_read_blob(input, key, scratch.as_mut_ptr(), take) < 0 {
                        return -1;
                    }
                    remaining -= take as u64;
                }
            }
            continue;
        }
        if archive_stream_write_header(output, &mut mutable_header) < 0 {
            return -1;
        }
        for (key, mut remaining) in blobs {
            while remaining > 0 {
                let take = remaining.min(scratch.len() as u64) as usize;
                if archive_stream_read_blob(input, key, scratch.as_mut_ptr(), take) < 0 {
                    return -1;
                }
                if archive_stream_write_blob(output, key, scratch.as_ptr(), take) < 0 {
                    return -1;
                }
                remaining -= take as u64;
            }
        }
        processed += 1;
    }
}

unsafe extern "C" fn custom_archive_stream_open() -> *mut ArchiveStream {
    wrap_archive_stream(ArchiveStreamKind::Custom(CustomArchiveCallbacks::default()))
}

unsafe extern "C" fn custom_archive_stream_set_data(stream: *mut ArchiveStream, data: *mut libc::c_void) {
    if !stream.is_null() {
        if let ArchiveStreamKind::Custom(custom) = &mut (*stream).kind {
            custom.data = data;
        }
    }
}

unsafe extern "C" fn custom_archive_stream_set_close(stream: *mut ArchiveStream, callback: CloseProc) {
    if !stream.is_null() {
        if let ArchiveStreamKind::Custom(custom) = &mut (*stream).kind {
            custom.close = Some(callback);
        }
    }
}

unsafe extern "C" fn custom_archive_stream_set_cancel(stream: *mut ArchiveStream, callback: CancelProc) {
    if !stream.is_null() {
        if let ArchiveStreamKind::Custom(custom) = &mut (*stream).kind {
            custom.cancel = Some(callback);
        }
    }
}

unsafe extern "C" fn custom_archive_stream_set_write_header(stream: *mut ArchiveStream, callback: WriteHeaderProc) {
    if !stream.is_null() {
        if let ArchiveStreamKind::Custom(custom) = &mut (*stream).kind {
            custom.write_header = Some(callback);
        }
    }
}

unsafe extern "C" fn custom_archive_stream_set_write_blob(stream: *mut ArchiveStream, callback: WriteBlobProc) {
    if !stream.is_null() {
        if let ArchiveStreamKind::Custom(custom) = &mut (*stream).kind {
            custom.write_blob = Some(callback);
        }
    }
}

unsafe extern "C" fn custom_archive_stream_set_read_header(stream: *mut ArchiveStream, callback: ReadHeaderProc) {
    if !stream.is_null() {
        if let ArchiveStreamKind::Custom(custom) = &mut (*stream).kind {
            custom.read_header = Some(callback);
        }
    }
}

unsafe extern "C" fn custom_archive_stream_set_read_blob(stream: *mut ArchiveStream, callback: ReadBlobProc) {
    if !stream.is_null() {
        if let ArchiveStreamKind::Custom(custom) = &mut (*stream).kind {
            custom.read_blob = Some(callback);
        }
    }
}
