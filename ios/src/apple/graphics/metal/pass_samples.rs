//! Programmable sample positions of an `MTLRenderPassDescriptor`.
//!
//! Used by `super::pass_descriptors`, which gives the descriptor the methods here and reads the
//! positions into the pass it describes. A chip that cannot place samples draws with its own places.
//!
//! Main parts, in order: `register`, `sample_positions`, then the two Objective-C methods.

use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{Class, Id, Sel};

/// One key for each position, so a copy of the descriptor keeps them.
const KEYS: [&str; 16] = [
    "samplePosition0",
    "samplePosition1",
    "samplePosition2",
    "samplePosition3",
    "samplePosition4",
    "samplePosition5",
    "samplePosition6",
    "samplePosition7",
    "samplePosition8",
    "samplePosition9",
    "samplePosition10",
    "samplePosition11",
    "samplePosition12",
    "samplePosition13",
    "samplePosition14",
    "samplePosition15",
];
const COUNT: &str = "samplePositionCount";

/// Gives `MTLRenderPassDescriptor` the sample position methods.
pub(super) fn register(descriptor: Class) {
    methods(
        descriptor,
        &[
            ("setSamplePositions:count:", set_positions as usize),
            ("getSamplePositions:count:", get_positions as usize),
        ],
    );
}

/// The places the descriptor asks for, `x` and `y` within a pixel; empty for the chip's own.
pub(super) fn sample_positions(descriptor: Id) -> Vec<[f32; 2]> {
    let count = property_get(descriptor, COUNT).unwrap_or(0) as usize;
    KEYS.iter()
        .take(count)
        .map(|key| {
            let packed = property_get(descriptor, key).unwrap_or(0);
            [f32::from_bits(packed as u32), f32::from_bits((packed >> 32) as u32)]
        })
        .collect()
}

extern "C" fn set_positions(this: Id, _: Sel, positions: *const [f32; 2], count: usize) {
    let count = if positions.is_null() { 0 } else { count.min(KEYS.len()) };
    for (index, key) in KEYS.iter().enumerate().take(count) {
        // SAFETY: the game hands in `count` positions.
        let [x, y] = unsafe { positions.add(index).read_unaligned() };
        property_set(this, key, u64::from(x.to_bits()) | u64::from(y.to_bits()) << 32);
    }
    property_set(this, COUNT, count as u64);
}

/// Copies the positions out when `positions` has room for all of them; returns how many are set.
extern "C" fn get_positions(this: Id, _: Sel, positions: *mut [f32; 2], count: usize) -> usize {
    let set = sample_positions(this);
    if !positions.is_null() && count >= set.len() {
        for (index, &position) in set.iter().enumerate() {
            // SAFETY: the game's array holds at least `count` positions.
            unsafe { positions.add(index).write_unaligned(position) };
        }
    }
    set.len()
}
