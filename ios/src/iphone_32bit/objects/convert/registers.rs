//! AAPCS64 and armv7 register frames, inline scratch buffers, and register packing.
//!
//! Used by `objects::convert::{host_call, guest_call}`, `objects::forward`, `objects::mirror`,
//! and `objects::bridge` to move converted argument and return bytes into and out of host
//! registers (`x0`-`x8`, `d0`-`d7`, stack) and armv7 word streams (`r0`-`r3`, stack).
//! Uses `objects::encoding::Ty` and `super::values`.
//!
//! Main parts, in order: register/buffer constants, ABI frame and scratch types (`HostArgs`,
//! `ArgReader`, `HostRet`, `HostFrame`, `GuestRet`, `Bytes`), packing and extraction helpers,
//! and private word-slicing utilities.

use super::super::encoding::Ty;
use super::values::{float_register_as_double, HostTy};

/// Number of general-purpose argument registers (`x0`-`x7`) in AAPCS64.
const GENERAL_ARG_REGISTERS: usize = 8;
/// Number of SIMD/floating-point argument registers (`d0`-`d7`) in AAPCS64.
const FLOAT_ARG_REGISTERS: usize = 8;
/// Largest non-HFA struct size passed directly in `x` registers under AAPCS64.
const DIRECT_STRUCT_BYTES: u32 = 16;
/// Inline capacity of [`Bytes`] (covers every common type including `CGAffineTransform`).
const INLINE_CAPACITY: usize = 64;

/// Registers and stack slots prepared for a 64-bit host call.
#[derive(Default, Debug)]
pub struct HostArgs {
    /// `x0`-`x7`, plus `x8` for the indirect struct-return address.
    pub x: [u64; 9],
    pub d: [u64; 8],
    pub stack: Vec<u64>,
    ngrn: usize,
    nsrn: usize,
    /// Heap copies of large structs passed by reference for the duration of the call.
    temps: Vec<Box<[u64]>>,
}

impl HostArgs {
    pub(super) fn push(&mut self, host_type: &HostTy, bytes: &[u8]) {
        match host_type {
            HostTy::Int { .. } | HostTy::Ptr => self.push_general(first_word(bytes)),
            HostTy::F32 | HostTy::F64 => self.push_float(first_word(bytes)),
            HostTy::Struct { size, .. } => {
                if let Some((element, count)) = host_type.hfa() {
                    if self.nsrn + count as usize <= FLOAT_ARG_REGISTERS {
                        let step = element.size() as usize;
                        for i in 0..count as usize {
                            self.push_float(first_word(&bytes[i * step..(i + 1) * step]));
                        }
                    } else {
                        self.nsrn = FLOAT_ARG_REGISTERS;
                        self.stack.extend(word_iter(bytes));
                    }
                } else if *size <= DIRECT_STRUCT_BYTES {
                    if self.ngrn + bytes.len().div_ceil(8) <= GENERAL_ARG_REGISTERS {
                        for word in word_iter(bytes) {
                            self.push_general(word);
                        }
                    } else {
                        self.ngrn = GENERAL_ARG_REGISTERS;
                        self.stack.extend(word_iter(bytes));
                    }
                } else {
                    let copy: Box<[u64]> = words_of(bytes).into_boxed_slice();
                    let address = copy.as_ptr() as u64;
                    self.temps.push(copy);
                    self.push_general(address);
                }
            }
        }
    }

    fn push_general(&mut self, value: u64) {
        if self.ngrn < GENERAL_ARG_REGISTERS {
            self.x[self.ngrn] = value;
            self.ngrn += 1;
        } else {
            self.stack.push(value);
        }
    }

    fn push_float(&mut self, value: u64) {
        if self.nsrn < FLOAT_ARG_REGISTERS {
            self.d[self.nsrn] = value;
            self.nsrn += 1;
        } else {
            self.stack.push(value);
        }
    }
}

/// Incoming AAPCS64 reader that consumes arguments a host caller placed in a [`HostFrame`].
pub(super) struct ArgReader<'a> {
    frame: &'a HostFrame,
    ngrn: usize,
    nsrn: usize,
    slot: usize,
}

impl<'a> ArgReader<'a> {
    pub(super) fn new(frame: &'a HostFrame) -> ArgReader<'a> {
        ArgReader {
            frame,
            ngrn: 0,
            nsrn: 0,
            slot: 0,
        }
    }

    pub(super) fn take(&mut self, host_type: &HostTy, scalar_float: bool) -> Vec<u8> {
        let size = host_type.size() as usize;
        let mut output = match host_type {
            HostTy::Int { .. } | HostTy::Ptr => self.next_general().to_le_bytes().to_vec(),
            HostTy::F32 | HostTy::F64 if scalar_float => {
                float_register_as_double(self.next_float()).to_le_bytes().to_vec()
            }
            HostTy::F32 | HostTy::F64 => self.next_float().to_le_bytes().to_vec(),
            HostTy::Struct { size: total, .. } => {
                let words = (*total as usize).div_ceil(8);
                if let Some((element, count)) = host_type.hfa() {
                    let step = element.size() as usize;
                    let mut bytes = vec![0u8; size];
                    if self.nsrn + count as usize <= FLOAT_ARG_REGISTERS {
                        for i in 0..count as usize {
                            bytes[i * step..(i + 1) * step].copy_from_slice(&self.next_float().to_le_bytes()[..step]);
                        }
                    } else {
                        self.nsrn = FLOAT_ARG_REGISTERS;
                        let raw: Vec<u8> = (0..words).flat_map(|_| self.stack_word().to_le_bytes()).collect();
                        bytes.copy_from_slice(&raw[..size]);
                    }
                    bytes
                } else if *total <= DIRECT_STRUCT_BYTES {
                    if self.ngrn + words <= GENERAL_ARG_REGISTERS {
                        (0..words).flat_map(|_| self.next_general().to_le_bytes()).collect()
                    } else {
                        self.ngrn = GENERAL_ARG_REGISTERS;
                        (0..words).flat_map(|_| self.stack_word().to_le_bytes()).collect()
                    }
                } else {
                    let address = self.next_general() as *const u8;
                    unsafe { std::slice::from_raw_parts(address, size) }.to_vec()
                }
            }
        };
        output.resize(size.max(8), 0);
        output
    }

    fn stack_word(&mut self) -> u64 {
        let value = if self.frame.stack == 0 {
            0
        } else {
            unsafe { (self.frame.stack as *const u64).add(self.slot).read_unaligned() }
        };
        self.slot += 1;
        value
    }

    fn next_general(&mut self) -> u64 {
        if self.ngrn < GENERAL_ARG_REGISTERS {
            self.ngrn += 1;
            self.frame.x[self.ngrn - 1]
        } else {
            self.stack_word()
        }
    }

    fn next_float(&mut self) -> u64 {
        if self.nsrn < FLOAT_ARG_REGISTERS {
            self.nsrn += 1;
            self.frame.d[self.nsrn - 1]
        } else {
            self.stack_word()
        }
    }
}

/// Registers returned by a 64-bit host function (`x0`-`x1`, `d0`-`d3`).
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct HostRet {
    pub x: [u64; 2],
    pub d: [u64; 4],
}

/// Full register frame of a host call into a guest method, filled by the ARM64 trampoline.
#[derive(Debug, Default)]
#[repr(C)]
pub struct HostFrame {
    pub x: [u64; 9],
    pub d: [u64; 8],
    pub stack: usize,
    pub ret: HostRet,
}

/// The armv7 `r0`/`r1` register pair (or `stret` pointer) returned to a guest caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuestRet {
    pub r0: u32,
    pub r1: u32,
}

/// Inline-first byte buffer for one argument or result, avoiding per-message heap allocations.
pub(in super::super) struct Bytes {
    length: usize,
    inline: [u8; INLINE_CAPACITY],
    heap: Vec<u8>,
}

impl Bytes {
    pub(super) fn zeroed(length: usize) -> Bytes {
        Bytes {
            length,
            inline: [0; INLINE_CAPACITY],
            heap: if length > INLINE_CAPACITY {
                vec![0; length]
            } else {
                Vec::new()
            },
        }
    }

    /// Returns whether the bytes stay in inline storage without heap allocation.
    #[cfg(feature = "own_tests")]
    pub(super) fn is_inline(&self) -> bool {
        self.length <= INLINE_CAPACITY
    }

    /// Changes the buffer length, zero-filling any newly added bytes.
    fn resize(&mut self, length: usize) {
        if length > INLINE_CAPACITY && self.length <= INLINE_CAPACITY {
            self.heap = self.inline[..self.length].to_vec();
        }
        if length > INLINE_CAPACITY || self.length > INLINE_CAPACITY {
            self.heap.resize(length, 0);
        }
        if length <= INLINE_CAPACITY && self.length > INLINE_CAPACITY {
            self.inline[..length].copy_from_slice(&self.heap[..length]);
            self.heap = Vec::new();
        } else if length <= INLINE_CAPACITY && length > self.length {
            self.inline[self.length..length].fill(0);
        }
        self.length = length;
    }
}

impl std::ops::Deref for Bytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        if self.length <= INLINE_CAPACITY {
            &self.inline[..self.length]
        } else {
            &self.heap
        }
    }
}

impl std::ops::DerefMut for Bytes {
    fn deref_mut(&mut self) -> &mut [u8] {
        if self.length <= INLINE_CAPACITY {
            &mut self.inline[..self.length]
        } else {
            &mut self.heap
        }
    }
}

/// Whether `host_type` requires an indirect result buffer passed in `x8`.
pub(super) fn needs_indirect_result(host_type: &HostTy) -> bool {
    matches!(host_type, HostTy::Struct { size, .. } if *size > DIRECT_STRUCT_BYTES && host_type.hfa().is_none())
}

/// Collects host return bytes from `result` registers or the indirect `x8` buffer.
pub(super) fn host_result_bytes(
    host_type: &HostTy,
    result: &HostRet,
    scalar_float: bool,
    indirect: Option<&[u64]>,
) -> Bytes {
    let size = host_type.size() as usize;
    let append_words = |output: &mut Bytes, words: &mut dyn Iterator<Item = u64>| {
        let mut offset = 0;
        for word in words {
            output.resize(offset + 8);
            output[offset..offset + 8].copy_from_slice(&word.to_le_bytes());
            offset += 8;
        }
    };
    let mut output = Bytes::zeroed(0);
    match host_type {
        HostTy::Int { .. } | HostTy::Ptr => append_words(&mut output, &mut std::iter::once(result.x[0])),
        HostTy::F32 | HostTy::F64 if scalar_float => {
            append_words(&mut output, &mut std::iter::once(float_register_as_double(result.d[0])))
        }
        HostTy::F32 | HostTy::F64 => append_words(&mut output, &mut std::iter::once(result.d[0])),
        HostTy::Struct { .. } => match (host_type.hfa(), indirect) {
            (Some((element, count)), _) => {
                let step = element.size() as usize;
                for i in 0..count as usize {
                    output.resize(output.len() + step);
                    let offset = output.len() - step;
                    output[offset..].copy_from_slice(&result.d[i].to_le_bytes()[..step]);
                }
            }
            (None, Some(buffer)) => append_words(&mut output, &mut buffer.iter().copied()),
            (None, None) => append_words(&mut output, &mut result.x.iter().copied()),
        },
    }
    output.resize(size.max(8));
    output
}

/// Writes converted host result bytes into `frame`'s return registers or `x8` buffer.
pub(super) fn set_host_result(host_type: &HostTy, bytes: &[u8], frame: &mut HostFrame) {
    match host_type {
        HostTy::Int { .. } | HostTy::Ptr => frame.ret.x[0] = first_word(bytes),
        HostTy::F32 | HostTy::F64 => frame.ret.d[0] = first_word(bytes),
        HostTy::Struct { size, .. } => {
            if let Some((element, count)) = host_type.hfa() {
                let step = element.size() as usize;
                for i in 0..count as usize {
                    frame.ret.d[i] = first_word(&bytes[i * step..(i + 1) * step]);
                }
            } else if *size <= DIRECT_STRUCT_BYTES {
                for (i, word) in word_iter(bytes).enumerate().take(2) {
                    frame.ret.x[i] = word;
                }
            } else {
                let destination = frame.x[8] as *mut u8;
                unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), destination, *size as usize) };
            }
        }
    }
}

/// Reads `size` bytes starting at armv7 word index `first` from `words`.
pub(in super::super) fn guest_bytes(words: &dyn Fn(u32) -> u32, first: u32, size: u32) -> Bytes {
    let count = size.div_ceil(4).max(1);
    let mut output = Bytes::zeroed(count as usize * 4);
    for i in 0..count {
        let offset = i as usize * 4;
        output[offset..offset + 4].copy_from_slice(&words(first + i).to_le_bytes());
    }
    output.resize(size.max(1) as usize);
    output
}

/// Packs converted guest result bytes into armv7 `r0`/`r1`, widening small integers.
pub(in super::super) fn guest_ret_from_bytes(guest_type: &Ty, bytes: &[u8]) -> GuestRet {
    let mut raw = [0u8; 8];
    let count = bytes.len().min(8);
    raw[..count].copy_from_slice(&bytes[..count]);
    let low_word = match guest_type {
        Ty::Char { signed: true } => raw[0] as i8 as i32 as u32,
        Ty::Char { signed: false } | Ty::Bool => u32::from(raw[0]),
        Ty::Short { signed: true } => i16::from_le_bytes([raw[0], raw[1]]) as i32 as u32,
        Ty::Short { signed: false } => u32::from(u16::from_le_bytes([raw[0], raw[1]])),
        _ => u32::from_le_bytes(raw[..4].try_into().unwrap()),
    };
    GuestRet {
        r0: low_word,
        r1: u32::from_le_bytes(raw[4..8].try_into().unwrap()),
    }
}

/// Splits `bytes` into little-endian 8-byte host words (zero-padding the tail).
pub(super) fn words_of(bytes: &[u8]) -> Vec<u64> {
    word_iter(bytes).collect()
}

/// Whether `guest_type` is a bare `float` scalar (`f`), which may be `CGFloat` or C `float`.
pub(super) fn is_float_scalar(guest_type: &Ty) -> bool {
    matches!(guest_type, Ty::Float)
}

fn word_iter(bytes: &[u8]) -> impl Iterator<Item = u64> + '_ {
    bytes.chunks(8).map(|chunk| {
        let mut raw = [0u8; 8];
        raw[..chunk.len()].copy_from_slice(chunk);
        u64::from_le_bytes(raw)
    })
}

fn first_word(bytes: &[u8]) -> u64 {
    word_iter(bytes).next().unwrap_or(0)
}
