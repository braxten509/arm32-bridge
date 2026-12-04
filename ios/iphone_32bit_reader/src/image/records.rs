//! Typed Mach-O32 record structures for segments, sections, libraries, entries, and symbols.
//!
//! Used by `crate::image`, `crate::plan`, and `crate::objc`, and re-exported at the crate root
//! for the 32-bit iPhone host loader and inspection tools. Depends only on the Rust standard
//! library.
//!
//! Main parts, in order: Mach-O flag constants, `ByteRange`, `Section32`, `Segment32`,
//! `DylibKind` and `Dylib`, `ArmThreadState` and `Entry32`, `Symbol32`, and `EncryptionInfo`.

const VM_PROTECTION_WRITE: u32 = 0x2;
const VM_PROTECTION_EXECUTE: u32 = 0x4;

const SECTION_TYPE_MASK: u32 = 0xFF;
const SECTION_ZEROFILL: u8 = 0x1;
const SECTION_LARGE_ZEROFILL: u8 = 0xC;
const SECTION_THREAD_LOCAL_ZEROFILL: u8 = 0x12;

const CPSR_THUMB_BIT: u32 = 0x20;

const SYMBOL_STAB_MASK: u8 = 0xE0;
const SYMBOL_EXTERNAL_BIT: u8 = 0x01;
const SYMBOL_TYPE_MASK: u8 = 0x0E;
const SYMBOL_TYPE_SECTION: u8 = 0x0E;
const SYMBOL_THUMB_DEFINITION_BIT: u16 = 0x0008;
const SYMBOL_WEAK_REFERENCE_BIT: u16 = 0x0040;
const SYMBOL_WEAK_DEFINITION_BIT: u16 = 0x0080;
const SYMBOL_LIBRARY_ORDINAL_SHIFT: u32 = 8;

/// A byte range inside the chosen slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteRange {
    pub offset: u32,
    pub size: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section32 {
    pub segment_name: String,
    pub name: String,
    pub address: u32,
    pub size: u32,
    pub offset: u32,
    pub align: u32,
    pub flags: u32,
    pub reserved1: u32,
    pub reserved2: u32,
}

impl Section32 {
    /// `flags & SECTION_TYPE`, e.g. 0x7 lazy pointers, 0x9 initializers.
    pub fn section_type(&self) -> u8 {
        (self.flags & SECTION_TYPE_MASK) as u8
    }

    /// Zero-fill sections take address space but no file bytes.
    pub fn is_zero_fill(&self) -> bool {
        matches!(
            self.section_type(),
            SECTION_ZEROFILL | SECTION_LARGE_ZEROFILL | SECTION_THREAD_LOCAL_ZEROFILL
        )
    }

    pub fn contains(&self, address: u32) -> bool {
        address >= self.address && u64::from(address) < u64::from(self.address) + u64::from(self.size)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment32 {
    pub name: String,
    pub vm_address: u32,
    pub vm_size: u32,
    pub file_offset: u32,
    pub file_size: u32,
    pub max_protection: u32,
    pub initial_protection: u32,
    pub flags: u32,
    pub sections: Vec<Section32>,
}

impl Segment32 {
    /// The low no-access guard (normally `__PAGEZERO`): starts at 0, has no
    /// file bytes and no access rights. It is never mapped; the planner keeps
    /// it as a range the guest must leave unmapped.
    pub fn is_null_guard(&self) -> bool {
        self.vm_address == 0 && self.file_size == 0 && self.initial_protection == 0 && self.max_protection == 0
    }

    pub fn executable(&self) -> bool {
        self.initial_protection & VM_PROTECTION_EXECUTE != 0
    }

    pub fn writable(&self) -> bool {
        self.initial_protection & VM_PROTECTION_WRITE != 0
    }

    pub fn vm_end(&self) -> u64 {
        u64::from(self.vm_address) + u64::from(self.vm_size)
    }

    pub fn contains(&self, address: u32) -> bool {
        address >= self.vm_address && u64::from(address) < self.vm_end()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DylibKind {
    Normal,
    Weak,
    Reexport,
    Upward,
    Lazy,
}

/// A library load command; its position (from 1) is its bind ordinal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dylib {
    pub path: String,
    pub kind: DylibKind,
    pub current_version: u32,
    pub compatibility_version: u32,
}

/// `ARM_THREAD_STATE` as stored in `LC_UNIXTHREAD`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArmThreadState {
    pub r: [u32; 13],
    pub sp: u32,
    pub lr: u32,
    pub pc: u32,
    pub cpsr: u32,
}

/// How the program wants to be started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry32 {
    /// `LC_MAIN`: dyld calls `main(argc, argv, envp, apple)` as a normal
    /// function at `address` (bit 0 set means Thumb code).
    Main {
        address: u32,
        entry_offset: u64,
        stack_size: u64,
    },
    /// `LC_UNIXTHREAD`: dyld jumps to `pc` (the program's own `start`) with a
    /// kernel-style stack: argc at [sp], then argv, envp and apple pointers.
    /// It is not a function call; the state's registers are as stored.
    UnixThread(ArmThreadState),
}

impl Entry32 {
    /// Unslid entry address with the Thumb bit as stored in the file.
    pub fn address(&self) -> u32 {
        match self {
            Entry32::Main { address, .. } => *address,
            Entry32::UnixThread(state) => state.pc,
        }
    }

    pub fn is_thumb(&self) -> bool {
        match self {
            Entry32::Main { address, .. } => address & 1 != 0,
            Entry32::UnixThread(state) => state.pc & 1 != 0 || state.cpsr & CPSR_THUMB_BIT != 0,
        }
    }

    /// The address of the first instruction (Thumb bit cleared).
    pub fn code_address(&self) -> u32 {
        self.address() & !1
    }
}

/// One `nlist` entry, kept whole (stabs, undefined and weak entries included)
/// so a later weak-coalescing step has the raw facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol32 {
    pub name: String,
    pub string_index: u32,
    pub n_type: u8,
    pub n_sect: u8,
    pub n_desc: u16,
    pub value: u32,
}

impl Symbol32 {
    pub fn is_debug(&self) -> bool {
        self.n_type & SYMBOL_STAB_MASK != 0
    }

    pub fn is_external(&self) -> bool {
        !self.is_debug() && self.n_type & SYMBOL_EXTERNAL_BIT != 0
    }

    pub fn is_undefined(&self) -> bool {
        !self.is_debug() && self.n_type & SYMBOL_TYPE_MASK == 0
    }

    pub fn is_section_defined(&self) -> bool {
        !self.is_debug() && self.n_type & SYMBOL_TYPE_MASK == SYMBOL_TYPE_SECTION
    }

    /// `N_ARM_THUMB_DEF`: the value is Thumb code (add 1 when calling).
    pub fn is_thumb_definition(&self) -> bool {
        self.n_desc & SYMBOL_THUMB_DEFINITION_BIT != 0
    }

    /// `N_WEAK_DEF`: a weak definition that coalescing may replace.
    pub fn is_weak_definition(&self) -> bool {
        self.n_desc & SYMBOL_WEAK_DEFINITION_BIT != 0
    }

    /// `N_WEAK_REF`: an import that may be missing.
    pub fn is_weak_reference(&self) -> bool {
        self.n_desc & SYMBOL_WEAK_REFERENCE_BIT != 0
    }

    /// Two-level library ordinal of an undefined symbol.
    pub fn library_ordinal(&self) -> u8 {
        (self.n_desc >> SYMBOL_LIBRARY_ORDINAL_SHIFT) as u8
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncryptionInfo {
    pub offset: u32,
    pub size: u32,
    pub id: u32,
}
