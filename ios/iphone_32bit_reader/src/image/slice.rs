//! Universal Mach-O slice selection for 32-bit ARM iPhone programs.
//!
//! Used by `crate::image::Image32::parse_with` and re-exported at the crate root for callers that
//! inspect universal (fat) files before parsing. Depends on `crate::error` and `crate::read`.
//!
//! Main parts, in order: CPU and universal header constants, `ArmSubtype`, `SliceChoice`,
//! `ThinSlice`, and `choose_slice`.

use crate::error::ErrorKind::{NoMatchingSlice, Overflow, Overlap, Unsupported};
use crate::error::{fail, Error, Result};
use crate::read::{range, u32_be, u32_le};

pub const CPU_TYPE_ARM: u32 = 12;

const FAT_MAGIC: u32 = 0xCAFE_BABE;
const FAT_MAGIC_64: u32 = 0xCAFE_BABF;
const FAT_HEADER_SIZE: u64 = 8;
const FAT_ARCH_ENTRY_SIZE: u64 = 20;
const THIN_CPU_SUBTYPE_OFFSET: u64 = 8;

const ARM_SUBTYPE_MASK: u32 = 0x00FF_FFFF;
const SUBTYPE_ARMV6: u32 = 6;
const SUBTYPE_ARMV7: u32 = 9;
const SUBTYPE_ARMV7_FLOAT: u32 = 10;
const SUBTYPE_ARMV7_SWIFT: u32 = 11;
const SUBTYPE_ARMV7_WATCH: u32 = 12;

/// The 32-bit ARM CPU kinds a slice can be built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArmSubtype {
    V6,
    V7,
    V7F,
    V7S,
    V7K,
    Other(u32),
}

impl ArmSubtype {
    pub fn from_raw(value: u32) -> Self {
        match value & ARM_SUBTYPE_MASK {
            SUBTYPE_ARMV6 => ArmSubtype::V6,
            SUBTYPE_ARMV7 => ArmSubtype::V7,
            SUBTYPE_ARMV7_FLOAT => ArmSubtype::V7F,
            SUBTYPE_ARMV7_SWIFT => ArmSubtype::V7S,
            SUBTYPE_ARMV7_WATCH => ArmSubtype::V7K,
            other => ArmSubtype::Other(other),
        }
    }
}

/// Which slice of a universal file to read, most wanted first.
#[derive(Clone, Debug)]
pub struct SliceChoice {
    pub preference: Vec<ArmSubtype>,
}

impl Default for SliceChoice {
    /// Plain armv7 first: armv7s adds instructions (integer divide, VFPv4)
    /// that a translator may not cover; armv6 runs last.
    fn default() -> Self {
        SliceChoice {
            preference: vec![ArmSubtype::V7, ArmSubtype::V7S, ArmSubtype::V6],
        }
    }
}

/// Where the chosen 32-bit ARM program sits inside the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThinSlice {
    pub file_offset: u64,
    pub size: u64,
    pub subtype: ArmSubtype,
    /// Every 32-bit ARM subtype a universal file offered (empty for thin files).
    pub alternatives: Vec<ArmSubtype>,
}

/// Picks the slice to read: the whole file if thin, else the best ARM slice.
pub fn choose_slice(file: &[u8], choice: &SliceChoice) -> Result<ThinSlice> {
    let magic = u32_be(file, 0, "file magic")?;
    if magic == FAT_MAGIC_64 {
        return fail(Unsupported, "64-bit universal header (FAT_MAGIC_64)");
    }
    if magic != FAT_MAGIC {
        let subtype = ArmSubtype::from_raw(u32_le(file, THIN_CPU_SUBTYPE_OFFSET, "cpu subtype")?);
        return Ok(ThinSlice {
            file_offset: 0,
            size: file.len() as u64,
            subtype,
            alternatives: Vec::new(),
        });
    }
    let count = u64::from(u32_be(file, 4, "universal slice count")?);
    let table_bytes = count
        .checked_mul(FAT_ARCH_ENTRY_SIZE)
        .ok_or_else(|| Error::new(Overflow, "slice count overflows"))?;
    range(file, FAT_HEADER_SIZE, table_bytes, "slice list")?;
    let mut slices = Vec::new();
    for index in 0..count {
        let at = FAT_HEADER_SIZE + index * FAT_ARCH_ENTRY_SIZE;
        if u32_be(file, at, "slice cpu")? != CPU_TYPE_ARM {
            continue;
        }
        let subtype = ArmSubtype::from_raw(u32_be(file, at + 4, "slice subtype")?);
        let offset = u64::from(u32_be(file, at + 8, "slice offset")?);
        let size = u64::from(u32_be(file, at + 12, "slice size")?);
        slices.push((subtype, offset, size));
    }
    let alternatives: Vec<ArmSubtype> = slices.iter().map(|entry| entry.0).collect();
    for wanted in &choice.preference {
        if let Some(&(subtype, offset, size)) = slices.iter().find(|entry| entry.0 == *wanted) {
            range(file, offset, size, "chosen slice")?;
            if offset < FAT_HEADER_SIZE + table_bytes {
                return fail(Overlap, "chosen slice overlaps the universal header");
            }
            return Ok(ThinSlice {
                file_offset: offset,
                size,
                subtype,
                alternatives,
            });
        }
    }
    fail(
        NoMatchingSlice,
        format!("no wanted 32-bit ARM slice; file has {alternatives:?}"),
    )
}
