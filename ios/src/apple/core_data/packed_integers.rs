//! Unsigned integers packed in Foundation index and attributed-string archives.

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

use super::{data, string};
use crate::apple_objects::runtime::{self, Id};

pub(crate) fn encode(coder: Id, key: &str, values: impl IntoIterator<Item = usize>) {
    runtime::send(coder, "encodeObject:forKey:", &[data::make(&pack(values)), string::make(key)]);
}

pub(crate) fn decode(coder: Id, key: &str) -> Option<Vec<usize>> {
    let object = runtime::send(coder, "decodeObjectOfClass:forKey:", &[
        runtime::class_named("NSData"), string::make(key),
    ]);
    data::is_data(object).then(|| unpack(&data::bytes(object))).flatten()
}
