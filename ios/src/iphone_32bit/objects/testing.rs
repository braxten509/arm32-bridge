//! In-memory fake 32-bit guest implementing `GuestSide` for Objective-C bridge unit tests.
//!
//! Used by unit tests in `bridge/`, `functions/`, `forward_tests`, `iphone_32bit`, and
//! `apple/screens/` to test bridging without starting the ARM translator. Uses
//! `super::bridge::GuestSide` and standard synchronization primitives.
//!
//! Main parts, in order: address-space constants, the `Fake` test double and its memory/code
//! helpers, and its `GuestSide` implementation.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use super::bridge::GuestSide;

pub const BASE: u32 = 0x10_0000;
/// Where the made-up runtime functions' addresses start (no memory there).
const FUNCTIONS: u32 = 0x9000_0000;
const SIZE: usize = 0x10_0000;
const INITIAL_OFFSET: u32 = 0x1000;
const FUNCTION_STRIDE: u32 = 8;

type Code = Arc<dyn Fn(&[u32]) -> u64 + Send + Sync>;

pub struct Fake {
    memory: *mut u8,
    next: Mutex<u32>,
    code: Mutex<HashMap<u32, Code>>,
    functions: Mutex<Vec<String>>,
    pub freed: Mutex<Vec<u32>>,
    /// How deeply calls may nest (as the translator's return traps limit them).
    pub depth_limit: AtomicU32,
    depth: AtomicU32,
}

unsafe impl Sync for Fake {}
unsafe impl Send for Fake {}

impl Fake {
    pub fn new() -> &'static Fake {
        let memory = Box::leak(vec![0u8; SIZE].into_boxed_slice()).as_mut_ptr();
        Box::leak(Box::new(Fake {
            memory,
            next: Mutex::new(BASE + INITIAL_OFFSET),
            code: Mutex::new(HashMap::new()),
            functions: Mutex::new(Vec::new()),
            freed: Mutex::new(Vec::new()),
            depth_limit: AtomicU32::new(u32::MAX),
            depth: AtomicU32::new(0),
        }))
    }

    pub fn code(&self, implementation: u32, handler: impl Fn(&[u32]) -> u64 + Send + Sync + 'static) {
        self.code.lock().unwrap().insert(implementation, Arc::new(handler));
    }

    pub fn u32_at(&self, address: u32) -> u32 {
        u32::from_le_bytes(self.read(address, 4).try_into().unwrap())
    }

    pub fn put_words(&self, address: u32, words: &[u32]) {
        self.write(
            address,
            &words.iter().flat_map(|word| word.to_le_bytes()).collect::<Vec<_>>(),
        );
    }

    pub fn words(&self, words: &[u32]) -> u32 {
        let at = self.alloc_permanent(words.len() as u32 * 4);
        self.put_words(at, words);
        at
    }

    /// The runtime function a `function_address` answer stands for.
    pub fn function_at(&self, address: u32) -> Option<String> {
        let index = address.checked_sub(FUNCTIONS)? / FUNCTION_STRIDE;
        address
            .is_multiple_of(FUNCTION_STRIDE)
            .then(|| self.functions.lock().unwrap().get(index as usize).cloned())
            .flatten()
    }

    pub fn text(&self, text: &str) -> u32 {
        let at = self.alloc_permanent(text.len() as u32 + 1);
        self.write(at, &[text.as_bytes(), &[0]].concat());
        at
    }
}

impl GuestSide for Fake {
    fn read(&self, address: u32, length: u32) -> Vec<u8> {
        assert!(
            address >= BASE && (address - BASE) as usize + length as usize <= SIZE,
            "fake read at {address:#x}"
        );
        unsafe { std::slice::from_raw_parts(self.memory.add((address - BASE) as usize), length as usize).to_vec() }
    }

    fn write(&self, address: u32, data: &[u8]) {
        assert!(
            address >= BASE && (address - BASE) as usize + data.len() <= SIZE,
            "fake write at {address:#x}"
        );
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), self.memory.add((address - BASE) as usize), data.len()) }
    }

    fn alloc(&self, size: u32) -> u32 {
        self.alloc_permanent(size)
    }

    fn free(&self, address: u32) {
        self.freed.lock().unwrap().push(address);
    }

    fn alloc_permanent(&self, size: u32) -> u32 {
        let mut next = self.next.lock().unwrap();
        let at = *next;
        *next += size.max(1).div_ceil(8) * 8;
        at
    }

    fn host_address(&self, address: u32) -> usize {
        self.memory as usize + (address - BASE) as usize
    }

    fn guest_address(&self, host: usize) -> Option<u32> {
        let start = self.memory as usize;
        (host >= start && host < start + SIZE).then(|| BASE + (host - start) as u32)
    }

    fn function_address(&self, name: &str) -> u32 {
        let mut functions = self.functions.lock().unwrap();
        let index = functions.iter().position(|entry| entry == name).unwrap_or_else(|| {
            functions.push(name.to_string());
            functions.len() - 1
        });
        FUNCTIONS + index as u32 * FUNCTION_STRIDE
    }

    fn call(&self, implementation: u32, words: &[u32]) -> Result<u64, String> {
        let code = self
            .code
            .lock()
            .unwrap()
            .get(&implementation)
            .cloned()
            .ok_or(format!("no fake code at {implementation:#x}"))?;
        if self.depth.load(Ordering::SeqCst) >= self.depth_limit.load(Ordering::SeqCst) {
            return Err("guest calls nested too deeply".into());
        }
        self.depth.fetch_add(1, Ordering::SeqCst);
        let result = code(words);
        self.depth.fetch_sub(1, Ordering::SeqCst);
        Ok(result)
    }

    fn nested_calls_left(&self) -> u32 {
        self.depth_limit
            .load(Ordering::SeqCst)
            .saturating_sub(self.depth.load(Ordering::SeqCst))
    }
}
