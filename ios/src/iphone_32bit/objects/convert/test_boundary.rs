//! Fake in-memory [`Boundary`] implementation shared by `objects::convert` unit tests.
//!
//! Used by `host_call_tests.rs` and `guest_call_tests.rs` to test armv7/AAPCS64 conversion
//! without needing the translator or Objective-C host runtime. Uses `super::{Boundary,
//! HostCallOptions}`.
//!
//! Main parts, in order: address-space constants, `FakeBoundary` and its `Boundary` impl, and
//! small test helper functions (`words`, `plain_options`, `float_bits`).

use super::{Boundary, HostCallOptions};
use std::collections::HashMap;

pub(super) const BASE: u32 = 0x1_0000;
pub(super) const HOST_ID: usize = 0x7_0000_0000;
pub(super) const HOST_SEL: usize = 0x8_0000_0000;
/// Starting guest handle word assigned to opaque host pointers.
const OPAQUE_BASE: u32 = 0x9000_0000;
/// Backing memory size for the fake guest buffer.
const MEMORY_SIZE: usize = 0x4000;
/// Initial bump-allocator offset inside the fake guest buffer.
const INITIAL_HEAP_OFFSET: u32 = 0x2000;

/// In-memory guest buffer so `host_address()` pointers can be safely dereferenced in tests.
///
/// Maps guest id `guest` <-> `HOST_ID + guest` and guest selector `guest` <-> `HOST_SEL + guest`.
pub(super) struct FakeBoundary {
    memory: Vec<u8>,
    next: u32,
    pub(super) texts: HashMap<u32, String>,
    /// Opaque host pointer table indexed by guest handle words.
    opaque: Vec<usize>,
}

impl FakeBoundary {
    pub(super) fn new() -> Self {
        FakeBoundary {
            memory: vec![0; MEMORY_SIZE],
            next: BASE + INITIAL_HEAP_OFFSET,
            texts: HashMap::new(),
            opaque: Vec::new(),
        }
    }

    pub(super) fn put(&mut self, address: u32, data: &[u8]) {
        self.write(address, data);
    }

    pub(super) fn get(&self, address: u32, length: u32) -> Vec<u8> {
        self.read(address, length)
    }
}

impl Boundary for FakeBoundary {
    fn read(&self, address: u32, length: u32) -> Vec<u8> {
        let start = (address - BASE) as usize;
        self.memory[start..start + length as usize].to_vec()
    }

    fn write(&mut self, address: u32, data: &[u8]) {
        let start = (address - BASE) as usize;
        self.memory[start..start + data.len()].copy_from_slice(data);
    }

    fn alloc(&mut self, size: u32) -> u32 {
        let address = self.next;
        self.next += size.div_ceil(8) * 8;
        address
    }

    fn free(&mut self, _address: u32) {}

    fn host_address(&self, address: u32) -> usize {
        self.memory.as_ptr() as usize + (address - BASE) as usize
    }

    fn guest_address(&self, host: usize) -> Option<u32> {
        let start = self.memory.as_ptr() as usize;
        (host >= start && host < start + self.memory.len()).then(|| BASE + (host - start) as u32)
    }

    fn id_to_host(&mut self, guest: u32) -> Result<usize, String> {
        Ok(if guest == 0 { 0 } else { HOST_ID + guest as usize })
    }

    fn id_to_guest(&mut self, host: usize) -> Result<u32, String> {
        Ok(if host == 0 { 0 } else { (host - HOST_ID) as u32 })
    }

    fn sel_to_host(&mut self, guest: u32) -> Result<usize, String> {
        Ok(HOST_SEL + guest as usize)
    }

    fn sel_to_guest(&mut self, host: usize) -> Result<u32, String> {
        Ok((host - HOST_SEL) as u32)
    }

    fn object_text(&mut self, guest: u32) -> Option<String> {
        self.texts.get(&guest).cloned()
    }

    fn opaque_to_guest(&mut self, host: usize) -> Result<u32, String> {
        let index = self.opaque.iter().position(|entry| *entry == host).unwrap_or_else(|| {
            self.opaque.push(host);
            self.opaque.len() - 1
        });
        Ok(OPAQUE_BASE + index as u32 * 4)
    }

    fn opaque_to_host(&mut self, guest: u32) -> Option<usize> {
        guest
            .checked_sub(OPAQUE_BASE)
            .and_then(|offset| self.opaque.get(offset as usize / 4))
            .copied()
    }
}

pub(super) fn words(list: &[u32]) -> impl Fn(u32) -> u32 + '_ {
    move |i| list.get(i as usize).copied().unwrap_or(0)
}

pub(super) fn plain_options() -> HostCallOptions {
    HostCallOptions::default()
}

pub(super) fn float_bits(value: f32) -> u32 {
    value.to_bits()
}
