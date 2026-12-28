//! `SecCreateSharedWebCredentialPassword`: Apple's strong password of letters and digits.
//!
//! Used by `super::register`. Uses `core_data::string` and `loader::symbols`.
//!
//! Main parts, in order: `register`, random bytes, and the password.

use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const PASSWORD_ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";

pub(super) fn register(registry: &mut Registry) {
    registry.function(
        "SecCreateSharedWebCredentialPassword",
        create_shared_web_credential_password as usize,
    );
}

fn fill_random_bytes(buffer: &mut [u8]) {
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        if file.read_exact(buffer).is_ok() {
            return;
        }
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0x5A17_9E37_79B9_7F4A, |duration| duration.as_nanos() as u64);
    let mut state = nanos ^ 0x9E37_79B9_7F4A_7C15;
    for byte in buffer.iter_mut() {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        *byte = (state >> 56) as u8;
    }
}

/// Generates an Apple-style `xxx-xxx-xxx-xxx` strong password as a retained `CFStringRef`.
extern "C" fn create_shared_web_credential_password() -> Id {
    let mut random = [0u8; 16];
    fill_random_bytes(&mut random);
    let mut chars = [0u8; 12];
    for (slot, &raw) in chars.iter_mut().zip(random.iter()) {
        *slot = PASSWORD_ALPHABET[usize::from(raw) % PASSWORD_ALPHABET.len()];
    }
    // Guarantee at least one uppercase letter and one digit, matching Apple's password rules.
    let upper_slot = usize::from(random[12]) % 12;
    let digit_slot = (upper_slot + 1 + (usize::from(random[13]) % 11)) % 12;
    const UPPER: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
    const DIGITS: &[u8] = b"23456789";
    chars[upper_slot] = UPPER[usize::from(random[14]) % UPPER.len()];
    chars[digit_slot] = DIGITS[usize::from(random[15]) % DIGITS.len()];

    let mut formatted = String::with_capacity(15);
    for (index, &byte) in chars.iter().enumerate() {
        if index > 0 && index % 3 == 0 {
            formatted.push('-');
        }
        formatted.push(char::from(byte));
    }
    string::make(&formatted)
}
