//! Apple Encrypted Archive (`AEA*`) C entry points: contexts, encrypted streams and signing.
//!
//! Used by `super::register`. Uses `super::byte_streams`, the `super::encryption_*` files and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: `register`, the context entry points, the stream entry points, signing,
//! and reading a whole archive from a stream.

use super::byte_streams::{
    read_at_bytes, read_at_up_to, read_exact_or_eof, read_up_to, seek_bytes, wrap_stream, write_all_bytes, ByteStream,
    ByteStreamKind,
};
use super::encryption_context::EncryptionContext;
use super::encryption_crypto::public_from_curve_secret;
use super::encryption_layout::{
    profile_is_signed, prologue_length, Prologue, FIXED_PROLOGUE_LENGTH, PROFILE_SIGNED_ONLY,
};
use super::encryption_open::{open_root, root_is_right, OpenedArchive};
use super::encryption_seal::sign_prologue;
use super::encryption_streams::{DecryptionReader, EncryptionWriter};
use super::{STATUS_ERROR, STATUS_OK};
use crate::loader::symbols::Registry;
use std::sync::atomic::Ordering;
use zeroize::Zeroizing;

/// Registers all `AEA*` context and encrypted byte-stream C entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AEAContextCreateWithProfile", context_create_with_profile as usize);
    registry.function(
        "AEAContextCreateWithEncryptedStream",
        context_create_with_encrypted_stream as usize,
    );
    registry.function("AEAContextDestroy", context_destroy as usize);
    registry.function("AEAContextGetFieldUInt", context_get_field_uint as usize);
    registry.function("AEAContextSetFieldUInt", context_set_field_uint as usize);
    registry.function("AEAContextGetFieldBlob", context_get_field_blob as usize);
    registry.function("AEAContextSetFieldBlob", context_set_field_blob as usize);
    registry.function("AEAContextGenerateFieldBlob", context_generate_field_blob as usize);
    registry.function("AEAContextDecryptAttributes", context_decrypt_attributes as usize);
    registry.function("AEAEncryptionOutputStreamOpen", encryption_output_stream_open as usize);
    registry.function(
        "AEAEncryptionOutputStreamOpenExisting",
        encryption_output_stream_open_existing as usize,
    );
    registry.function("AEADecryptionInputStreamOpen", decryption_input_stream_open as usize);
    registry.function(
        "AEADecryptionRandomAccessInputStreamOpen",
        decryption_random_access_input_stream_open as usize,
    );
    registry.function("AEAStreamSign", stream_sign as usize);
    registry.function(
        "AEAEncryptionOutputStreamCloseAndUpdateContext",
        byte_stream_close_and_update_context as usize,
    );
}

unsafe extern "C" fn context_create_with_profile(profile: u32) -> *mut EncryptionContext {
    boxed(EncryptionContext::for_profile(profile))
}

unsafe extern "C" fn context_create_with_encrypted_stream(source: *mut ByteStream) -> *mut EncryptionContext {
    if source.is_null() {
        return std::ptr::null_mut();
    }
    // The stream stands at the archive's first byte, and is left behind its prologue.
    boxed(read_prologue(source).and_then(|bytes| EncryptionContext::from_prologue(&bytes)))
}

unsafe extern "C" fn context_destroy(context: *mut EncryptionContext) {
    if !context.is_null() {
        drop(Box::from_raw(context));
    }
}

unsafe extern "C" fn context_get_field_uint(context: *const EncryptionContext, field: u32) -> u64 {
    context.as_ref().map_or(0, |context| context.number(field))
}

unsafe extern "C" fn context_set_field_uint(context: *mut EncryptionContext, field: u32, value: u64) -> i32 {
    status(context.as_mut().is_some_and(|context| context.set_number(field, value)))
}

unsafe extern "C" fn context_get_field_blob(
    context: *const EncryptionContext,
    field: u32,
    representation: u32,
    capacity: usize,
    buffer: *mut u8,
    size_out: *mut usize,
) -> i32 {
    let (Some(context), false) = (context.as_ref(), size_out.is_null()) else {
        return STATUS_ERROR;
    };
    let Ok(value) = context.bytes(field, representation) else {
        return STATUS_ERROR;
    };
    let value = value.unwrap_or_default();
    *size_out = value.len();
    if !buffer.is_null() && capacity > 0 {
        if capacity < value.len() {
            return STATUS_ERROR;
        }
        std::ptr::copy_nonoverlapping(value.as_ptr(), buffer, value.len());
    }
    STATUS_OK
}

unsafe extern "C" fn context_set_field_blob(
    context: *mut EncryptionContext,
    field: u32,
    representation: u32,
    buffer: *const u8,
    size: usize,
) -> i32 {
    let Some(context) = context.as_mut() else {
        return STATUS_ERROR;
    };
    if buffer.is_null() && size > 0 {
        return STATUS_ERROR;
    }
    let value = (size > 0).then(|| std::slice::from_raw_parts(buffer, size).to_vec());
    status(context.set_bytes(field, representation, value))
}

unsafe extern "C" fn context_generate_field_blob(context: *mut EncryptionContext, field: u32) -> i32 {
    status(context.as_mut().is_some_and(|context| context.generate(field)))
}

unsafe extern "C" fn context_decrypt_attributes(context: *mut EncryptionContext) -> i32 {
    status(
        context
            .as_mut()
            .is_some_and(|context| decrypt_attributes(context).is_some()),
    )
}

unsafe extern "C" fn encryption_output_stream_open(
    target: *mut ByteStream,
    context: *mut EncryptionContext,
    _flags: u64,
    _threads: i32,
) -> *mut ByteStream {
    let (false, Some(context)) = (target.is_null(), context.as_mut()) else {
        return std::ptr::null_mut();
    };
    writer(target, context, Vec::new(), false)
}

unsafe extern "C" fn encryption_output_stream_open_existing(
    target: *mut ByteStream,
    context: *mut EncryptionContext,
    _flags: u64,
    _threads: i32,
) -> *mut ByteStream {
    let (false, Some(context)) = (target.is_null(), context.as_mut()) else {
        return std::ptr::null_mut();
    };
    let Some(plaintext) = open_archive(target, context, false).and_then(|mut archive| archive.whole_plaintext()) else {
        return std::ptr::null_mut();
    };
    writer(target, context, plaintext, true)
}

unsafe extern "C" fn decryption_input_stream_open(
    source: *mut ByteStream,
    context: *mut EncryptionContext,
    _flags: u64,
    _threads: i32,
) -> *mut ByteStream {
    reader(source, context, false)
}

unsafe extern "C" fn decryption_random_access_input_stream_open(
    source: *mut ByteStream,
    context: *mut EncryptionContext,
    _limit: usize,
    _flags: u64,
    _threads: i32,
) -> *mut ByteStream {
    reader(source, context, true)
}

unsafe extern "C" fn stream_sign(stream: *mut ByteStream, context: *const EncryptionContext) -> i32 {
    let (false, Some(context)) = (stream.is_null(), context.as_ref()) else {
        return STATUS_ERROR;
    };
    // Apple asks for a context made from the stream to be signed, and crashes on a writer's own.
    status(context.is_from_stream() && sign_stream(stream, context).is_some())
}

/// Ends the archive an encryption stream is writing. Another kind of stream is refused and stays open.
unsafe extern "C" fn byte_stream_close_and_update_context(
    stream: *mut ByteStream,
    context: *mut EncryptionContext,
) -> i32 {
    if stream.is_null() {
        return STATUS_OK;
    }
    if !matches!((*stream).kind, ByteStreamKind::EncryptionOutput(_)) {
        return STATUS_ERROR;
    }
    let mut boxed = Box::from_raw(stream);
    let cancelled = boxed.cancelled.load(Ordering::Relaxed);
    match &mut boxed.kind {
        ByteStreamKind::EncryptionOutput(writer) if !cancelled => writer.finish(context.as_mut()),
        _ => STATUS_ERROR,
    }
}

/// The context as the app holds it, or null.
fn boxed(context: Option<EncryptionContext>) -> *mut EncryptionContext {
    context.map_or(std::ptr::null_mut(), |context| Box::into_raw(Box::new(context)))
}

fn status(done: bool) -> i32 {
    if done {
        STATUS_OK
    } else {
        STATUS_ERROR
    }
}

/// Reads no more of `source` than the prologue of its archive.
unsafe fn read_prologue(source: *mut ByteStream) -> Option<Vec<u8>> {
    let mut bytes = read_exact_or_eof(source, FIXED_PROLOGUE_LENGTH).ok()??;
    let length = prologue_length(&bytes)?;
    bytes.extend(read_exact_or_eof(source, length - FIXED_PROLOGUE_LENGTH).ok()??);
    Some(bytes)
}

/// Checks the root header of the context's stream and takes in what it says. A context that fails is
/// left as it was.
fn decrypt_attributes(context: &mut EncryptionContext) -> Option<()> {
    let prologue = Prologue::parse(&context.prologue)?;
    let main_key = context.reading_key(&prologue)?;
    let root = open_root(&prologue, &main_key, context.signing_public_key().as_deref())?;
    context.note_archive(&prologue, &root);
    Some(())
}

/// The prologue of the archive in `source`, not yet checked, and the stream left to go on behind it.
///
/// A stream already there, as one the context was made from is, or one that can't go back, is not
/// read again; any other is read from its start.
unsafe fn source_prologue(source: *mut ByteStream, context: &EncryptionContext) -> Option<Vec<u8>> {
    let length = context.prologue.len();
    if length > 0 {
        let Ok(position) = usize::try_from(seek_bytes(source, 0, libc::SEEK_CUR)) else {
            return Some(context.prologue.clone());
        };
        let mut before = vec![0; length];
        if let Some(start) = position.checked_sub(length).and_then(|start| i64::try_from(start).ok()) {
            if read_at_bytes(source, &mut before, start) == length as isize && before == context.prologue {
                return Some(before);
            }
        }
    }
    seek_bytes(source, 0, libc::SEEK_SET);
    read_prologue(source)
}

/// The prologue at the start of `source`, by positional reads.
unsafe fn positional_prologue(source: *mut ByteStream) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    read_at_up_to(source, 0, FIXED_PROLOGUE_LENGTH, &mut bytes).ok()?;
    let length = prologue_length(&bytes)?;
    read_at_up_to(source, bytes.len(), length - bytes.len(), &mut bytes).ok()?;
    (bytes.len() == length).then_some(bytes)
}

/// Opens the archive in `source`: its prologue and root header are checked first, and then no more
/// is read than the size the root header gives.
unsafe fn open_archive(
    source: *mut ByteStream,
    context: &mut EncryptionContext,
    random_access: bool,
) -> Option<OpenedArchive> {
    let mut bytes = if random_access {
        positional_prologue(source)?
    } else {
        source_prologue(source, context)?
    };
    let prologue = Prologue::parse(&bytes)?;
    let main_key = context.reading_key(&prologue)?;
    let root = open_root(&prologue, &main_key, context.signing_public_key().as_deref())?;
    let rest = usize::try_from(root.container_size).ok()?.checked_sub(bytes.len())?;
    if random_access {
        read_at_up_to(source, bytes.len(), rest, &mut bytes).ok()?;
    } else {
        read_up_to(source, rest, &mut bytes).ok()?;
    }
    let archive = OpenedArchive::open(bytes, &prologue, root, &main_key)?;
    context.note_archive(&prologue, &root);
    Some(archive)
}

unsafe fn reader(source: *mut ByteStream, context: *mut EncryptionContext, random_access: bool) -> *mut ByteStream {
    let (false, Some(context)) = (source.is_null(), context.as_mut()) else {
        return std::ptr::null_mut();
    };
    let Some(archive) = open_archive(source, context, random_access) else {
        return std::ptr::null_mut();
    };
    let failed = archive.is_broken_and_empty();
    wrap_stream(ByteStreamKind::DecryptionInput(Box::new(DecryptionReader {
        archive,
        offset: 0,
        random_access,
        failed,
    })))
}

/// A writing stream with the context's settings and fresh keys, whose main key the context takes.
fn writer(
    target: *mut ByteStream,
    context: &mut EncryptionContext,
    plaintext: Vec<u8>,
    rewrites: bool,
) -> *mut ByteStream {
    let Some(request) = context.seal_request() else {
        return std::ptr::null_mut();
    };
    context.note_writer(&request.main_key);
    wrap_stream(ByteStreamKind::EncryptionOutput(Box::new(EncryptionWriter {
        target,
        request,
        plaintext,
        rewrites,
    })))
}

/// Signs the archive in `stream`, writing only its signature slot.
///
/// On an encrypted profile the context must hold the key that encrypts a signature, as Apple's does.
/// Where there is a main key, the root header must carry the right HMAC before anything is signed.
unsafe fn sign_stream(stream: *mut ByteStream, context: &EncryptionContext) -> Option<()> {
    seek_bytes(stream, 0, libc::SEEK_SET);
    let mut prologue = Prologue::parse(&read_prologue(stream)?)?;
    let profile = prologue.profile();
    let private_key = context.signing_private_key()?;
    if !profile_is_signed(profile)
        || profile != context.profile()
        || !context.signing_keys_agree()
        || context.signing_public_key()? != public_from_curve_secret(private_key)?
    {
        return None;
    }
    let main_key = context.reading_key(&prologue);
    if main_key.as_ref().is_some_and(|key| !root_is_right(&prologue, key)) {
        return None;
    }
    let secret = if profile == PROFILE_SIGNED_ONLY {
        Zeroizing::new(Vec::new())
    } else {
        Zeroizing::new(context.given_signature_secret()?.to_vec())
    };
    sign_prologue(&mut prologue, Some(private_key), &secret)?;
    let offset = i64::try_from(prologue.signature_offset()).ok()?;
    if seek_bytes(stream, offset, libc::SEEK_SET) != offset {
        return None;
    }
    write_all_bytes(stream, &prologue.signature_slot).ok()
}
