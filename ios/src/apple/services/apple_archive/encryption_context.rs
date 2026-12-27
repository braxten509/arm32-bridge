//! An `AEAContext`: the settings and keys of one encrypted archive, and the main key that comes of them.
//!
//! Used by `super::encryption` and `super::encryption_streams`. Uses
//! `super::{compression_payloads, encryption_crypto, encryption_layout, encryption_seal}`.
//!
//! Main parts, in order: the field numbers, `EncryptionContext` with its number fields and its byte
//! fields, what writing and reading need of the keys, and what a written or read archive tells it.

use std::collections::BTreeMap;

use zeroize::Zeroizing;

use super::compression_payloads::{algorithm_from_code_byte, is_known_compression_algorithm};
use super::encryption_crypto::{
    curve_agreement, ephemeral_curve_agreement, hkdf_sha256, parse_curve_public, parse_curve_secret,
    public_from_curve_secret, random_bytes, scrypt_derive, standard_public_key, KEY_LENGTH, SALT_LENGTH,
};
use super::encryption_layout::{
    profile_is_signed, signature_secret, Prologue, RootHeader, LEAST_SEGMENTS_PER_CLUSTER, LEAST_SEGMENT_SIZE,
    MOST_AUTHENTICATION_BYTES, MOST_CHECKSUM_MODE, MOST_SEGMENTS_PER_CLUSTER, MOST_SEGMENT_SIZE, PROFILE_ECDHE,
    PROFILE_ECDHE_SIGNED, PROFILE_SCRYPT, PROFILE_SIGNED_ONLY, PROFILE_SYMMETRIC, PROFILE_SYMMETRIC_SIGNED,
};
use super::encryption_seal::SealRequest;
use super::COMPRESSION_LZFSE;
use crate::apple::core_data::crypto::Hash;

const FIELD_PROFILE: u32 = 0;
const FIELD_PADDING_SIZE: u32 = 1;
const FIELD_CHECKSUM_MODE: u32 = 2;
const FIELD_COMPRESSION_ALGORITHM: u32 = 3;
const FIELD_COMPRESSION_BLOCK_SIZE: u32 = 4;
const FIELD_AUTHENTICATION_DATA: u32 = 5;
const FIELD_MAIN_KEY: u32 = 6;
const FIELD_SIGNING_PUBLIC_KEY: u32 = 7;
const FIELD_SIGNING_PRIVATE_KEY: u32 = 8;
const FIELD_SYMMETRIC_KEY: u32 = 9;
const FIELD_RECIPIENT_PUBLIC_KEY: u32 = 10;
const FIELD_RECIPIENT_PRIVATE_KEY: u32 = 11;
const FIELD_SIGNATURE_ENCRYPTION_KEY: u32 = 12;
const FIELD_RAW_SIZE: u32 = 13;
const FIELD_CONTAINER_SIZE: u32 = 14;
const FIELD_SEGMENTS_PER_CLUSTER: u32 = 17;
const FIELD_ARCHIVE_IDENTIFIER: u32 = 18;
const FIELD_PASSWORD: u32 = 19;

/// The form of a value that is its bytes as they are.
const REPRESENTATION_RAW: u32 = 0;
/// The form of an elliptic-curve key as its X9.63 bytes.
const REPRESENTATION_X963: u32 = 1;
/// Bytes of an X9.63 public key, and of a private one.
const X963_PUBLIC_LENGTH: usize = 65;
const X963_PRIVATE_LENGTH: usize = 97;
/// The smallest padding size that means "a multiple of this"; 0 and 1 name ways of their own.
const LEAST_PADDING_MULTIPLE: u64 = 16;
const DEFAULT_SEGMENT_SIZE: u64 = 1 << 20;
const DEFAULT_SEGMENTS_PER_CLUSTER: u32 = 256;
const DEFAULT_CHECKSUM_MODE: u64 = 2;
/// The scrypt cost of strength 0 as a power of two; each step of strength is four times more.
/// The four strengths take 16, 64, 256 and 1024 MiB; a file that claims more is refused before any.
const LEAST_SCRYPT_COST_LOG2: u8 = 14;
const MOST_SCRYPT_STRENGTH: u8 = 3;
const SCRYPT_BLOCK_SIZE: usize = 8;
const SCRYPT_PARALLELISM: usize = 1;
/// A made password is so many groups of so many digits, with a hyphen between groups.
const PASSWORD_GROUPS: usize = 6;
const PASSWORD_GROUP_LENGTH: usize = 5;
/// The first random byte that would make some digits likelier than others, so is left out.
const FIRST_UNEVEN_BYTE: u8 = 250;

/// The settings and keys behind an `AEAContext`.
#[derive(Clone)]
pub(super) struct EncryptionContext {
    profile: u32,
    scrypt_strength: u8,
    padding_size: u64,
    checksum_mode: u64,
    compression_algorithm: u32,
    compression_block_size: u64,
    segments_per_cluster: u32,
    raw_size: u64,
    container_size: u64,
    /// The byte fields that are set, by their field number; each is wiped when it goes.
    values: BTreeMap<u32, Zeroizing<Vec<u8>>>,
    /// Whether the signing public key is one a writer worked out, which a new private key replaces.
    public_key_derived: bool,
    /// Whether the context was made from an encrypted stream, as signing one asks.
    from_stream: bool,
    /// The prologue of the encrypted stream the context was made from or last read.
    pub(super) prologue: Vec<u8>,
}

/// The keys of one archive about to be written.
struct WritingKeys {
    salt: Vec<u8>,
    key_section: Vec<u8>,
    main_key: Zeroizing<Vec<u8>>,
}

impl EncryptionContext {
    pub(super) fn for_profile(profile: u32) -> Option<Self> {
        if profile > PROFILE_SCRYPT {
            return None;
        }
        Some(Self {
            profile,
            scrypt_strength: 0,
            padding_size: u64::from(profile != PROFILE_SIGNED_ONLY),
            checksum_mode: DEFAULT_CHECKSUM_MODE,
            compression_algorithm: COMPRESSION_LZFSE,
            compression_block_size: DEFAULT_SEGMENT_SIZE,
            segments_per_cluster: DEFAULT_SEGMENTS_PER_CLUSTER,
            raw_size: 0,
            container_size: 0,
            values: BTreeMap::new(),
            public_key_derived: false,
            from_stream: false,
            prologue: Vec::new(),
        })
    }

    /// The context of an encrypted stream: what the root header holds stays 0 until it is decrypted.
    pub(super) fn from_prologue(bytes: &[u8]) -> Option<Self> {
        let prologue = Prologue::parse(bytes)?;
        let mut context = Self::for_profile(prologue.profile())?;
        context.checksum_mode = 0;
        context.compression_algorithm = 0;
        context.compression_block_size = 0;
        context.segments_per_cluster = 0;
        context.padding_size = 0;
        context.from_stream = true;
        context.note_prologue(&prologue);
        Some(context)
    }

    pub(super) fn is_from_stream(&self) -> bool {
        self.from_stream
    }

    /// A number field; byte fields and unknown ones read as all ones.
    pub(super) fn number(&self, field: u32) -> u64 {
        match field {
            FIELD_PROFILE => u64::from(self.profile),
            FIELD_PADDING_SIZE => self.padding_size,
            FIELD_CHECKSUM_MODE => self.checksum_mode,
            FIELD_COMPRESSION_ALGORITHM => u64::from(self.compression_algorithm),
            FIELD_COMPRESSION_BLOCK_SIZE => self.compression_block_size,
            FIELD_RAW_SIZE => self.raw_size,
            FIELD_CONTAINER_SIZE => self.container_size,
            FIELD_SEGMENTS_PER_CLUSTER => u64::from(self.segments_per_cluster),
            _ => u64::MAX,
        }
    }

    /// Sets a number field. Sizes outside their bounds are brought inside; other bad values are refused.
    pub(super) fn set_number(&mut self, field: u32, value: u64) -> bool {
        match field {
            FIELD_PADDING_SIZE if value <= 1 || value >= LEAST_PADDING_MULTIPLE => self.padding_size = value,
            FIELD_CHECKSUM_MODE if value <= MOST_CHECKSUM_MODE => self.checksum_mode = value,
            FIELD_COMPRESSION_ALGORITHM => {
                let Some(algorithm) = u32::try_from(value)
                    .ok()
                    .filter(|&algorithm| is_known_compression_algorithm(algorithm))
                else {
                    return false;
                };
                self.compression_algorithm = algorithm;
            }
            FIELD_COMPRESSION_BLOCK_SIZE => {
                self.compression_block_size = value.clamp(LEAST_SEGMENT_SIZE, MOST_SEGMENT_SIZE);
            }
            FIELD_SEGMENTS_PER_CLUSTER => {
                self.segments_per_cluster = value.clamp(LEAST_SEGMENTS_PER_CLUSTER, MOST_SEGMENTS_PER_CLUSTER) as u32;
            }
            _ => return false,
        }
        true
    }

    /// A byte field: `Ok(None)` when it is not set, an error when it has no such form.
    pub(super) fn bytes(&self, field: u32, representation: u32) -> Result<Option<&[u8]>, ()> {
        match representation_of(field) {
            Some(expected) if expected == representation => Ok(self.value(field)),
            _ => Err(()),
        }
    }

    /// Sets a byte field, or clears it with `None`.
    pub(super) fn set_bytes(&mut self, field: u32, representation: u32, value: Option<Vec<u8>>) -> bool {
        let value = value.map(Zeroizing::new);
        if field == FIELD_ARCHIVE_IDENTIFIER || representation_of(field) != Some(representation) {
            return false;
        }
        if let (REPRESENTATION_X963, Some(bytes)) = (representation, value.as_ref()) {
            let sound = match field {
                FIELD_SIGNING_PUBLIC_KEY | FIELD_RECIPIENT_PUBLIC_KEY => {
                    bytes.len() == X963_PUBLIC_LENGTH && parse_curve_public(bytes).is_some()
                }
                _ => bytes.len() == X963_PRIVATE_LENGTH && parse_curve_secret(bytes).is_some(),
            };
            if !sound {
                return false;
            }
        }
        match field {
            FIELD_SIGNING_PUBLIC_KEY => self.public_key_derived = false,
            FIELD_SIGNING_PRIVATE_KEY if self.public_key_derived => {
                self.values.remove(&FIELD_SIGNING_PUBLIC_KEY);
                self.public_key_derived = false;
            }
            _ => {}
        }
        match value {
            Some(value) => self.values.insert(field, value),
            None => self.values.remove(&field),
        };
        true
    }

    /// Fills the symmetric key or the password with new random bytes; nothing else can be made.
    pub(super) fn generate(&mut self, field: u32) -> bool {
        let value = match field {
            FIELD_SYMMETRIC_KEY => random_bytes(KEY_LENGTH),
            FIELD_PASSWORD => random_password(),
            _ => None,
        };
        value.is_some() && self.set_bytes(field, REPRESENTATION_RAW, value)
    }

    pub(super) fn profile(&self) -> u32 {
        self.profile
    }

    pub(super) fn authentication_data(&self) -> &[u8] {
        self.value(FIELD_AUTHENTICATION_DATA).unwrap_or_default()
    }

    pub(super) fn signing_private_key(&self) -> Option<&[u8]> {
        self.value(FIELD_SIGNING_PRIVATE_KEY)
    }

    /// The public key signatures are made for, as given or from the private key.
    pub(super) fn signing_public_key(&self) -> Option<Vec<u8>> {
        match self.value(FIELD_SIGNING_PUBLIC_KEY) {
            Some(public_key) => standard_public_key(public_key),
            None => public_from_curve_secret(self.signing_private_key()?),
        }
    }

    /// Whether the signing keys given are of one pair.
    pub(super) fn signing_keys_agree(&self) -> bool {
        match (self.value(FIELD_SIGNING_PUBLIC_KEY), self.signing_private_key()) {
            (Some(public_key), Some(private_key)) => {
                standard_public_key(public_key) == public_from_curve_secret(private_key)
            }
            _ => true,
        }
    }

    pub(super) fn given_signature_secret(&self) -> Option<&[u8]> {
        self.value(FIELD_SIGNATURE_ENCRYPTION_KEY)
    }

    /// Whether the context holds what writing an archive of its profile takes.
    ///
    /// A main key alone is not enough: writing with it again would use its AES-CTR counters twice.
    pub(super) fn can_write(&self) -> bool {
        let keys = match self.profile {
            PROFILE_SIGNED_ONLY => true,
            PROFILE_SYMMETRIC | PROFILE_SYMMETRIC_SIGNED => self.symmetric_key().is_some(),
            PROFILE_ECDHE | PROFILE_ECDHE_SIGNED => self.recipient_public_key().is_some(),
            _ => self.value(FIELD_PASSWORD).is_some(),
        };
        keys && (!profile_is_signed(self.profile) || self.signing_public_key().is_some() && self.signing_keys_agree())
            && self.value(FIELD_AUTHENTICATION_DATA).map_or(0, <[u8]>::len) <= MOST_AUTHENTICATION_BYTES
            && self.compression_block_size >= LEAST_SEGMENT_SIZE
            && u64::from(self.segments_per_cluster) >= LEAST_SEGMENTS_PER_CLUSTER
    }

    /// The fresh keys and the settings of one archive to write.
    pub(super) fn seal_request(&self) -> Option<SealRequest> {
        if !self.can_write() {
            return None;
        }
        let keys = self.writing_keys()?;
        Some(SealRequest {
            profile_word: self.profile | u32::from(self.scrypt_strength) << 24,
            authentication_data: self.value(FIELD_AUTHENTICATION_DATA).unwrap_or_default().to_vec(),
            key_section: keys.key_section,
            salt: keys.salt,
            main_key: keys.main_key,
            signing_private_key: self.signing_private_key().map(|key| Zeroizing::new(key.to_vec())),
            algorithm: self.compression_algorithm,
            checksum_mode: u8::try_from(self.checksum_mode).ok()?,
            segment_size: u32::try_from(self.compression_block_size).ok()?,
            segments_per_cluster: self.segments_per_cluster,
            padding_size: self.padding_size,
        })
    }

    /// The main key that reads the archive with `prologue`, which must be of the context's profile.
    pub(super) fn reading_key(&self, prologue: &Prologue) -> Option<Zeroizing<Vec<u8>>> {
        if prologue.profile() != self.profile {
            return None;
        }
        let mut salt = prologue.salt.clone();
        let mut public_keys = Vec::new();
        let material = match self.profile {
            PROFILE_SIGNED_ONLY => Some(Zeroizing::new(prologue.key_section.clone())),
            PROFILE_SYMMETRIC | PROFILE_SYMMETRIC_SIGNED => {
                self.symmetric_key().map(|key| Zeroizing::new(key.to_vec()))
            }
            PROFILE_ECDHE | PROFILE_ECDHE_SIGNED => self.value(FIELD_RECIPIENT_PRIVATE_KEY).and_then(|private| {
                public_keys.extend_from_slice(&prologue.key_section);
                public_keys.extend(public_from_curve_secret(private)?);
                curve_agreement(private, &prologue.key_section)
            }),
            _ => self.value(FIELD_PASSWORD).and_then(|password| {
                let (material, password_salt) = password_material(password, &salt, prologue.scrypt_strength())?;
                salt = password_salt;
                Some(material)
            }),
        };
        match material {
            Some(material) => self.main_key_from(&material, &salt, prologue.profile_word, &public_keys),
            None => self.value(FIELD_MAIN_KEY).map(|key| Zeroizing::new(key.to_vec())),
        }
    }

    /// Takes in what a prologue says without any key.
    pub(super) fn note_prologue(&mut self, prologue: &Prologue) {
        self.scrypt_strength = prologue.scrypt_strength();
        if prologue.authentication_data.is_empty() {
            self.values.remove(&FIELD_AUTHENTICATION_DATA);
        } else {
            self.keep(FIELD_AUTHENTICATION_DATA, prologue.authentication_data.clone());
        }
        self.prologue = prologue.encode();
        self.keep(FIELD_ARCHIVE_IDENTIFIER, Hash::Sha256.digest(&self.prologue));
    }

    /// Takes in the keys of an archive about to be written, which the app can then read: the main
    /// key, the signing public key and, where signatures are encrypted, the key that does it.
    pub(super) fn note_writer(&mut self, main_key: &[u8]) {
        self.keep(FIELD_MAIN_KEY, main_key.to_vec());
        if !profile_is_signed(self.profile) {
            return;
        }
        if self.value(FIELD_SIGNING_PUBLIC_KEY).is_none() {
            if let Some(public_key) = self.signing_public_key() {
                self.keep(FIELD_SIGNING_PUBLIC_KEY, public_key);
                self.public_key_derived = true;
            }
        }
        if self.profile != PROFILE_SIGNED_ONLY {
            let secret = signature_secret(main_key);
            self.keep(FIELD_SIGNATURE_ENCRYPTION_KEY, secret.to_vec());
        }
    }

    /// Takes in the sizes and the identifier of an archive just written, and nothing else.
    pub(super) fn note_written(&mut self, prologue: &Prologue, root: &RootHeader) {
        self.raw_size = root.raw_size;
        self.container_size = root.container_size;
        self.prologue = prologue.encode();
        self.keep(FIELD_ARCHIVE_IDENTIFIER, Hash::Sha256.digest(&self.prologue));
    }

    /// Takes in an archive that was read: its root header and its prologue.
    ///
    /// No key is kept: a context that has read an archive doesn't show them.
    pub(super) fn note_archive(&mut self, prologue: &Prologue, root: &RootHeader) {
        self.note_prologue(prologue);
        self.raw_size = root.raw_size;
        self.container_size = root.container_size;
        self.compression_algorithm = algorithm_from_code_byte(root.algorithm_letter).unwrap_or_default();
        self.compression_block_size = u64::from(root.segment_size);
        self.checksum_mode = u64::from(root.checksum_mode);
        self.segments_per_cluster = root.segments_per_cluster;
    }

    fn keep(&mut self, field: u32, value: Vec<u8>) {
        self.values.insert(field, Zeroizing::new(value));
    }

    fn value(&self, field: u32) -> Option<&[u8]> {
        self.values.get(&field).map(|value| value.as_slice())
    }

    fn symmetric_key(&self) -> Option<&[u8]> {
        self.value(FIELD_SYMMETRIC_KEY).filter(|key| key.len() == KEY_LENGTH)
    }

    /// The receiver's public key, as given or from the private key.
    fn recipient_public_key(&self) -> Option<Vec<u8>> {
        match self.value(FIELD_RECIPIENT_PUBLIC_KEY) {
            Some(public_key) => standard_public_key(public_key),
            None => public_from_curve_secret(self.value(FIELD_RECIPIENT_PRIVATE_KEY)?),
        }
    }

    /// A new salt, and the main key and key section that go with it.
    fn writing_keys(&self) -> Option<WritingKeys> {
        let salt = random_bytes(SALT_LENGTH)?;
        let mut key_salt = salt.clone();
        let mut key_section = Vec::new();
        let mut public_keys = Vec::new();
        let material = match self.profile {
            PROFILE_SIGNED_ONLY => {
                key_section = random_bytes(KEY_LENGTH)?;
                Zeroizing::new(key_section.clone())
            }
            PROFILE_SYMMETRIC | PROFILE_SYMMETRIC_SIGNED => Zeroizing::new(self.symmetric_key()?.to_vec()),
            PROFILE_ECDHE | PROFILE_ECDHE_SIGNED => {
                let recipient = self.recipient_public_key()?;
                let (sender, shared) = ephemeral_curve_agreement(&recipient)?;
                public_keys = [sender.as_slice(), &recipient].concat();
                key_section = sender;
                shared
            }
            _ => {
                let password = self.value(FIELD_PASSWORD)?;
                let (material, password_salt) = password_material(password, &salt, self.scrypt_strength)?;
                key_salt = password_salt;
                material
            }
        };
        let profile_word = self.profile | u32::from(self.scrypt_strength) << 24;
        let main_key = self.main_key_from(&material, &key_salt, profile_word, &public_keys)?;
        Some(WritingKeys {
            salt,
            key_section,
            main_key,
        })
    }

    /// The main key: from the key material, bound to the profile and to every public key in use.
    fn main_key_from(
        &self,
        material: &[u8],
        salt: &[u8],
        profile_word: u32,
        public_keys: &[u8],
    ) -> Option<Zeroizing<Vec<u8>>> {
        let mut info = [b"AEA_AMK".as_slice(), &profile_word.to_le_bytes(), public_keys].concat();
        if profile_is_signed(self.profile) {
            info.extend(self.signing_public_key()?);
        }
        Some(hkdf_sha256(salt, material, &info, KEY_LENGTH))
    }
}

/// The key material of a password and the salt the main key then takes.
fn password_material(password: &[u8], salt: &[u8], strength: u8) -> Option<(Zeroizing<Vec<u8>>, Vec<u8>)> {
    if strength > MOST_SCRYPT_STRENGTH {
        return None;
    }
    let mut extended = hkdf_sha256(&[], salt, b"AEA_SCRYPT", 2 * SALT_LENGTH);
    let key_salt = extended.split_off(SALT_LENGTH).to_vec();
    let material = scrypt_derive(
        password,
        &extended,
        LEAST_SCRYPT_COST_LOG2 + 2 * strength,
        SCRYPT_BLOCK_SIZE,
        SCRYPT_PARALLELISM,
        KEY_LENGTH,
    )?;
    Some((material, key_salt))
}

/// The one form a byte field is set and read in, if it is a byte field.
fn representation_of(field: u32) -> Option<u32> {
    match field {
        FIELD_AUTHENTICATION_DATA
        | FIELD_MAIN_KEY
        | FIELD_SYMMETRIC_KEY
        | FIELD_SIGNATURE_ENCRYPTION_KEY
        | FIELD_ARCHIVE_IDENTIFIER
        | FIELD_PASSWORD => Some(REPRESENTATION_RAW),
        FIELD_SIGNING_PUBLIC_KEY
        | FIELD_SIGNING_PRIVATE_KEY
        | FIELD_RECIPIENT_PUBLIC_KEY
        | FIELD_RECIPIENT_PRIVATE_KEY => Some(REPRESENTATION_X963),
        _ => None,
    }
}

/// A new random password of digits, each equally likely.
fn random_password() -> Option<Vec<u8>> {
    let length = PASSWORD_GROUPS * PASSWORD_GROUP_LENGTH;
    // Far more bytes than digits, so that leaving the uneven ones out still leaves enough.
    let random = Zeroizing::new(random_bytes(4 * length)?);
    let signs: Zeroizing<Vec<u8>> = Zeroizing::new(
        random
            .iter()
            .filter(|&&byte| byte < FIRST_UNEVEN_BYTE)
            .map(|byte| b'0' + byte % 10)
            .take(length)
            .collect(),
    );
    if signs.len() != length {
        return None;
    }
    Some(signs.chunks(PASSWORD_GROUP_LENGTH).collect::<Vec<_>>().join(&b'-'))
}
