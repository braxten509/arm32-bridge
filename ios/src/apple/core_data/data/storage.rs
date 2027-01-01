//! Backing byte storage and heap selection for `NSData` and `NSMutableData`.
//!
//! Used by `super` (`data::mod`, `data::methods`) and `guest32::fw` (via `keep_bytes_in`) so data
//! bytes come from a 32-bit game's reachable heap while one runs, and from host `malloc` otherwise.
//! Uses `crate::apple_system::heap` for freeing 64-bit guest `malloc` blocks.
//!
//! Main parts, in order: default host heap constants, global heap guard state, `ByteHeap`,
//! `HeapHeld`, `Bytes` buffer methods, public heap selectors (`keep_bytes_in`, `game_free`), and
//! raw slice helper.

use std::sync::{Mutex, RwLock};

use crate::apple_system::heap;

const MIN_CAPACITY: usize = 16;

const HOST_HEAP: ByteHeap = ByteHeap {
    alloc: |size| unsafe { libc::malloc(size) as *mut u8 },
    free: |pointer| unsafe { libc::free(pointer as *mut libc::c_void) },
    // A 64-bit game's malloc is the layer's (apple_system::heap).
    free_malloced: |pointer| heap::free(pointer as *mut libc::c_void),
};

static HEAP: RwLock<ByteHeap> = RwLock::new(HOST_HEAP);

/// How many active guards hold the overridden heap choice (see [`keep_bytes_in`]).
static HOLDERS: Mutex<usize> = Mutex::new(0);

/// Allocator hooks telling `NSData` where to allocate and free backing byte buffers.
#[derive(Clone, Copy)]
pub struct ByteHeap {
    pub alloc: fn(usize) -> *mut u8,
    pub free: fn(*mut u8),
    /// Frees a block from the game's own malloc (bytes handed over with no copy).
    pub free_malloced: fn(*mut u8),
}

/// Scope guard keeping new data buffers in the chosen heap until the last holder drops.
#[must_use]
pub struct HeapHeld(());

impl Drop for HeapHeld {
    fn drop(&mut self) {
        let mut holders = HOLDERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *holders -= 1;
        if *holders == 0 {
            *HEAP.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = HOST_HEAP;
        }
    }
}

/// How a buffer is given back when its data goes.
pub enum Free {
    /// A heap's own function.
    Function(fn(*mut u8)),
    /// What the game handed over with these very bytes: two datas over one address each keep their own.
    Own(Box<dyn FnOnce(*mut u8)>),
}

/// Owned or borrowed byte buffer stored inside an `NSData` or `NSMutableData` instance.
pub struct Bytes {
    pointer: *mut u8,
    length: usize,
    capacity: usize,
    /// How `pointer` is freed; `None` when the bytes stay someone else's.
    free: Option<Free>,
}

impl Drop for Bytes {
    fn drop(&mut self) {
        match self.free.take().filter(|_| !self.pointer.is_null()) {
            Some(Free::Function(free)) => free(self.pointer),
            Some(Free::Own(free)) => free(self.pointer),
            None => {}
        }
    }
}

impl Bytes {
    pub(super) const EMPTY: Bytes = Bytes {
        pointer: std::ptr::null_mut(),
        length: 0,
        capacity: 0,
        free: None,
    };

    pub(super) fn from_raw(pointer: *mut u8, length: usize, free: Option<Free>) -> Bytes {
        Bytes {
            pointer,
            length,
            capacity: length,
            free,
        }
    }

    pub fn as_slice(&self) -> &[u8] {
        if self.length == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(self.pointer, self.length) }
        }
    }

    pub fn len(&self) -> usize {
        self.length
    }

    pub fn is_empty(&self) -> bool {
        self.length == 0
    }

    /// Returns the buffer's base pointer (never null, even when empty).
    pub fn pointer(&mut self) -> *mut u8 {
        if self.pointer.is_null() {
            self.move_to(1, &[]);
        }
        self.pointer
    }

    /// Moves to fresh memory of at least `capacity` bytes holding `start` before freeing old storage.
    fn move_to(&mut self, capacity: usize, start: &[u8]) {
        let current_heap = current_heap();
        let capacity = capacity.max(MIN_CAPACITY);
        let pointer = (current_heap.alloc)(capacity);
        assert!(!pointer.is_null(), "out of memory for {capacity} data bytes");
        unsafe { std::ptr::copy_nonoverlapping(start.as_ptr(), pointer, start.len()) };
        // The assignment drops (frees) the old bytes.
        *self = Bytes {
            pointer,
            length: start.len(),
            capacity,
            free: Some(Free::Function(current_heap.free)),
        };
    }

    /// Ensures owned storage with room for at least `total` bytes (grown by doubling).
    pub fn reserve(&mut self, total: usize) {
        if self.free.is_none() || total > self.capacity {
            let old = (self.pointer, self.length);
            let keep = if old.1 == 0 {
                &[][..]
            } else {
                unsafe { std::slice::from_raw_parts(old.0, old.1) }
            };
            self.move_to(total.max(self.capacity * 2), keep);
        }
    }

    /// Resizes the buffer to `length`, zero-filling any newly exposed bytes.
    pub fn resize(&mut self, length: usize) {
        if length > self.length {
            self.reserve(length);
            unsafe { std::ptr::write_bytes(self.pointer.add(self.length), 0, length - self.length) };
        }
        self.length = length;
    }

    /// Appends `bytes` (which may overlap with this buffer).
    pub fn extend(&mut self, bytes: &[u8]) {
        let total = self.length + bytes.len();
        if self.free.is_none() || total > self.capacity {
            let mut joined = self.as_slice().to_vec();
            joined.extend_from_slice(bytes);
            self.move_to(total.max(self.capacity * 2), &joined);
            return;
        }
        unsafe { std::ptr::copy(bytes.as_ptr(), self.pointer.add(self.length), bytes.len()) };
        self.length = total;
    }

    /// Replaces the buffer's contents with `bytes` (which may overlap with this buffer).
    pub fn set(&mut self, bytes: &[u8]) {
        if self.free.is_none() || bytes.len() > self.capacity {
            self.move_to(bytes.len(), bytes);
            return;
        }
        unsafe { std::ptr::copy(bytes.as_ptr(), self.pointer, bytes.len()) };
        self.length = bytes.len();
    }
}

/// Routes new data allocations to `selected_heap` while the returned guard is alive.
///
/// Buffers allocated before or after this scope keep their own freeing hooks.
pub fn keep_bytes_in(selected_heap: ByteHeap) -> HeapHeld {
    let mut holders = HOLDERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *holders += 1;
    *HEAP.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = selected_heap;
    HeapHeld(())
}

/// Returns the free function for `malloc` blocks handed over by the running game.
pub fn game_free() -> fn(*mut u8) {
    current_heap().free_malloced
}

pub(super) unsafe fn slice<'a>(bytes: *const u8, length: usize) -> &'a [u8] {
    if bytes.is_null() || length == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(bytes, length)
    }
}

fn current_heap() -> ByteHeap {
    *HEAP.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}
