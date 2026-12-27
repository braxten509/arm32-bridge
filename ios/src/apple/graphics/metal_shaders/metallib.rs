//! Apple `.metallib` binary container (`MTLB`) parser and Darwin bitcode wrapper unwrapper.
//!
//! Used by `compile_metallib` in `metal_shaders/mod.rs` to extract every shader function's name,
//! stage, version tags, and LLVM AIR bitcode slice from an Apple Metal library archive. Uses only
//! standard library slices and `ShaderStage` from the parent module.
//!
//! Main parts, in order: `MTLB` header and bitcode wrapper constants, parsed container types,
//! `parse_metallib` and `unwrap_bitcode`, and private header and tag-length-value decoders.

use super::ShaderStage;

const METALLIB_MAGIC: [u8; 4] = *b"MTLB";
const METALLIB_HEADER_SIZE: usize = 88;
const BITCODE_RAW_MAGIC: [u8; 4] = [b'B', b'C', 0xC0, 0xDE];
const BITCODE_WRAPPER_MAGIC: u32 = 0x0B17_C0DE;
const BITCODE_WRAPPER_HEADER_SIZE: usize = 20;
const TAG_END_TABLE: [u8; 4] = *b"ENDT";
const TAG_NAME: [u8; 4] = *b"NAME";
const TAG_TYPE: [u8; 4] = *b"TYPE";
const TAG_METADATA_SIZE: [u8; 4] = *b"MDSZ";
const TAG_OFFSETS: [u8; 4] = *b"OFFT";

const STAGE_VERTEX: u8 = 0;
const STAGE_FRAGMENT: u8 = 1;
const STAGE_KERNEL: u8 = 2;

/// Parsed header fields from the first 88 bytes of an Apple `.metallib` container.
#[derive(Clone, Copy, Debug)]
struct MetallibHeader {
    file_size: u64,
    function_list_offset: u64,
    function_list_size: u64,
    bitcode_section_offset: u64,
    bitcode_section_size: u64,
}

/// One shader entry extracted from the `.metallib` function list.
#[derive(Clone, Debug)]
pub(crate) struct MetallibFunction<'a> {
    pub(crate) name: String,
    pub(crate) stage: ShaderStage,
    pub(crate) bitcode: &'a [u8],
}

/// Parsed `.metallib` archive containing all extracted shader entries.
#[derive(Clone, Debug)]
pub(crate) struct MetallibArchive<'a> {
    pub(crate) functions: Vec<MetallibFunction<'a>>,
}

/// Parses an Apple `.metallib` container and slices out every function's bitcode blob.
pub(crate) fn parse_metallib(bytes: &[u8]) -> Result<MetallibArchive<'_>, String> {
    let header = parse_header(bytes)?;
    let list_start = to_usize(header.function_list_offset, "function list offset")?;
    let list_size = to_usize(header.function_list_size, "function list size")?;
    let bitcode_base = to_usize(header.bitcode_section_offset, "bitcode section offset")?;
    let bitcode_section_size = to_usize(header.bitcode_section_size, "bitcode section size")?;

    if header.file_size > bytes.len() as u64 {
        return Err(format!(
            "metallib truncated: header declares {} bytes but input has {}",
            header.file_size,
            bytes.len()
        ));
    }
    let bitcode_section_end = checked_end(bitcode_base, bitcode_section_size, bytes.len(), "bitcode section")?;
    let bitcode_section = &bytes[bitcode_base..bitcode_section_end];

    // The list opens with its entry count, which the header's list size leaves out.
    let count_end = checked_end(list_start, 4, bytes.len(), "function count")?;
    let count = read_u32_le(bytes, list_start)?;
    let list_end = checked_end(count_end, list_size, usize::MAX, "function list")?.min(bytes.len());

    let mut functions = Vec::new();
    let mut cursor = count_end;
    for _ in 0..count {
        // Each entry opens with its own size, counting the size field itself.
        let group_size = read_u32_le(bytes, cursor)? as usize;
        if group_size < 4 {
            return Err("metallib function entry has invalid group size".to_string());
        }
        let entry_end = checked_end(cursor, group_size, list_end, "function entry")?;
        if let Some(function) = parse_function_entry(bytes, cursor + 4, entry_end, bitcode_section)? {
            functions.push(function);
        }
        cursor = entry_end;
    }

    Ok(MetallibArchive { functions })
}

/// Unwraps a Darwin LLVM bitcode wrapper (`0x0B17C0DE`) or returns raw `BC\xC0\xDE` bitcode directly.
pub(crate) fn unwrap_bitcode(bytes: &[u8]) -> Result<&[u8], String> {
    if bytes.len() < 4 {
        return Err("bitcode blob is shorter than 4 bytes".to_string());
    }
    if bytes[..4] == BITCODE_RAW_MAGIC {
        return Ok(bytes);
    }
    let wrapper_magic = read_u32_le(bytes, 0)?;
    if wrapper_magic == BITCODE_WRAPPER_MAGIC {
        if bytes.len() < BITCODE_WRAPPER_HEADER_SIZE {
            return Err("Darwin bitcode wrapper header is truncated".to_string());
        }
        let offset = read_u32_le(bytes, 8)? as usize;
        let size = read_u32_le(bytes, 12)? as usize;
        let end = checked_end(offset, size, bytes.len(), "Darwin bitcode wrapper payload")?;
        let inner = &bytes[offset..end];
        if inner.len() < 4 || inner[..4] != BITCODE_RAW_MAGIC {
            return Err("Darwin bitcode wrapper payload does not start with BC\\xC0\\xDE".to_string());
        }
        return Ok(inner);
    }
    Err(format!(
        "unrecognized bitcode magic: {:02x} {:02x} {:02x} {:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3]
    ))
}

fn parse_header(bytes: &[u8]) -> Result<MetallibHeader, String> {
    if bytes.len() < METALLIB_HEADER_SIZE {
        return Err(format!(
            "metallib input too small: expected at least {} bytes, got {}",
            METALLIB_HEADER_SIZE,
            bytes.len()
        ));
    }
    if bytes[0..4] != METALLIB_MAGIC {
        return Err("invalid metallib magic (expected MTLB)".to_string());
    }
    let file_size = read_u64_le(bytes, 16)?;
    let function_list_offset = read_u64_le(bytes, 24)?;
    let function_list_size = read_u64_le(bytes, 32)?;
    let _public_metadata_offset = read_u64_le(bytes, 40)?;
    let _public_metadata_size = read_u64_le(bytes, 48)?;
    let _private_metadata_offset = read_u64_le(bytes, 56)?;
    let _private_metadata_size = read_u64_le(bytes, 64)?;
    let bitcode_section_offset = read_u64_le(bytes, 72)?;
    let bitcode_section_size = read_u64_le(bytes, 80)?;

    Ok(MetallibHeader {
        file_size,
        function_list_offset,
        function_list_size,
        bitcode_section_offset,
        bitcode_section_size,
    })
}

fn parse_function_entry<'a>(
    bytes: &'a [u8],
    start: usize,
    limit: usize,
    bitcode_section: &'a [u8],
) -> Result<Option<MetallibFunction<'a>>, String> {
    let mut cursor = start;
    let mut name: Option<String> = None;
    let mut stage: Option<ShaderStage> = None;
    let mut bitcode_offset: Option<u64> = None;
    let mut bitcode_size: Option<u64> = None;

    while cursor + 4 <= limit {
        let tag: [u8; 4] = [bytes[cursor], bytes[cursor + 1], bytes[cursor + 2], bytes[cursor + 3]];
        cursor += 4;
        if tag == TAG_END_TABLE {
            break;
        }
        if cursor + 2 > limit {
            return Err("metallib tag length truncated".to_string());
        }
        let payload_length = read_u16_le(bytes, cursor)? as usize;
        cursor += 2;
        let payload_end = checked_end(cursor, payload_length, limit, "metallib tag payload")?;
        let payload = &bytes[cursor..payload_end];
        cursor = payload_end;

        if tag == TAG_NAME {
            let trimmed = match payload.iter().position(|&byte| byte == 0) {
                Some(null_index) => &payload[..null_index],
                None => payload,
            };
            let decoded =
                std::str::from_utf8(trimmed).map_err(|_| "metallib function NAME is not valid UTF-8".to_string())?;
            name = Some(decoded.to_string());
        } else if tag == TAG_TYPE {
            if payload.is_empty() {
                return Err("metallib TYPE tag is empty".to_string());
            }
            stage = match payload[0] {
                STAGE_VERTEX => Some(ShaderStage::Vertex),
                STAGE_FRAGMENT => Some(ShaderStage::Fragment),
                STAGE_KERNEL => Some(ShaderStage::Compute),
                // Visible, stitched and ray-tracing functions are not pipeline entry points.
                _ => return Ok(None),
            };
        } else if tag == TAG_METADATA_SIZE {
            if payload.len() < 8 {
                return Err("metallib MDSZ tag shorter than 8 bytes".to_string());
            }
            bitcode_size = Some(read_u64_le(payload, 0)?);
        } else if tag == TAG_OFFSETS {
            if payload.len() < 24 {
                return Err("metallib OFFT tag shorter than 24 bytes".to_string());
            }
            let _public_offset = read_u64_le(payload, 0)?;
            let _private_offset = read_u64_le(payload, 8)?;
            bitcode_offset = Some(read_u64_le(payload, 16)?);
        }
        // Other tags (hash, version, source offsets, reflection) are not needed.
    }

    let Some(function_name) = name else {
        return Ok(None);
    };
    let function_stage = stage.ok_or_else(|| format!("metallib entry '{function_name}' missing TYPE tag"))?;
    let relative_offset = to_usize(
        bitcode_offset.ok_or_else(|| format!("metallib entry '{function_name}' missing OFFT tag"))?,
        "bitcode offset",
    )?;
    let length = match bitcode_size {
        Some(size) => to_usize(size, "bitcode size")?,
        None => wrapped_length(bitcode_section.get(relative_offset..).unwrap_or_default())
            .ok_or_else(|| format!("metallib entry '{function_name}' missing MDSZ tag"))?,
    };
    let slice_end = checked_end(relative_offset, length, bitcode_section.len(), "function bitcode slice")?;
    let bitcode = &bitcode_section[relative_offset..slice_end];

    Ok(Some(MetallibFunction {
        name: function_name,
        stage: function_stage,
        bitcode,
    }))
}

/// Libraries made by older tools leave the size out; the bitcode's own wrapper header has it.
fn wrapped_length(bytes: &[u8]) -> Option<usize> {
    if read_u32_le(bytes, 0).ok()? != BITCODE_WRAPPER_MAGIC {
        return None;
    }
    let (offset, size) = (read_u32_le(bytes, 8).ok()?, read_u32_le(bytes, 12).ok()?);
    (offset as usize).checked_add(size as usize)
}

fn to_usize(value: u64, label: &str) -> Result<usize, String> {
    usize::try_from(value).map_err(|_| format!("metallib {label} overflows usize"))
}

fn checked_end(start: usize, length: usize, limit: usize, label: &str) -> Result<usize, String> {
    let end = start
        .checked_add(length)
        .ok_or_else(|| format!("metallib {label} range overflows"))?;
    if end > limit {
        return Err(format!("metallib {label} range {start}..{end} exceeds limit {limit}"));
    }
    Ok(end)
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| "unexpected end of metallib while reading u16".to_string())?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| "unexpected end of metallib while reading u32".to_string())?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_u64_le(bytes: &[u8], offset: usize) -> Result<u64, String> {
    let slice = bytes
        .get(offset..offset + 8)
        .ok_or_else(|| "unexpected end of metallib while reading u64".to_string())?;
    Ok(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}
