//! Bounds-checked LLVM Bitstream container reader for Apple AIR bitcode blobs.
//!
//! Used by `bitcode.rs` to turn raw `BC\xC0\xDE` bitstreams into a structured tree of blocks and
//! records with full `BLOCKINFO` and per-block abbreviation support. Uses only `std::collections`.
//!
//! Main parts, in order: bitstream record and abbreviation constants, parsed `BitstreamBlock` and
//! `BitstreamRecord` types, `parse_bitstream`, the `BitCursor` bit reader, and block/abbreviation
//! decoding helpers.

use std::collections::HashMap;

const BITCODE_MAGIC: [u8; 4] = [b'B', b'C', 0xC0, 0xDE];
const INITIAL_ABBREV_WIDTH: u32 = 2;

const ABBREV_END_BLOCK: u64 = 0;
const ABBREV_ENTER_SUBBLOCK: u64 = 1;
const ABBREV_DEFINE_ABBREV: u64 = 2;
const ABBREV_UNABBREV_RECORD: u64 = 3;
const FIRST_APPLICATION_ABBREV: u64 = 4;

const BLOCKINFO_BLOCK_ID: u32 = 0;
const BLOCKINFO_CODE_SETBID: u64 = 1;

const ENCODING_FIXED: u64 = 1;
const ENCODING_VBR: u64 = 2;
const ENCODING_ARRAY: u64 = 3;
const ENCODING_CHAR6: u64 = 4;
const ENCODING_BLOB: u64 = 5;

const MAX_BLOCK_DEPTH: usize = 32;
const MAX_ABBREV_OPERANDS: usize = 256;
const MAX_ARRAY_ELEMENTS: usize = 1_048_576;
const OPERAND_ALLOWANCE: usize = 4096;

/// One decoded bitstream record with its code, scalar operands, and optional trailing byte blob.
#[derive(Clone, Debug)]
pub(crate) struct BitstreamRecord {
    pub(crate) code: u64,
    pub(crate) operands: Vec<u64>,
    pub(crate) blob: Option<Vec<u8>>,
}

/// One decoded bitstream block holding its child records and nested subblocks.
#[derive(Clone, Debug)]
pub(crate) struct BitstreamBlock {
    pub(crate) block_id: u32,
    pub(crate) records: Vec<BitstreamRecord>,
    pub(crate) subblocks: Vec<BitstreamBlock>,
}

#[derive(Clone, Debug)]
enum AbbrevOperand {
    Literal(u64),
    Fixed(u32),
    Vbr(u32),
    Array(Box<AbbrevOperand>),
    Char6,
    Blob,
}

#[derive(Clone, Debug)]
struct Abbreviation {
    operands: Vec<AbbrevOperand>,
}

pub(crate) struct BitCursor<'a> {
    bytes: &'a [u8],
    bit_offset: usize,
    /// How many more record operands may be decoded, so tiny input cannot fill memory.
    operand_budget: usize,
}

impl<'a> BitCursor<'a> {
    pub(crate) fn new(bytes: &'a [u8], start_byte: usize) -> Self {
        Self {
            bytes,
            bit_offset: start_byte * 8,
            operand_budget: bytes.len().saturating_mul(8) + OPERAND_ALLOWANCE,
        }
    }

    fn total_bits(&self) -> usize {
        self.bytes.len() * 8
    }

    fn remaining_bits(&self) -> usize {
        self.total_bits().saturating_sub(self.bit_offset)
    }

    fn read_bits(&mut self, width: u32) -> Result<u64, String> {
        if width == 0 {
            return Ok(0);
        }
        if width > 64 {
            return Err(format!("bitstream read width {width} exceeds 64 bits"));
        }
        let width_usize = width as usize;
        if self
            .bit_offset
            .checked_add(width_usize)
            .is_none_or(|end| end > self.total_bits())
        {
            return Err("unexpected end of LLVM bitstream".to_string());
        }
        let mut result: u64 = 0;
        let mut collected: u32 = 0;
        while collected < width {
            let byte_index = self.bit_offset / 8;
            let bit_in_byte = (self.bit_offset % 8) as u32;
            let available = 8 - bit_in_byte;
            let take = (width - collected).min(available);
            let mask = if take == 8 { 0xFF } else { (1u8 << take) - 1 };
            let chunk = (self.bytes[byte_index] >> bit_in_byte) & mask;
            result |= u64::from(chunk) << collected;
            self.bit_offset += take as usize;
            collected += take;
        }
        Ok(result)
    }

    pub(crate) fn read_vbr(&mut self, width: u32) -> Result<u64, String> {
        if !(2..=32).contains(&width) {
            return Err(format!("invalid VBR width {width}"));
        }
        let value_bits = width - 1;
        let continue_mask = 1u64 << value_bits;
        let data_mask = continue_mask - 1;
        let mut result: u64 = 0;
        let mut shift: u32 = 0;
        loop {
            let piece = self.read_bits(width)?;
            if shift < 64 {
                result |= (piece & data_mask).wrapping_shl(shift);
            }
            if (piece & continue_mask) == 0 {
                return Ok(result);
            }
            shift = shift.saturating_add(value_bits);
            if shift > 70 {
                return Err("LLVM bitstream VBR exceeds 64-bit integer width".to_string());
            }
        }
    }

    fn spend(&mut self, operands: usize) -> Result<(), String> {
        self.operand_budget = self
            .operand_budget
            .checked_sub(operands)
            .ok_or_else(|| "LLVM bitstream expands to too many operands".to_string())?;
        Ok(())
    }

    fn align_32(&mut self) -> Result<(), String> {
        let remainder = self.bit_offset % 32;
        if remainder != 0 {
            let padding = 32 - remainder;
            if self
                .bit_offset
                .checked_add(padding)
                .is_none_or(|end| end > self.total_bits())
            {
                return Err("unexpected end of LLVM bitstream during 32-bit alignment".to_string());
            }
            self.bit_offset += padding;
        }
        Ok(())
    }

    fn read_aligned_bytes(&mut self, length: usize) -> Result<Vec<u8>, String> {
        self.align_32()?;
        let start = self.bit_offset / 8;
        let end = start
            .checked_add(length)
            .ok_or_else(|| "LLVM bitstream blob length overflow".to_string())?;
        if end > self.bytes.len() {
            return Err("LLVM bitstream blob extends past end of input".to_string());
        }
        let data = self.bytes[start..end].to_vec();
        self.bit_offset = end * 8;
        self.align_32()?;
        Ok(data)
    }
}

/// Parses a raw LLVM `BC\xC0\xDE` bitstream into its top-level blocks.
pub(crate) fn parse_bitstream(bytes: &[u8]) -> Result<Vec<BitstreamBlock>, String> {
    if bytes.len() < 4 || bytes[..4] != BITCODE_MAGIC {
        return Err("LLVM bitstream missing BC\\xC0\\xDE magic".to_string());
    }
    let mut cursor = BitCursor::new(bytes, 4);
    let mut block_info: HashMap<u32, Vec<Abbreviation>> = HashMap::new();
    let mut top_blocks = Vec::new();

    while cursor.remaining_bits() >= INITIAL_ABBREV_WIDTH as usize {
        let abbrev_id = cursor.read_bits(INITIAL_ABBREV_WIDTH)?;
        if abbrev_id == ABBREV_ENTER_SUBBLOCK {
            let block = parse_subblock(&mut cursor, &mut block_info, 0)?;
            if block.block_id != BLOCKINFO_BLOCK_ID {
                top_blocks.push(block);
            }
        } else if abbrev_id == ABBREV_END_BLOCK {
            cursor.align_32()?;
            break;
        } else {
            return Err(format!("unexpected top-level bitstream abbrev id {abbrev_id}"));
        }
    }

    Ok(top_blocks)
}

fn parse_subblock(
    cursor: &mut BitCursor<'_>,
    block_info: &mut HashMap<u32, Vec<Abbreviation>>,
    depth: usize,
) -> Result<BitstreamBlock, String> {
    if depth >= MAX_BLOCK_DEPTH {
        return Err("LLVM bitstream nesting exceeds maximum depth".to_string());
    }
    let block_id = cursor.read_vbr(8)? as u32;
    let new_abbrev_width = cursor.read_vbr(4)? as u32;
    if !(2..=32).contains(&new_abbrev_width) {
        return Err(format!("invalid block abbreviation width {new_abbrev_width}"));
    }
    cursor.align_32()?;
    let block_words = cursor.read_bits(32)? as usize;
    let expected_end = cursor
        .bit_offset
        .checked_add(block_words.saturating_mul(32))
        .ok_or_else(|| "LLVM bitstream block size overflow".to_string())?;
    if expected_end > cursor.total_bits() {
        return Err("LLVM bitstream block extends past end of input".to_string());
    }

    let mut abbreviations = block_info.get(&block_id).cloned().unwrap_or_default();
    let mut records = Vec::new();
    let mut subblocks = Vec::new();
    let mut current_info_block: Option<u32> = None;

    while cursor.bit_offset < expected_end {
        let abbrev_id = cursor.read_bits(new_abbrev_width)?;
        match abbrev_id {
            ABBREV_END_BLOCK => {
                cursor.align_32()?;
                break;
            }
            ABBREV_ENTER_SUBBLOCK => {
                let child = parse_subblock(cursor, block_info, depth + 1)?;
                if child.block_id != BLOCKINFO_BLOCK_ID {
                    subblocks.push(child);
                }
            }
            ABBREV_DEFINE_ABBREV => {
                let abbrev = read_abbreviation(cursor)?;
                if block_id == BLOCKINFO_BLOCK_ID {
                    if let Some(target_block) = current_info_block {
                        block_info.entry(target_block).or_default().push(abbrev);
                    }
                } else {
                    abbreviations.push(abbrev);
                }
            }
            ABBREV_UNABBREV_RECORD => {
                let code = cursor.read_vbr(6)?;
                let operand_count = cursor.read_vbr(6)? as usize;
                if operand_count > MAX_ARRAY_ELEMENTS {
                    return Err("unabbreviated record operand count exceeds limit".to_string());
                }
                cursor.spend(operand_count)?;
                let mut operands = Vec::with_capacity(operand_count);
                for _ in 0..operand_count {
                    operands.push(cursor.read_vbr(6)?);
                }
                if block_id == BLOCKINFO_BLOCK_ID && code == BLOCKINFO_CODE_SETBID && !operands.is_empty() {
                    current_info_block = Some(operands[0] as u32);
                } else if block_id != BLOCKINFO_BLOCK_ID {
                    records.push(BitstreamRecord {
                        code,
                        operands,
                        blob: None,
                    });
                }
            }
            other => {
                let index = (other - FIRST_APPLICATION_ABBREV) as usize;
                let abbrev = abbreviations
                    .get(index)
                    .ok_or_else(|| format!("undefined abbreviation id {other} in block {block_id}"))?;
                let record = decode_abbreviated_record(cursor, abbrev)?;
                if block_id == BLOCKINFO_BLOCK_ID && record.code == BLOCKINFO_CODE_SETBID && !record.operands.is_empty()
                {
                    current_info_block = Some(record.operands[0] as u32);
                } else if block_id != BLOCKINFO_BLOCK_ID {
                    records.push(record);
                }
            }
        }
    }

    if cursor.bit_offset < expected_end {
        cursor.bit_offset = expected_end;
    }

    Ok(BitstreamBlock {
        block_id,
        records,
        subblocks,
    })
}

fn read_abbreviation(cursor: &mut BitCursor<'_>) -> Result<Abbreviation, String> {
    let count = cursor.read_vbr(5)? as usize;
    if count == 0 || count > MAX_ABBREV_OPERANDS {
        return Err(format!("invalid abbreviation operand count {count}"));
    }
    let mut operands = Vec::with_capacity(count);
    let mut index = 0;
    while index < count {
        let operand = read_abbrev_operand(cursor, &mut index, count)?;
        operands.push(operand);
    }
    Ok(Abbreviation { operands })
}

fn read_abbrev_operand(cursor: &mut BitCursor<'_>, index: &mut usize, count: usize) -> Result<AbbrevOperand, String> {
    *index += 1;
    let is_literal = cursor.read_bits(1)?;
    if is_literal == 1 {
        return Ok(AbbrevOperand::Literal(cursor.read_vbr(8)?));
    }
    let encoding = cursor.read_bits(3)?;
    match encoding {
        ENCODING_FIXED | ENCODING_VBR => Ok(match cursor.read_vbr(5)? as u32 {
            0 => AbbrevOperand::Literal(0),
            width if encoding == ENCODING_FIXED => AbbrevOperand::Fixed(width),
            width => AbbrevOperand::Vbr(width),
        }),
        ENCODING_ARRAY => {
            if *index >= count {
                return Err("array abbreviation operand missing element encoding".to_string());
            }
            let element = read_abbrev_operand(cursor, index, count)?;
            Ok(AbbrevOperand::Array(Box::new(element)))
        }
        ENCODING_CHAR6 => Ok(AbbrevOperand::Char6),
        ENCODING_BLOB => Ok(AbbrevOperand::Blob),
        other => Err(format!("unknown abbreviation operand encoding {other}")),
    }
}

fn decode_abbreviated_record(cursor: &mut BitCursor<'_>, abbrev: &Abbreviation) -> Result<BitstreamRecord, String> {
    let mut values = Vec::with_capacity(abbrev.operands.len());
    let mut blob = None;

    for operand in &abbrev.operands {
        match operand {
            AbbrevOperand::Literal(literal) => values.push(*literal),
            AbbrevOperand::Fixed(width) => values.push(cursor.read_bits(*width)?),
            AbbrevOperand::Vbr(width) => values.push(cursor.read_vbr(*width)?),
            AbbrevOperand::Char6 => values.push(u64::from(decode_char6(cursor.read_bits(6)? as u8)?)),
            AbbrevOperand::Array(element_encoding) => {
                let count = cursor.read_vbr(6)? as usize;
                if count > MAX_ARRAY_ELEMENTS {
                    return Err("abbreviated array operand exceeds element limit".to_string());
                }
                cursor.spend(count)?;
                for _ in 0..count {
                    values.push(read_scalar_operand(cursor, element_encoding)?);
                }
            }
            AbbrevOperand::Blob => {
                let length = cursor.read_vbr(6)? as usize;
                if length > MAX_ARRAY_ELEMENTS * 4 {
                    return Err("abbreviated blob operand exceeds size limit".to_string());
                }
                blob = Some(cursor.read_aligned_bytes(length)?);
            }
        }
    }

    if values.is_empty() {
        return Err("abbreviated record produced no record code".to_string());
    }
    let code = values[0];
    let operands = values[1..].to_vec();
    Ok(BitstreamRecord { code, operands, blob })
}

fn read_scalar_operand(cursor: &mut BitCursor<'_>, operand: &AbbrevOperand) -> Result<u64, String> {
    match operand {
        AbbrevOperand::Literal(literal) => Ok(*literal),
        AbbrevOperand::Fixed(width) => cursor.read_bits(*width),
        AbbrevOperand::Vbr(width) => cursor.read_vbr(*width),
        AbbrevOperand::Char6 => Ok(u64::from(decode_char6(cursor.read_bits(6)? as u8)?)),
        AbbrevOperand::Array(_) | AbbrevOperand::Blob => {
            Err("nested array or blob operand inside array abbreviation".to_string())
        }
    }
}

fn decode_char6(code: u8) -> Result<u8, String> {
    match code {
        0..=25 => Ok(b'a' + code),
        26..=51 => Ok(b'A' + (code - 26)),
        52..=61 => Ok(b'0' + (code - 52)),
        62 => Ok(b'.'),
        63 => Ok(b'_'),
        other => Err(format!("invalid char6 value {other}")),
    }
}
