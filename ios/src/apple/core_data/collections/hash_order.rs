//! Apple `CFBasicHash` bucket-order simulation for dictionary and set enumeration.
//!
//! Used by `super::table` so keys enumerate in the same bucket order as iOS.
//!
//! Uses `super::number::{cf_number_hash, is_number}`, `crate::apple::core_data::string`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: Apple's `HASH_TABLE_SIZES` growth table, `order_of`, and `entry_hash`.

use super::number::{cf_number_hash, is_plain_number};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::{self, Id};

/// Apple's `CFBasicHash` growth table (CoreFoundation 6.1): `(max_entries, bucket_count)`.
///
/// A 7-bucket table holds up to 6 entries; the 7th grows it to 13 buckets, matching
/// `CFBasicHashAddValue`.
const HASH_TABLE_SIZES: &[(usize, usize)] = &[
    (0, 0),
    (3, 3),
    (6, 7),
    (11, 13),
    (19, 23),
    (32, 41),
    (52, 71),
    (85, 127),
    (118, 191),
    (155, 251),
    (237, 383),
    (390, 631),
    (672, 1087),
    (1065, 1723),
    (1732, 2803),
    (2795, 4523),
    (4543, 7351),
    (7391, 11959),
    (12019, 19447),
    (19302, 31231),
    (31324, 50683),
    (50629, 81919),
    (81956, 132607),
    (132580, 214519),
    (214215, 346607),
    (346784, 561109),
    (561026, 907759),
    (907847, 1468927),
    (1468567, 2376191),
    (2376414, 3845119),
    (3844982, 6221311),
    (6221390, 10066421),
    (10066379, 16287743),
    (16287773, 26354171),
    (26354132, 42641881),
    (42641916, 68996069),
    (68996399, 111638519),
    (111638327, 180634607),
    (180634415, 292272623),
    (292272755, 472907251),
];

/// The places of entries with these hashes, in the order Apple's `CFBasicHash` gives them out.
///
/// Each entry lands at `mark % buckets_used` and probes forward by 1 on collision,
/// matching `CFDictionary` (`0x2001`) and `CFSet` (`0x2000`), then walks buckets from index 0.
///
/// Bucket count is derived from the current entry count, so tables that shrank or used an explicit
/// initial capacity hint may differ from a long-lived table on device.
pub(super) fn order_of(marks: &[u32]) -> Vec<usize> {
    let Some(&(_, buckets_used)) = HASH_TABLE_SIZES.iter().find(|&&(most, _)| most >= marks.len()) else {
        return (0..marks.len()).collect();
    };
    let mut buckets = vec![usize::MAX; buckets_used];
    for (index, &mark) in marks.iter().enumerate() {
        let mut bucket = mark as usize % buckets_used;
        while buckets[bucket] != usize::MAX {
            bucket = (bucket + 1) % buckets_used;
        }
        buckets[bucket] = index;
    }
    buckets.retain(|&index| index != usize::MAX);
    buckets
}

/// Computes the `CFHash` value for a key (`CFString`, `CFNumber`, or `-hash`).
///
/// Only exact instances of our own string and number classes use the lock-free fast path so any
/// program subclass overriding `-hash` is still asked by message.
pub(super) fn entry_hash(key: Id) -> u32 {
    if string::is_plain_string(key) {
        string::cf_hash_plain(key) as u32
    } else if is_plain_number(key) {
        cf_number_hash(key) as u32
    } else if key == 0 {
        0
    } else {
        runtime::send(key, "hash", &[]) as u32
    }
}
