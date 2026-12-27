//! The key work on the Linux PC build, with OpenSSL 3 loaded while running.
//!
//! Used by `super`. Uses `crate::apple_system::{secret_bytes, secure_channel::openssl_api}`,
//! `crate::apple::core_data::crypto::Hash` and `libc`. Nothing is linked: without `libcrypto.so.3`
//! every call answers that it failed.
//!
//! Main parts, in order: the function table, owned keys and operations, RSA, elliptic curves,
//! AES-GCM, new keys, HMAC, and loading.

use std::ffi::{c_char, c_int, c_long, c_uchar, c_uint, c_ulong, c_void, CStr};
use std::sync::OnceLock;

use super::{Padding, TAG_BYTES};
use crate::apple::core_data::crypto::Hash;
use crate::apple_system::secret_bytes::SecretBytes;
use crate::apple_system::secure_channel::openssl_api::load_symbol;

/// `EVP_CTRL_AEAD_SET_IVLEN`, `EVP_CTRL_AEAD_GET_TAG` and `EVP_CTRL_AEAD_SET_TAG`.
const SET_NONCE_LENGTH: c_int = 0x09;
const GET_TAG: c_int = 0x10;
const SET_TAG: c_int = 0x11;
/// The first OpenSSL (3.2.0) that answers a wrong v1.5 block with bytes of its own instead of an error.
const FIRST_WITH_IMPLICIT_REJECTION: c_ulong = 0x3020_0000;
/// Bytes of a SHA-256 digest.
const SHA256_BYTES: usize = 32;

type Read = unsafe extern "C" fn(*mut *mut c_void, *mut *const c_uchar, c_long) -> *mut c_void;
type Start = unsafe extern "C" fn(*mut c_void) -> c_int;
type Transform = unsafe extern "C" fn(*mut c_void, *mut c_uchar, *mut usize, *const c_uchar, usize) -> c_int;
type Verify = unsafe extern "C" fn(*mut c_void, *const c_uchar, usize, *const c_uchar, usize) -> c_int;
type Cipher = unsafe extern "C" fn() -> *const c_void;
type Hmac = unsafe extern "C" fn(
    *const c_void,
    *const c_void,
    c_int,
    *const c_uchar,
    usize,
    *mut c_uchar,
    *mut c_uint,
) -> *mut c_uchar;

struct Crypto {
    read_public_key: Read,
    read_private_key: Read,
    write_private_key: unsafe extern "C" fn(*const c_void, *mut *mut c_uchar) -> c_int,
    free_key: unsafe extern "C" fn(*mut c_void),
    generate_key: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, ...) -> *mut c_void,
    new_operation: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void,
    free_operation: unsafe extern "C" fn(*mut c_void),
    set_option: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    encrypt_start: Start,
    encrypt: Transform,
    decrypt_start: Start,
    decrypt: Transform,
    sign_start: Start,
    sign: Transform,
    verify_start: Start,
    verify: Verify,
    derive_start: Start,
    derive_set_other: unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int,
    derive: unsafe extern "C" fn(*mut c_void, *mut c_uchar, *mut usize) -> c_int,
    new_cipher: unsafe extern "C" fn() -> *mut c_void,
    free_cipher: unsafe extern "C" fn(*mut c_void),
    aes_128: Cipher,
    aes_192: Cipher,
    aes_256: Cipher,
    cipher_start:
        unsafe extern "C" fn(*mut c_void, *const c_void, *mut c_void, *const c_uchar, *const c_uchar, c_int) -> c_int,
    cipher_update: unsafe extern "C" fn(*mut c_void, *mut c_uchar, *mut c_int, *const c_uchar, c_int) -> c_int,
    cipher_finish: unsafe extern "C" fn(*mut c_void, *mut c_uchar, *mut c_int) -> c_int,
    cipher_control: unsafe extern "C" fn(*mut c_void, c_int, c_int, *mut c_void) -> c_int,
    clear_errors: unsafe extern "C" fn(),
    version: unsafe extern "C" fn() -> c_ulong,
    sha256: Cipher,
    hmac: Hmac,
}

/// An OpenSSL key, freed when dropped.
struct Key<'a>(&'a Crypto, *mut c_void);

impl Drop for Key<'_> {
    fn drop(&mut self) {
        unsafe { (self.0.free_key)(self.1) };
    }
}

/// One operation with a key, freed when dropped.
struct Operation<'a>(&'a Crypto, *mut c_void);

impl Drop for Operation<'_> {
    fn drop(&mut self) {
        unsafe {
            (self.0.free_operation)(self.1);
            (self.0.clear_errors)();
        }
    }
}

impl Operation<'_> {
    fn set(&self, name: &CStr, value: &CStr) -> bool {
        unsafe { (self.0.set_option)(self.1, name.as_ptr(), value.as_ptr()) > 0 }
    }

    /// Runs `transform`, first asking how long the result is.
    fn run(&self, transform: Transform, input: &[u8]) -> Option<SecretBytes> {
        let mut length = 0usize;
        let asked = unsafe { transform(self.1, std::ptr::null_mut(), &mut length, input.as_ptr(), input.len()) };
        if asked <= 0 {
            return None;
        }
        let mut output = SecretBytes::zeroed(length.max(1));
        let done = unsafe { transform(self.1, output.as_mut_ptr(), &mut length, input.as_ptr(), input.len()) };
        if done <= 0 || length > output.len() {
            return None;
        }
        output.truncate(length);
        Some(output)
    }
}

fn read_key<'a>(crypto: &'a Crypto, read: Read, bytes: &[u8]) -> Option<Key<'a>> {
    let mut input = bytes.as_ptr();
    let key = unsafe { read(std::ptr::null_mut(), &mut input, c_long::try_from(bytes.len()).ok()?) };
    if key.is_null() {
        unsafe { (crypto.clear_errors)() };
        return None;
    }
    Some(Key(crypto, key))
}

fn operation<'a>(crypto: &'a Crypto, key: &Key<'_>, start: Start) -> Option<Operation<'a>> {
    let handle = unsafe { (crypto.new_operation)(key.1, std::ptr::null_mut()) };
    if handle.is_null() {
        return None;
    }
    let operation = Operation(crypto, handle);
    (unsafe { start(handle) } > 0).then_some(operation)
}

fn set_padding(operation: &Operation<'_>, padding: Padding) -> bool {
    match padding {
        Padding::None => operation.set(c"rsa_padding_mode", c"none"),
        Padding::Pkcs1 => operation.set(c"rsa_padding_mode", c"pkcs1"),
        Padding::Oaep(hash) => {
            let name = match hash {
                Hash::Sha1 => c"SHA1",
                Hash::Sha224 => c"SHA224",
                Hash::Sha256 => c"SHA256",
                Hash::Sha384 => c"SHA384",
                Hash::Sha512 => c"SHA512",
            };
            operation.set(c"rsa_padding_mode", c"oaep")
                && operation.set(c"rsa_oaep_md", name)
                && operation.set(c"rsa_mgf1_md", name)
        }
    }
}

/// Whether there is an OpenSSL to do the work.
pub(crate) fn is_available() -> bool {
    crypto().is_some()
}

/// Whether the library itself answers a wrong v1.5 block with bytes that only the key and the block decide.
pub(crate) fn has_implicit_rejection() -> bool {
    crypto().is_some_and(|crypto| unsafe { (crypto.version)() } >= FIRST_WITH_IMPLICIT_REJECTION)
}

pub(crate) fn rsa_public(public_key: &[u8], padding: Padding, input: &[u8]) -> Option<Vec<u8>> {
    let crypto = crypto()?;
    let key = read_key(crypto, crypto.read_public_key, public_key)?;
    let operation = operation(crypto, &key, crypto.encrypt_start)?;
    let made = set_padding(&operation, padding).then(|| operation.run(crypto.encrypt, input))??;
    Some(made.to_vec())
}

/// The private operation. With v1.5 padding it works only where the library rejects implicitly.
pub(crate) fn rsa_private(private_key: &[u8], padding: Padding, input: &[u8]) -> Option<SecretBytes> {
    let crypto = crypto()?;
    let key = read_key(crypto, crypto.read_private_key, private_key)?;
    let operation = operation(crypto, &key, crypto.decrypt_start)?;
    if !set_padding(&operation, padding) {
        return None;
    }
    // An error for a wrong v1.5 block would tell it apart from a good one, and Apple gives none.
    if padding == Padding::Pkcs1 && !(has_implicit_rejection() && operation.set(c"rsa_pkcs1_implicit_rejection", c"1"))
    {
        return None;
    }
    operation.run(crypto.decrypt, input)
}

/// Signs a digest; the signature is the DER pair of numbers.
pub(crate) fn curve_sign(private_key: &[u8], digest: &[u8]) -> Option<Vec<u8>> {
    let crypto = crypto()?;
    let key = read_key(crypto, crypto.read_private_key, private_key)?;
    let signature = operation(crypto, &key, crypto.sign_start)?.run(crypto.sign, digest)?;
    Some(signature.to_vec())
}

pub(crate) fn curve_verify(public_key: &[u8], digest: &[u8], signature: &[u8]) -> bool {
    let Some(crypto) = crypto() else {
        return false;
    };
    let Some(key) = read_key(crypto, crypto.read_public_key, public_key) else {
        return false;
    };
    operation(crypto, &key, crypto.verify_start).is_some_and(|operation| {
        let answer = unsafe {
            (crypto.verify)(
                operation.1,
                signature.as_ptr(),
                signature.len(),
                digest.as_ptr(),
                digest.len(),
            )
        };
        answer == 1
    })
}

/// The first coordinate of the point both sides reach.
pub(crate) fn shared_secret(private_key: &[u8], other_public_key: &[u8]) -> Option<SecretBytes> {
    let crypto = crypto()?;
    let key = read_key(crypto, crypto.read_private_key, private_key)?;
    let other = read_key(crypto, crypto.read_public_key, other_public_key)?;
    let operation = operation(crypto, &key, crypto.derive_start)?;
    if unsafe { (crypto.derive_set_other)(operation.1, other.1) } <= 0 {
        return None;
    }
    let mut length = 0usize;
    if unsafe { (crypto.derive)(operation.1, std::ptr::null_mut(), &mut length) } <= 0 {
        return None;
    }
    let mut secret = SecretBytes::zeroed(length);
    if unsafe { (crypto.derive)(operation.1, secret.as_mut_ptr(), &mut length) } <= 0 {
        return None;
    }
    secret.truncate(length);
    Some(secret)
}

/// Encrypts with AES-GCM; the proof follows the encrypted bytes.
pub(crate) fn seal(key: &[u8], nonce: &[u8], associated: &[u8], plain: &[u8]) -> Option<Vec<u8>> {
    run_cipher(key, nonce, associated, plain, None).map(|sealed| sealed.to_vec())
}

/// Decrypts AES-GCM; `None` when the proof does not fit. What was decrypted by then is wiped.
pub(crate) fn open(key: &[u8], nonce: &[u8], associated: &[u8], sealed: &[u8]) -> Option<SecretBytes> {
    let split = sealed.len().checked_sub(TAG_BYTES)?;
    let (encrypted, tag) = sealed.split_at(split);
    run_cipher(key, nonce, associated, encrypted, Some(tag))
}

/// AES-GCM one way: with a `tag` it decrypts and checks it, without one it encrypts and adds one.
fn run_cipher(key: &[u8], nonce: &[u8], associated: &[u8], input: &[u8], tag: Option<&[u8]>) -> Option<SecretBytes> {
    let crypto = crypto()?;
    let kind = match key.len() {
        16 => unsafe { (crypto.aes_128)() },
        24 => unsafe { (crypto.aes_192)() },
        32 => unsafe { (crypto.aes_256)() },
        _ => return None,
    };
    let handle = unsafe { (crypto.new_cipher)() };
    if handle.is_null() {
        return None;
    }
    let output = drive_cipher(crypto, handle, kind, [key, nonce, associated, input], tag);
    unsafe {
        (crypto.free_cipher)(handle);
        (crypto.clear_errors)();
    }
    output
}

fn drive_cipher(
    crypto: &Crypto,
    handle: *mut c_void,
    kind: *const c_void,
    [key, nonce, associated, input]: [&[u8]; 4],
    tag: Option<&[u8]>,
) -> Option<SecretBytes> {
    let encrypting = c_int::from(tag.is_none());
    let nonce_length = c_int::try_from(nonce.len()).ok()?;
    let input_length = c_int::try_from(input.len()).ok()?;
    let none = std::ptr::null::<c_uchar>();
    let nowhere = std::ptr::null_mut::<c_void>();
    let mut written: c_int = 0;
    let mut output = SecretBytes::zeroed(input.len() + TAG_BYTES);
    unsafe {
        if (crypto.cipher_start)(handle, kind, nowhere, none, none, encrypting) != 1
            || (crypto.cipher_control)(handle, SET_NONCE_LENGTH, nonce_length, nowhere) != 1
            || (crypto.cipher_start)(
                handle,
                std::ptr::null(),
                nowhere,
                key.as_ptr(),
                nonce.as_ptr(),
                encrypting,
            ) != 1
        {
            return None;
        }
        if !associated.is_empty() {
            let length = c_int::try_from(associated.len()).ok()?;
            if (crypto.cipher_update)(handle, std::ptr::null_mut(), &mut written, associated.as_ptr(), length) != 1 {
                return None;
            }
        }
        written = 0;
        if input_length != 0
            && (crypto.cipher_update)(handle, output.as_mut_ptr(), &mut written, input.as_ptr(), input_length) != 1
        {
            return None;
        }
        let first = usize::try_from(written).ok()?;
        if let Some(tag) = tag {
            let mut expected = tag.to_vec();
            if (crypto.cipher_control)(handle, SET_TAG, TAG_BYTES as c_int, expected.as_mut_ptr().cast()) != 1 {
                return None;
            }
        }
        let mut last: c_int = 0;
        if (crypto.cipher_finish)(handle, output[first..].as_mut_ptr(), &mut last) != 1 {
            return None;
        }
        let total = first + usize::try_from(last).ok()?;
        if tag.is_some() {
            output.truncate(total);
            return Some(output);
        }
        let place = output[total..].as_mut_ptr().cast();
        if (crypto.cipher_control)(handle, GET_TAG, TAG_BYTES as c_int, place) != 1 {
            return None;
        }
        output.truncate(total + TAG_BYTES);
        Some(output)
    }
}

/// A new RSA private key in PKCS#1 form.
pub(crate) fn generate_rsa(bits: usize) -> Option<SecretBytes> {
    let crypto = crypto()?;
    let key = unsafe { (crypto.generate_key)(std::ptr::null_mut(), std::ptr::null(), c"RSA".as_ptr(), bits) };
    written_private_key(crypto, key)
}

/// A new private key on a NIST curve, in the curve's own form.
pub(crate) fn generate_curve(bits: usize) -> Option<SecretBytes> {
    let crypto = crypto()?;
    let name = match bits {
        256 => c"P-256",
        384 => c"P-384",
        521 => c"P-521",
        _ => return None,
    };
    let none = std::ptr::null_mut();
    let key = unsafe { (crypto.generate_key)(none, std::ptr::null(), c"EC".as_ptr(), name.as_ptr()) };
    written_private_key(crypto, key)
}

fn written_private_key(crypto: &Crypto, handle: *mut c_void) -> Option<SecretBytes> {
    if handle.is_null() {
        return None;
    }
    let key = Key(crypto, handle);
    let length = unsafe { (crypto.write_private_key)(key.1, std::ptr::null_mut()) };
    let mut bytes = SecretBytes::zeroed(usize::try_from(length).ok().filter(|&length| length > 0)?);
    let mut output = bytes.as_mut_ptr();
    let written = unsafe { (crypto.write_private_key)(key.1, &mut output) };
    bytes.truncate(usize::try_from(written).ok().filter(|&written| written > 0)?);
    Some(bytes)
}

pub(crate) fn hmac_sha256(key: &[u8], data: &[u8]) -> Option<SecretBytes> {
    let crypto = crypto()?;
    let mut code = SecretBytes::zeroed(SHA256_BYTES);
    let mut written: c_uint = 0;
    let made = unsafe {
        (crypto.hmac)(
            (crypto.sha256)(),
            key.as_ptr().cast(),
            c_int::try_from(key.len()).ok()?,
            data.as_ptr(),
            data.len(),
            code.as_mut_ptr(),
            &mut written,
        )
    };
    (!made.is_null() && written as usize == SHA256_BYTES).then_some(code)
}

fn crypto() -> Option<&'static Crypto> {
    static CRYPTO: OnceLock<Option<Crypto>> = OnceLock::new();
    CRYPTO.get_or_init(load).as_ref()
}

fn load() -> Option<Crypto> {
    let library = unsafe { libc::dlopen(c"libcrypto.so.3".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    if library.is_null() {
        return None;
    }
    unsafe {
        Some(Crypto {
            read_public_key: load_symbol(library, c"d2i_PUBKEY")?,
            read_private_key: load_symbol(library, c"d2i_AutoPrivateKey")?,
            write_private_key: load_symbol(library, c"i2d_PrivateKey")?,
            free_key: load_symbol(library, c"EVP_PKEY_free")?,
            generate_key: load_symbol(library, c"EVP_PKEY_Q_keygen")?,
            new_operation: load_symbol(library, c"EVP_PKEY_CTX_new")?,
            free_operation: load_symbol(library, c"EVP_PKEY_CTX_free")?,
            set_option: load_symbol(library, c"EVP_PKEY_CTX_ctrl_str")?,
            encrypt_start: load_symbol(library, c"EVP_PKEY_encrypt_init")?,
            encrypt: load_symbol(library, c"EVP_PKEY_encrypt")?,
            decrypt_start: load_symbol(library, c"EVP_PKEY_decrypt_init")?,
            decrypt: load_symbol(library, c"EVP_PKEY_decrypt")?,
            sign_start: load_symbol(library, c"EVP_PKEY_sign_init")?,
            sign: load_symbol(library, c"EVP_PKEY_sign")?,
            verify_start: load_symbol(library, c"EVP_PKEY_verify_init")?,
            verify: load_symbol(library, c"EVP_PKEY_verify")?,
            derive_start: load_symbol(library, c"EVP_PKEY_derive_init")?,
            derive_set_other: load_symbol(library, c"EVP_PKEY_derive_set_peer")?,
            derive: load_symbol(library, c"EVP_PKEY_derive")?,
            new_cipher: load_symbol(library, c"EVP_CIPHER_CTX_new")?,
            free_cipher: load_symbol(library, c"EVP_CIPHER_CTX_free")?,
            aes_128: load_symbol(library, c"EVP_aes_128_gcm")?,
            aes_192: load_symbol(library, c"EVP_aes_192_gcm")?,
            aes_256: load_symbol(library, c"EVP_aes_256_gcm")?,
            cipher_start: load_symbol(library, c"EVP_CipherInit_ex")?,
            cipher_update: load_symbol(library, c"EVP_CipherUpdate")?,
            cipher_finish: load_symbol(library, c"EVP_CipherFinal_ex")?,
            cipher_control: load_symbol(library, c"EVP_CIPHER_CTX_ctrl")?,
            clear_errors: load_symbol(library, c"ERR_clear_error")?,
            version: load_symbol(library, c"OpenSSL_version_num")?,
            sha256: load_symbol(library, c"EVP_sha256")?,
            hmac: load_symbol(library, c"HMAC")?,
        })
    }
}
