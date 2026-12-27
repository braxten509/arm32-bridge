//! The standard password protection of PDF files: finding the file key and undoing it.
//!
//! Used by `loading` to open files and by `writer` to protect them. Uses `parser` for the `Encrypt` dictionary and the values it protects, and
//! `core_data::crypto` for the digests and ciphers.
//!
//! Main parts, in order: `Security` read from the dictionary, the key for revisions 2 to 4, the
//! key for revisions 5 and 6, protecting a new file, and `FileKey` working on objects.

use std::collections::HashMap;

use super::parser::{dict_lookup, follow, PdfObjectKey, PdfValue};
use crate::apple::core_data::crypto::{crypt, md5, Hash};

/// What short passwords are filled up with.
const PADDING: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08, 0x2E, 0x2E, 0x00,
    0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];
/// `kCCAlgorithmAES` and `kCCAlgorithmRC4`.
const AES: u32 = 0;
const RC4: u32 = 4;
const BLOCK: usize = 16;
/// `kCCOptionPKCS7Padding`.
const PADDED: u32 = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Method {
    Plain,
    Rc4,
    Aes128,
    Aes256,
}

pub(super) struct FileKey {
    key: Vec<u8>,
    strings: Method,
    streams: Method,
    /// Whether the document's metadata is protected too.
    metadata: bool,
}

/// The `Encrypt` dictionary of a file.
pub(super) struct Security {
    revision: i64,
    key_bytes: usize,
    owner: Vec<u8>,
    user: Vec<u8>,
    owner_key: Vec<u8>,
    user_key: Vec<u8>,
    pub(super) permissions: i32,
    identifier: Vec<u8>,
    strings: Method,
    streams: Method,
    metadata: bool,
}

impl Security {
    /// Reads the dictionary; `None` for a handler other than the standard one.
    pub(super) fn read(
        entries: &[(String, PdfValue)],
        identifier: Vec<u8>,
        table: &HashMap<PdfObjectKey, PdfValue>,
    ) -> Option<Self> {
        let value = |name: &str| dict_lookup(entries, name).map(|value| follow(value, table));
        if !matches!(value("Filter"), Some(PdfValue::Name(name)) if name == "Standard") {
            return None;
        }
        let number = |name: &str, fallback: i64| match value(name) {
            Some(PdfValue::Integer(number)) => *number,
            _ => fallback,
        };
        let string = |name: &str| match value(name) {
            Some(PdfValue::String(bytes)) => bytes.clone(),
            _ => Vec::new(),
        };
        let version = number("V", 0);
        // From version 4 the file says which crypt filter strings and streams go through.
        let filter = |use_name: &str| {
            if version < 4 {
                return Method::Rc4;
            }
            let Some(PdfValue::Name(chosen)) = value(use_name) else {
                return Method::Plain;
            };
            let Some(PdfValue::Dictionary(filters)) = value("CF") else {
                return Method::Plain;
            };
            let Some(PdfValue::Dictionary(filter)) = dict_lookup(filters, chosen).map(|entry| follow(entry, table))
            else {
                return Method::Plain;
            };
            match dict_lookup(filter, "CFM").map(|method| follow(method, table)) {
                Some(PdfValue::Name(name)) if name == "V2" => Method::Rc4,
                Some(PdfValue::Name(name)) if name == "AESV2" => Method::Aes128,
                Some(PdfValue::Name(name)) if name == "AESV3" => Method::Aes256,
                _ => Method::Plain,
            }
        };
        Some(Self {
            revision: number("R", 2),
            key_bytes: (number("Length", 40) / 8).clamp(5, 32) as usize,
            owner: string("O"),
            user: string("U"),
            owner_key: string("OE"),
            user_key: string("UE"),
            permissions: number("P", -1) as i32,
            identifier,
            strings: filter("StrF"),
            streams: filter("StmF"),
            metadata: !matches!(value("EncryptMetadata"), Some(PdfValue::Boolean(false))),
        })
    }

    /// The file key that `password` gives, as the user's password or the owner's.
    pub(super) fn open(&self, password: &[u8]) -> Option<FileKey> {
        let key = if self.revision >= 5 {
            self.long_key(password)
        } else {
            self.short_key(password)
                .or_else(|| self.short_key(&self.user_from_owner(password)))
        }?;
        Some(FileKey {
            key,
            strings: self.strings,
            streams: self.streams,
            metadata: self.metadata,
        })
    }

    /// Revisions 2 to 4: the key that `password` makes as the user's, right or not.
    fn user_file_key(&self, password: &[u8]) -> Vec<u8> {
        let length = if self.revision == 2 { 5 } else { self.key_bytes.min(16) };
        let mut input = padded(password).to_vec();
        input.extend_from_slice(&self.owner[..self.owner.len().min(32)]);
        input.extend_from_slice(&self.permissions.to_le_bytes());
        input.extend_from_slice(&self.identifier);
        if self.revision >= 4 && !self.metadata {
            input.extend_from_slice(&[0xFF; 4]);
        }
        let mut digest = md5(&input);
        if self.revision >= 3 {
            for _ in 0..50 {
                digest = md5(&digest[..length]);
            }
        }
        digest[..length].to_vec()
    }

    /// The same key, if the password is right.
    fn short_key(&self, password: &[u8]) -> Option<Vec<u8>> {
        let key = self.user_file_key(password);
        let right = if self.revision == 2 {
            stream_cipher(&key, &PADDING) == self.user
        } else {
            let mut input = PADDING.to_vec();
            input.extend_from_slice(&self.identifier);
            let mut check = md5(&input).to_vec();
            for round in 0..20u8 {
                check = stream_cipher(&key.iter().map(|byte| byte ^ round).collect::<Vec<_>>(), &check);
            }
            self.user.get(..16) == Some(&check[..])
        };
        right.then_some(key)
    }

    /// The user's password, as the owner's password unlocks it from `O`.
    fn user_from_owner(&self, password: &[u8]) -> Vec<u8> {
        let length = if self.revision == 2 { 5 } else { self.key_bytes.min(16) };
        let mut digest = md5(&padded(password));
        if self.revision >= 3 {
            for _ in 0..50 {
                digest = md5(&digest);
            }
        }
        let key = &digest[..length];
        let mut user = self.owner.clone();
        let rounds = if self.revision == 2 { 1 } else { 20u8 };
        for round in (0..rounds).rev() {
            user = stream_cipher(&key.iter().map(|byte| byte ^ round).collect::<Vec<_>>(), &user);
        }
        user
    }

    /// Revisions 5 and 6: the 256-bit key that `OE` or `UE` holds.
    fn long_key(&self, password: &[u8]) -> Option<Vec<u8>> {
        let password = &password[..password.len().min(127)];
        let (user, owner) = (self.user.get(..48)?, self.owner.get(..48)?);
        for (kept, locked, extra) in [(owner, &self.owner_key, user), (user, &self.user_key, &[][..])] {
            if self.long_hash(password, &kept[32..40], extra) == kept[..32] {
                let unlock = self.long_hash(password, &kept[40..48], extra);
                return crypt(true, AES, 0, &unlock, Some(&[0; BLOCK]), locked.get(..32)?).ok();
            }
        }
        None
    }

    fn long_hash(&self, password: &[u8], salt: &[u8], extra: &[u8]) -> Vec<u8> {
        let mut key = Hash::Sha256.digest(&[password, salt, extra].concat());
        if self.revision < 6 {
            return key;
        }
        let mut round = 0u32;
        loop {
            let once = [password, &key, extra].concat();
            let repeated = once.repeat(64);
            let Ok(mixed) = crypt(false, AES, 0, &key[..16], Some(&key[16..32]), &repeated) else {
                return key;
            };
            // A big number's remainder by three is that of its bytes added up.
            let sum: u32 = mixed[..16].iter().map(|&byte| u32::from(byte)).sum();
            let hash = [Hash::Sha256, Hash::Sha384, Hash::Sha512][(sum % 3) as usize];
            key = hash.digest(&mixed);
            round += 1;
            let last = u32::from(mixed[mixed.len() - 1]);
            if round >= 64 && last <= round - 32 {
                break;
            }
        }
        key.truncate(32);
        key
    }
}

/// The dictionary and file key that protect a new file with AES-128 (revision 4).
pub(super) fn protect(owner: &[u8], user: &[u8], permissions: i32, identifier: &[u8]) -> (String, FileKey) {
    let owner = if owner.is_empty() { user } else { owner };
    let mut digest = md5(&padded(owner));
    for _ in 0..50 {
        digest = md5(&digest);
    }
    // `O` is the user's password, encrypted under the owner's.
    let mut kept = padded(user).to_vec();
    for round in 0..20u8 {
        kept = stream_cipher(&digest.map(|byte| byte ^ round), &kept);
    }
    let security = Security {
        revision: 4,
        key_bytes: 16,
        owner: kept,
        user: Vec::new(),
        owner_key: Vec::new(),
        user_key: Vec::new(),
        permissions,
        identifier: identifier.to_vec(),
        strings: Method::Aes128,
        streams: Method::Aes128,
        metadata: true,
    };
    let key = security.user_file_key(user);
    let mut input = PADDING.to_vec();
    input.extend_from_slice(identifier);
    let mut check = md5(&input).to_vec();
    for round in 0..20u8 {
        check = stream_cipher(&key.iter().map(|byte| byte ^ round).collect::<Vec<_>>(), &check);
    }
    check.resize(32, 0);
    let hex = |bytes: &[u8]| bytes.iter().map(|byte| format!("{byte:02X}")).collect::<String>();
    let entries = format!(
        "<< /Filter /Standard /V 4 /R 4 /Length 128 /P {permissions} /O <{}> /U <{}> \
         /CF << /StdCF << /CFM /AESV2 /Length 16 /AuthEvent /DocOpen >> >> /StmF /StdCF /StrF /StdCF >>",
        hex(&security.owner),
        hex(&check)
    );
    let key = FileKey {
        key,
        strings: Method::Aes128,
        streams: Method::Aes128,
        metadata: true,
    };
    (entries, key)
}

fn padded(password: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    let kept = password.len().min(32);
    out[..kept].copy_from_slice(&password[..kept]);
    out[kept..].copy_from_slice(&PADDING[..32 - kept]);
    out
}

fn stream_cipher(key: &[u8], data: &[u8]) -> Vec<u8> {
    crypt(true, RC4, 0, key, None, data).unwrap_or_default()
}

impl FileKey {
    /// Before version 5 every object has a key of its own.
    fn object_key(&self, method: Method, object: PdfObjectKey) -> Vec<u8> {
        if method == Method::Aes256 {
            self.key.clone()
        } else {
            let mut input = self.key.clone();
            input.extend_from_slice(&object.0.to_le_bytes()[..3]);
            input.extend_from_slice(&object.1.to_le_bytes());
            if method == Method::Aes128 {
                input.extend_from_slice(b"sAlT");
            }
            md5(&input)[..(self.key.len() + 5).min(16)].to_vec()
        }
    }

    /// Encrypts the bytes of a string or stream of a new file's object, with AES.
    pub(super) fn seal(&self, object: PdfObjectKey, data: &[u8]) -> Vec<u8> {
        let key = self.object_key(Method::Aes128, object);
        // Any start block will do as long as different contents get different ones.
        let start = md5(&[&self.key[..], &md5(data)].concat());
        let mut out = start.to_vec();
        out.extend(crypt(false, AES, PADDED, &key, Some(&start), data).unwrap_or_default());
        out
    }

    fn decrypt(&self, method: Method, object: PdfObjectKey, data: &[u8]) -> Vec<u8> {
        if method == Method::Plain {
            return data.to_vec();
        }
        let key = self.object_key(method, object);
        if method == Method::Rc4 {
            return stream_cipher(&key, data);
        }
        if data.len() < 2 * BLOCK || !data.len().is_multiple_of(BLOCK) {
            return Vec::new();
        }
        let (start, rest) = data.split_at(BLOCK);
        let mut plain = crypt(true, AES, 0, &key, Some(start), rest).unwrap_or_default();
        let filled = plain.last().map_or(0, |&count| usize::from(count));
        plain.truncate(plain.len().saturating_sub(filled.min(BLOCK)));
        plain
    }

    /// Decrypts every string and stream of the object numbered `object`.
    pub(super) fn open_value(&self, object: PdfObjectKey, value: &mut PdfValue) {
        match value {
            PdfValue::String(bytes) => *bytes = self.decrypt(self.strings, object, bytes),
            PdfValue::Array(items) => {
                items.iter_mut().for_each(|item| self.open_value(object, item));
            }
            PdfValue::Dictionary(entries) => {
                entries.iter_mut().for_each(|(_, item)| self.open_value(object, item));
            }
            PdfValue::Stream { dictionary, bytes } => {
                let kind = dict_lookup(dictionary, "Type");
                let kind = |name: &str| matches!(kind, Some(PdfValue::Name(found)) if found == name);
                // Cross-reference streams are never protected.
                if !kind("XRef") && (self.metadata || !kind("Metadata")) {
                    *bytes = self.decrypt(self.streams, object, bytes);
                    dictionary
                        .iter_mut()
                        .for_each(|(_, item)| self.open_value(object, item));
                }
            }
            _ => {}
        }
    }
}
