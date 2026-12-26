//! Lists of whole numbers packed as bytes, as Apple saves them.
//!
//! Used by `super::attributed` (how long each stretch of text is) and `super::collections::index_set`
//! (the ranges). Uses `super::{data, string}` and the coder's own methods.
//!
//! Main parts, in order: `pack` and `unpack` (seven bits a byte, lowest first), `encode` and `decode`.

use super::{data, string};
use crate::apple_objects::runtime::{self, Id};

pub(super) fn pack(values: impl IntoIterator<Item = usize>) -> Vec<u8> {
    let mut bytes = Vec::new();
    for mut value in values {
        while value >= 128 {
            bytes.push((value as u8 & 127) | 128);
            value >>= 7;
        }
        bytes.push(value as u8);
    }
    bytes
}

pub(super) fn unpack(bytes: &[u8]) -> Option<Vec<usize>> {
    let mut values = Vec::new();
    let mut value = 0;
    let mut shift = 0;
    for &byte in bytes {
        let part = usize::from(byte & 127);
        if shift >= usize::BITS || part > (usize::MAX >> shift) {
            return None;
        }
        value |= part << shift;
        if byte < 128 {
            values.push(value);
            value = 0;
            shift = 0;
        } else {
            shift += 7;
        }
    }
    (shift == 0).then_some(values)
}

pub(crate) fn encode(coder: Id, key: &str, values: impl IntoIterator<Item = usize>) {
    runtime::send(
        coder,
        "encodeObject:forKey:",
        &[data::make(&pack(values)), string::make(key)],
    );
}

pub(crate) fn decode(coder: Id, key: &str) -> Option<Vec<usize>> {
    let object = runtime::send(
        coder,
        "decodeObjectOfClass:forKey:",
        &[runtime::class_named("NSData"), string::make(key)],
    );
    data::is_data(object).then(|| unpack(&data::bytes(object))).flatten()
}
