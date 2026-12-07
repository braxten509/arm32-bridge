//! Decoders for the dyld rebase and bind opcode streams of `LC_DYLD_INFO(_ONLY)`.
//!
//! Used by `crate::image` when parsing an image's dyld info, with its record types and
//! `FIXUP_WIDTH` re-exported at the crate root for `plan` and host loaders. Depends on
//! `crate::error` and `crate::read`.
//!
//! Main parts, in order: fix-up and opcode constants, public record types (`FixupKind`,
//! `BindSource`, `LibraryRef`, `Rebase32`, `Bind32`, `WeakDefinition`), internal decoder state
//! types, `decode_rebases`, `decode_binds`, and the library-ordinal helper.

use crate::error::ErrorKind::{InvalidReference, Malformed, OutOfRange, Overflow, Unsupported};
use crate::error::{fail, Result};
use crate::read::{step32, Stream};

/// Width in bytes of every fix-up slot in a 32-bit image.
pub const FIXUP_WIDTH: u8 = 4;

const FIXUP_TYPE_POINTER: u8 = 1;
const FIXUP_TYPE_TEXT_ABSOLUTE32: u8 = 2;
const FIXUP_TYPE_TEXT_PCREL32: u8 = 3;

const OPCODE_MASK: u8 = 0xF0;
const IMMEDIATE_MASK: u8 = 0x0F;

const REBASE_DONE: u8 = 0x00;
const REBASE_SET_TYPE_IMMEDIATE: u8 = 0x10;
const REBASE_SET_SEGMENT_AND_OFFSET_ULEB: u8 = 0x20;
const REBASE_ADD_ADDRESS_ULEB: u8 = 0x30;
const REBASE_ADD_ADDRESS_IMMEDIATE_SCALED: u8 = 0x40;
const REBASE_DO_IMMEDIATE_TIMES: u8 = 0x50;
const REBASE_DO_ULEB_TIMES: u8 = 0x60;
const REBASE_DO_ADD_ADDRESS_ULEB: u8 = 0x70;
const REBASE_DO_ULEB_TIMES_SKIPPING_ULEB: u8 = 0x80;

const BIND_DONE: u8 = 0x00;
const BIND_SET_DYLIB_ORDINAL_IMMEDIATE: u8 = 0x10;
const BIND_SET_DYLIB_ORDINAL_ULEB: u8 = 0x20;
const BIND_SET_DYLIB_SPECIAL_IMMEDIATE: u8 = 0x30;
const BIND_SET_SYMBOL_TRAILING_FLAGS_IMMEDIATE: u8 = 0x40;
const BIND_SET_TYPE_IMMEDIATE: u8 = 0x50;
const BIND_SET_ADDEND_SLEB: u8 = 0x60;
const BIND_SET_SEGMENT_AND_OFFSET_ULEB: u8 = 0x70;
const BIND_ADD_ADDRESS_ULEB: u8 = 0x80;
const BIND_DO_BIND: u8 = 0x90;
const BIND_DO_BIND_ADD_ADDRESS_ULEB: u8 = 0xA0;
const BIND_DO_BIND_ADD_ADDRESS_IMMEDIATE_SCALED: u8 = 0xB0;
const BIND_DO_BIND_ULEB_TIMES_SKIPPING_ULEB: u8 = 0xC0;
const BIND_THREADED: u8 = 0xD0;

const BIND_FLAG_WEAK_IMPORT: u8 = 0x1;
const BIND_FLAG_NON_WEAK_DEFINITION: u8 = 0x8;
const SPECIAL_ORDINAL_SIGN_BITS: u8 = 0xF0;

const ORDINAL_SELF_IMAGE: i64 = 0;
const ORDINAL_MAIN_EXECUTABLE: i64 = -1;
const ORDINAL_FLAT_LOOKUP: i64 = -2;
const ORDINAL_WEAK_LOOKUP: i64 = -3;

const ADDEND_MIN: i64 = -(1i64 << 31);
const ADDEND_MAX_EXCLUSIVE: i64 = 1i64 << 32;

/// How the fixed-up slot is written. Kept apart because the runtime must
/// write them differently (`*slot = value` versus `*slot = value - (slot + 4)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FixupKind {
    /// `REBASE_TYPE_POINTER` / `BIND_TYPE_POINTER`.
    Pointer,
    /// `*_TYPE_TEXT_ABSOLUTE32`: an absolute 32-bit value inside code.
    TextAbsolute32,
    /// `*_TYPE_TEXT_PCREL32`: a 32-bit value relative to slot + 4, inside code.
    TextPcrel32,
}

impl FixupKind {
    fn from_type(value: u8, what: &str) -> Result<Self> {
        match value {
            FIXUP_TYPE_POINTER => Ok(FixupKind::Pointer),
            FIXUP_TYPE_TEXT_ABSOLUTE32 => Ok(FixupKind::TextAbsolute32),
            FIXUP_TYPE_TEXT_PCREL32 => Ok(FixupKind::TextPcrel32),
            other => fail(Malformed, format!("{what}: unknown fix-up type {other}")),
        }
    }

    /// The word llvm-objdump prints for this type.
    pub fn name(self) -> &'static str {
        match self {
            FixupKind::Pointer => "pointer",
            FixupKind::TextAbsolute32 => "text abs32",
            FixupKind::TextPcrel32 => "text rel32",
        }
    }

    pub fn is_text(self) -> bool {
        self != FixupKind::Pointer
    }
}

/// Which bind stream a record came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindSource {
    Normal,
    Lazy,
    Weak,
}

/// Where a bind looks for its symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryRef {
    /// Ordinal 0: this image.
    SelfImage,
    /// Ordinal -1: the main program.
    MainExecutable,
    /// Ordinal -2: search every loaded image.
    FlatLookup,
    /// Ordinal -3: the weak-definition lookup.
    WeakLookup,
    /// 1-based index into [`crate::Image32::dylibs`].
    Dylib(u32),
}

impl LibraryRef {
    /// The raw dyld ordinal value.
    pub fn ordinal(self) -> i64 {
        match self {
            LibraryRef::SelfImage => ORDINAL_SELF_IMAGE,
            LibraryRef::MainExecutable => ORDINAL_MAIN_EXECUTABLE,
            LibraryRef::FlatLookup => ORDINAL_FLAT_LOOKUP,
            LibraryRef::WeakLookup => ORDINAL_WEAK_LOOKUP,
            LibraryRef::Dylib(ordinal) => i64::from(ordinal),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rebase32 {
    /// Unslid address of the slot.
    pub address: u32,
    /// Index into [`crate::Image32::segments`].
    pub segment: usize,
    pub kind: FixupKind,
    pub width: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bind32 {
    pub source: BindSource,
    /// Unslid address of the slot.
    pub address: u32,
    /// Index into [`crate::Image32::segments`].
    pub segment: usize,
    pub kind: FixupKind,
    pub width: u8,
    /// `None` for weak-stream records: those are resolved by weak coalescing,
    /// not by a library ordinal.
    pub library: Option<LibraryRef>,
    pub symbol: String,
    /// Added to the symbol's address; dyld does this sum in 32 bits.
    pub addend: i64,
    /// `BIND_SYMBOL_FLAGS_WEAK_IMPORT`: a missing symbol binds to 0.
    pub weak_import: bool,
    /// Lazy records only: the stream offset of this record's opcode run, the
    /// number the stub helper hands to dyld_stub_binder.
    pub lazy_offset: Option<u32>,
}

/// A `BIND_SYMBOL_FLAGS_NON_WEAK_DEFINITION` entry of the weak stream: this
/// image has a strong definition that should win over weak ones elsewhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeakDefinition {
    pub symbol: String,
    /// How many weak-stream bind records came before it (stream order).
    pub position: usize,
}

/// What the decoder needs to know about a segment.
pub(crate) struct SegmentSpan {
    pub vm_address: u32,
    pub vm_size: u32,
    pub writable: bool,
    pub executable: bool,
}

pub(crate) struct BindOutput {
    pub binds: Vec<Bind32>,
    pub weak_definitions: Vec<WeakDefinition>,
}

struct Context<'a> {
    segments: &'a [SegmentSpan],
    dylib_count: usize,
    what: &'static str,
    /// Weak bind streams emitted by older Apple `ld64` include `BIND_TYPE_POINTER`
    /// slots for inline ARM `switch` jump tables inside weak C++ templates in `__TEXT`.
    allow_executable_pointer: bool,
}

impl Context<'_> {
    fn segment_start(&self, index: u8, offset: u64) -> Result<(usize, u32)> {
        let segment = self.segments.get(usize::from(index)).ok_or_else(|| {
            crate::Error::new(
                InvalidReference,
                format!("{}: names missing segment {index}", self.what),
            )
        })?;
        if offset > u64::from(segment.vm_size) {
            return fail(
                OutOfRange,
                format!("{}: offset {offset:#x} is past the end of segment {index}", self.what),
            );
        }
        // A segment may end exactly at 2^32, so its end offset has no 32-bit address.
        let address = u64::from(segment.vm_address) + offset;
        if address > u64::from(u32::MAX) {
            return fail(
                OutOfRange,
                format!("{}: segment {index} offset {offset:#x} is past 32 bits", self.what),
            );
        }
        Ok((usize::from(index), address as u32))
    }

    /// Checks a slot before it is recorded: inside the segment the stream
    /// named, all 4 bytes, and in a segment that may hold this kind of fix-up.
    fn check_slot(&self, segment: Option<usize>, address: u32, kind: FixupKind) -> Result<usize> {
        let index = match segment {
            Some(index) => index,
            None => {
                return fail(
                    InvalidReference,
                    format!("{}: fix-up before any segment was set", self.what),
                )
            }
        };
        let span = &self.segments[index];
        let start = u64::from(span.vm_address);
        let end = start + u64::from(span.vm_size);
        if u64::from(address) < start || u64::from(address) + u64::from(FIXUP_WIDTH) > end {
            return fail(
                OutOfRange,
                format!(
                    "{}: slot {address:#x} is outside segment {index} ({start:#x}..{end:#x})",
                    self.what
                ),
            );
        }
        if kind.is_text() && !span.executable {
            return fail(
                InvalidReference,
                format!("{}: text fix-up at {address:#x} in a non-code segment", self.what),
            );
        }
        let pointer_allowed = span.writable || (self.allow_executable_pointer && span.executable);
        if !kind.is_text() && !pointer_allowed {
            return fail(
                InvalidReference,
                format!("{}: pointer fix-up at {address:#x} in a read-only segment", self.what),
            );
        }
        Ok(index)
    }

    /// A repeat count can never be larger than the number of slots in the segment.
    fn check_count(&self, segment: Option<usize>, count: u64) -> Result<u64> {
        let limit = segment
            .and_then(|index| self.segments.get(index))
            .map(|span| u64::from(span.vm_size) / u64::from(FIXUP_WIDTH) + 1)
            .unwrap_or(0);
        if count > limit {
            return fail(
                Overflow,
                format!("{}: repeat count {count} exceeds the segment's slots", self.what),
            );
        }
        Ok(count)
    }
}

#[derive(Default)]
struct BindState {
    ordinal: Option<i64>,
    symbol: Option<String>,
    flags: u8,
    kind: Option<FixupKind>,
    addend: i64,
    segment: Option<usize>,
    address: u32,
}

pub(crate) fn decode_rebases(bytes: &[u8], segments: &[SegmentSpan]) -> Result<Vec<Rebase32>> {
    let context = Context {
        segments,
        dylib_count: 0,
        what: "rebase stream",
        allow_executable_pointer: false,
    };
    let mut stream = Stream::new(bytes, "rebase stream");
    let mut rebases = Vec::new();
    let mut kind = FixupKind::Pointer;
    let mut segment: Option<usize> = None;
    let mut address = 0u32;
    let width = u32::from(FIXUP_WIDTH);
    let push = |segment: Option<usize>, address: u32, kind: FixupKind, rebases: &mut Vec<Rebase32>| -> Result<()> {
        let segment = context.check_slot(segment, address, kind)?;
        rebases.push(Rebase32 {
            address,
            segment,
            kind,
            width: FIXUP_WIDTH,
        });
        Ok(())
    };
    while !stream.done() {
        let byte = stream.byte()?;
        let immediate = byte & IMMEDIATE_MASK;
        match byte & OPCODE_MASK {
            REBASE_DONE => break,
            REBASE_SET_TYPE_IMMEDIATE => kind = FixupKind::from_type(immediate, "rebase stream")?,
            REBASE_SET_SEGMENT_AND_OFFSET_ULEB => {
                let (index, start) = context.segment_start(immediate, stream.uleb()?)?;
                segment = Some(index);
                address = start;
            }
            REBASE_ADD_ADDRESS_ULEB => address = address.wrapping_add(step32(stream.uleb()?, "rebase stream")?),
            REBASE_ADD_ADDRESS_IMMEDIATE_SCALED => address = address.wrapping_add(u32::from(immediate) * width),
            REBASE_DO_IMMEDIATE_TIMES => {
                for _ in 0..immediate {
                    push(segment, address, kind, &mut rebases)?;
                    address = address.wrapping_add(width);
                }
            }
            REBASE_DO_ULEB_TIMES => {
                let count = context.check_count(segment, stream.uleb()?)?;
                for _ in 0..count {
                    push(segment, address, kind, &mut rebases)?;
                    address = address.wrapping_add(width);
                }
            }
            REBASE_DO_ADD_ADDRESS_ULEB => {
                push(segment, address, kind, &mut rebases)?;
                let step = step32(stream.uleb()?, "rebase stream")?;
                address = address.wrapping_add(step).wrapping_add(width);
            }
            REBASE_DO_ULEB_TIMES_SKIPPING_ULEB => {
                let count = context.check_count(segment, stream.uleb()?)?;
                let skip = step32(stream.uleb()?, "rebase stream")?;
                for _ in 0..count {
                    push(segment, address, kind, &mut rebases)?;
                    address = address.wrapping_add(skip).wrapping_add(width);
                }
            }
            other => {
                return fail(
                    Malformed,
                    format!(
                        "rebase stream: unknown opcode {other:#04x} at {:#x}",
                        stream.position - 1
                    ),
                )
            }
        }
    }
    Ok(rebases)
}

pub(crate) fn decode_binds(
    bytes: &[u8],
    source: BindSource,
    segments: &[SegmentSpan],
    dylib_count: usize,
) -> Result<BindOutput> {
    let what = match source {
        BindSource::Normal => "bind stream",
        BindSource::Lazy => "lazy bind stream",
        BindSource::Weak => "weak bind stream",
    };
    let context = Context {
        segments,
        dylib_count,
        what,
        allow_executable_pointer: source == BindSource::Weak,
    };
    let mut stream = Stream::new(bytes, what);
    let mut output = BindOutput {
        binds: Vec::new(),
        weak_definitions: Vec::new(),
    };
    let mut state = BindState::default();
    let mut entry_start = 0usize;
    let width = u32::from(FIXUP_WIDTH);

    let emit = |state: &BindState, entry_start: usize, binds: &mut Vec<Bind32>| -> Result<()> {
        let kind = state.kind.unwrap_or(FixupKind::Pointer);
        let segment = context.check_slot(state.segment, state.address, kind)?;
        let symbol = match &state.symbol {
            Some(symbol) => symbol.clone(),
            None => {
                return fail(
                    InvalidReference,
                    format!("{what}: bind at {:#x} has no symbol", state.address),
                )
            }
        };
        if state.addend < ADDEND_MIN || state.addend >= ADDEND_MAX_EXCLUSIVE {
            return fail(
                Overflow,
                format!("{what}: addend {} for {symbol} does not fit 32 bits", state.addend),
            );
        }
        let library = if source == BindSource::Weak {
            None
        } else {
            Some(library_ref(state.ordinal.unwrap_or(0), context.dylib_count, what)?)
        };
        binds.push(Bind32 {
            source,
            address: state.address,
            segment,
            kind,
            width: FIXUP_WIDTH,
            library,
            symbol,
            addend: state.addend,
            weak_import: state.flags & BIND_FLAG_WEAK_IMPORT != 0,
            lazy_offset: (source == BindSource::Lazy).then_some(entry_start as u32),
        });
        Ok(())
    };

    while !stream.done() {
        let opcode_at = stream.position;
        let byte = stream.byte()?;
        let immediate = byte & IMMEDIATE_MASK;
        match byte & OPCODE_MASK {
            BIND_DONE => {
                if source != BindSource::Lazy {
                    break;
                }
                // Each lazy entry is run on its own by dyld_stub_binder, starting
                // from a clean state, so nothing carries over to the next entry.
                state = BindState::default();
                entry_start = stream.position;
            }
            BIND_SET_DYLIB_ORDINAL_IMMEDIATE | BIND_SET_DYLIB_ORDINAL_ULEB | BIND_SET_DYLIB_SPECIAL_IMMEDIATE => {
                if source == BindSource::Weak {
                    return fail(
                        Unsupported,
                        format!("{what}: library ordinal at {opcode_at:#x} in the weak stream"),
                    );
                }
                state.ordinal = Some(match byte & OPCODE_MASK {
                    BIND_SET_DYLIB_ORDINAL_IMMEDIATE => i64::from(immediate),
                    BIND_SET_DYLIB_ORDINAL_ULEB => {
                        let value = stream.uleb()?;
                        if value > u64::from(u32::MAX) {
                            return fail(Overflow, format!("{what}: library ordinal {value} is too large"));
                        }
                        value as i64
                    }
                    _ => {
                        if immediate == 0 {
                            0
                        } else {
                            i64::from((immediate | SPECIAL_ORDINAL_SIGN_BITS) as i8)
                        }
                    }
                });
            }
            BIND_SET_SYMBOL_TRAILING_FLAGS_IMMEDIATE => {
                state.flags = immediate;
                let symbol = stream.null_terminated_string()?;
                if source == BindSource::Weak && immediate & BIND_FLAG_NON_WEAK_DEFINITION != 0 {
                    output.weak_definitions.push(WeakDefinition {
                        symbol: symbol.clone(),
                        position: output.binds.len(),
                    });
                } else if immediate & !BIND_FLAG_WEAK_IMPORT != 0 {
                    return fail(Unsupported, format!("{what}: symbol flags {immediate:#x} for {symbol}"));
                }
                state.symbol = Some(symbol);
            }
            BIND_SET_TYPE_IMMEDIATE => state.kind = Some(FixupKind::from_type(immediate, what)?),
            BIND_SET_ADDEND_SLEB => state.addend = stream.sleb()?,
            BIND_SET_SEGMENT_AND_OFFSET_ULEB => {
                let (index, start) = context.segment_start(immediate, stream.uleb()?)?;
                state.segment = Some(index);
                state.address = start;
            }
            BIND_ADD_ADDRESS_ULEB => state.address = state.address.wrapping_add(step32(stream.uleb()?, what)?),
            BIND_DO_BIND => {
                emit(&state, entry_start, &mut output.binds)?;
                state.address = state.address.wrapping_add(width);
            }
            BIND_DO_BIND_ADD_ADDRESS_ULEB => {
                emit(&state, entry_start, &mut output.binds)?;
                let step = step32(stream.uleb()?, what)?;
                state.address = state.address.wrapping_add(step).wrapping_add(width);
            }
            BIND_DO_BIND_ADD_ADDRESS_IMMEDIATE_SCALED => {
                emit(&state, entry_start, &mut output.binds)?;
                state.address = state.address.wrapping_add(u32::from(immediate) * width + width);
            }
            BIND_DO_BIND_ULEB_TIMES_SKIPPING_ULEB => {
                let count = context.check_count(state.segment, stream.uleb()?)?;
                let skip = step32(stream.uleb()?, what)?;
                for _ in 0..count {
                    emit(&state, entry_start, &mut output.binds)?;
                    state.address = state.address.wrapping_add(skip).wrapping_add(width);
                }
            }
            BIND_THREADED => {
                return fail(
                    Unsupported,
                    format!("{what}: threaded binds (arm64e only) at {opcode_at:#x}"),
                )
            }
            other => {
                return fail(
                    Malformed,
                    format!("{what}: unknown opcode {other:#04x} at {opcode_at:#x}"),
                )
            }
        }
    }
    Ok(output)
}

fn library_ref(ordinal: i64, dylib_count: usize, what: &str) -> Result<LibraryRef> {
    match ordinal {
        ORDINAL_SELF_IMAGE => Ok(LibraryRef::SelfImage),
        ORDINAL_MAIN_EXECUTABLE => Ok(LibraryRef::MainExecutable),
        ORDINAL_FLAT_LOOKUP => Ok(LibraryRef::FlatLookup),
        ORDINAL_WEAK_LOOKUP => Ok(LibraryRef::WeakLookup),
        ordinal if ordinal > 0 && (ordinal as u64) <= dylib_count as u64 => Ok(LibraryRef::Dylib(ordinal as u32)),
        ordinal => fail(
            InvalidReference,
            format!("{what}: library ordinal {ordinal} but only {dylib_count} libraries"),
        ),
    }
}
