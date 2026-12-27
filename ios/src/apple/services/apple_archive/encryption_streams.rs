//! The states of the two kinds of encrypted byte stream: one that writes an archive and one that reads it.
//!
//! Used by `super::encryption` and `super::byte_streams`. Uses `super::{byte_streams, encryption_context,
//! encryption_open, encryption_seal}`.
//!
//! Main parts, in order: `EncryptionWriter` and `DecryptionReader`.

use super::byte_streams::{seek_bytes, truncate_stream, write_all_bytes, ByteStream};
use super::encryption_context::EncryptionContext;
use super::encryption_open::OpenedArchive;
use super::encryption_seal::{seal, SealRequest};
use super::{STATUS_ERROR, STATUS_OK};

/// Keeps the plain bytes until the stream closes, then writes the whole archive.
pub(super) struct EncryptionWriter {
    pub(super) target: *mut ByteStream,
    /// The keys and settings, fixed when the stream was opened.
    pub(super) request: SealRequest,
    pub(super) plaintext: Vec<u8>,
    /// Set when an archive is rewritten, which may leave it shorter than it was.
    pub(super) rewrites: bool,
}

impl EncryptionWriter {
    /// Buffers plaintext bytes until the encryption stream closes.
    pub(super) fn write(&mut self, bytes: &[u8]) -> isize {
        if self.plaintext.try_reserve(bytes.len()).is_err() {
            return -1;
        }
        self.plaintext.extend_from_slice(bytes);
        bytes.len() as isize
    }

    /// Writes the archive and tells `update_context` its sizes and identifier.
    pub(super) fn finish(&mut self, update_context: Option<&mut EncryptionContext>) -> i32 {
        let Some(sealed) = seal(&self.plaintext, &self.request) else {
            return STATUS_ERROR;
        };
        let prologue = sealed.prologue.encode();
        // SAFETY: the app keeps the target stream open until it has closed this one.
        let written = unsafe {
            // A new archive on a target that can't seek is written from where it stands; an old one
            // is only ever written over from its start.
            if seek_bytes(self.target, 0, libc::SEEK_SET) != 0 && self.rewrites {
                return STATUS_ERROR;
            }
            write_all_bytes(self.target, &prologue)
                .and_then(|()| write_all_bytes(self.target, &sealed.body))
                .and_then(|()| match self.rewrites {
                    true => truncate_stream(self.target, sealed.root.container_size),
                    false => Ok(()),
                })
        };
        if written.is_err() {
            return STATUS_ERROR;
        }
        if let Some(context) = update_context {
            context.note_written(&sealed.prologue, &sealed.root);
        }
        STATUS_OK
    }
}

/// Reads the plain bytes of an opened archive.
pub(super) struct DecryptionReader {
    pub(super) archive: OpenedArchive,
    pub(super) offset: u64,
    pub(super) random_access: bool,
    /// Whether a read has met damage, which closing then reports too.
    pub(super) failed: bool,
}

impl DecryptionReader {
    /// Reads sequential decrypted bytes into `output`.
    pub(super) fn read(&mut self, output: &mut [u8]) -> isize {
        // A sequential reader that has met damage gives nothing more.
        if self.failed && !self.random_access {
            return -1;
        }
        let Some((count, damaged)) = self.archive.read_at(self.offset, output) else {
            self.failed = true;
            return -1;
        };
        self.failed |= damaged;
        self.offset += count as u64;
        count as isize
    }

    /// Reads decrypted bytes at `offset` on a random-access decryption stream.
    pub(super) fn read_at(&mut self, output: &mut [u8], offset: i64) -> isize {
        let Some(offset) = u64::try_from(offset).ok().filter(|_| self.random_access) else {
            return -1;
        };
        let Some((count, damaged)) = self.archive.read_at(offset, output) else {
            self.failed = true;
            return -1;
        };
        self.failed |= damaged;
        count as isize
    }

    /// The status of closing the stream.
    pub(super) fn close(&self) -> i32 {
        if self.failed {
            STATUS_ERROR
        } else {
            STATUS_OK
        }
    }

    /// Repositions the read cursor on a random-access decryption stream.
    pub(super) fn seek(&mut self, offset: i64, origin: i32) -> i64 {
        if !self.random_access {
            return -1;
        }
        let base = match origin {
            libc::SEEK_SET => 0,
            libc::SEEK_CUR => self.offset,
            libc::SEEK_END => self.archive.length(),
            _ => return -1,
        };
        let next = i64::try_from(base)
            .ok()
            .and_then(|base| base.checked_add(offset))
            .filter(|&next| next >= 0);
        let Some(next) = next else {
            return -1;
        };
        self.offset = next as u64;
        next
    }
}
