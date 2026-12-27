//! A byte buffer for secrets that is wiped before its memory is given back.
//!
//! Used for private keys, derived keys, passwords and decrypted bytes by
//! `crate::apple::core_data::{keychain, security}`, `super::{key_engine, java_bytes, secure_channel}`.
//! Uses only the standard library.
//!
//! Such a buffer never grows: growing would leave a copy behind in the old memory. What cannot be
//! wiped are the copies the system's libraries and Apple-style objects make for themselves.
//!
//! Main parts, in order: `wipe` and `wipe_vector`, then `SecretBytes`.

use std::ops::{Deref, DerefMut};

/// Zeroes bytes in a way the compiler may not leave out.
pub(crate) fn wipe(bytes: &mut [u8]) {
    for byte in bytes {
        // SAFETY: a reference to one byte is a valid place to write it.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// Wipes everything a vector holds memory for, also what lies beyond its length.
pub(crate) fn wipe_vector(bytes: &mut Vec<u8>) {
    wipe(bytes);
    for byte in bytes.spare_capacity_mut() {
        // SAFETY: the spare capacity is memory the vector owns.
        unsafe { std::ptr::write_volatile(byte.as_mut_ptr(), 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// Owned secret bytes of a fixed size, wiped when dropped. It has no `Debug`, so it is never printed.
pub(crate) struct SecretBytes(Vec<u8>);

impl SecretBytes {
    /// A buffer of zeros to be filled in place.
    pub(crate) fn zeroed(length: usize) -> SecretBytes {
        SecretBytes(vec![0; length])
    }

    /// A buffer of its own holding a copy of `bytes`.
    pub(crate) fn copy_of(bytes: &[u8]) -> SecretBytes {
        SecretBytes(bytes.to_vec())
    }

    /// Takes over a vector some other code made, so that it is wiped too.
    pub(crate) fn from_vector(bytes: Vec<u8>) -> SecretBytes {
        SecretBytes(bytes)
    }

    /// The parts one after another, in memory reserved once.
    pub(crate) fn concat(parts: &[&[u8]]) -> SecretBytes {
        let mut joined = Vec::with_capacity(parts.iter().map(|part| part.len()).sum());
        for part in parts {
            joined.extend_from_slice(part);
        }
        SecretBytes(joined)
    }

    /// Shortens the bytes; what is cut off stays in this buffer and is wiped with it.
    pub(crate) fn truncate(&mut self, length: usize) {
        if let Some(cut) = self.0.get_mut(length..) {
            wipe(cut);
        }
        self.0.truncate(length);
    }
}

impl Clone for SecretBytes {
    fn clone(&self) -> SecretBytes {
        SecretBytes::copy_of(&self.0)
    }
}

impl Deref for SecretBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl DerefMut for SecretBytes {
    fn deref_mut(&mut self) -> &mut [u8] {
        &mut self.0
    }
}

impl Drop for SecretBytes {
    fn drop(&mut self) {
        wipe_vector(&mut self.0);
    }
}
