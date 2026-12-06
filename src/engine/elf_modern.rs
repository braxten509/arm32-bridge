//! Modern 32-bit ARM ELF support: GNU hash sizing, RELR/APS2 relocations, and ELF TLS.
//!
//! Used by `super::elf`, `super::elf_relocations`, `super::runtime::engines`, and
//! `crate::android::system_calls::libc_calls` (`__tls_get_addr`, `__aeabi_read_tp`, and
//! TLSDESC stubs). Uses `super::runtime`.
//!
//! Main parts, in order: ELF constants, `DecodedRelocation` and TLS registry types, public
//! symbol-count/relocation/TLS helpers, and private SLEB128/bounds-checking utilities.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use super::runtime::{self, mem};

pub const PT_TLS: u32 = 7;

pub const DT_HASH: u32 = 4;
pub const DT_RELA: u32 = 7;
pub const DT_RELASZ: u32 = 8;
pub const DT_PLTREL: u32 = 20;
pub const DT_RELRSZ: u32 = 35;
pub const DT_RELR: u32 = 36;
pub const DT_RELRENT: u32 = 37;
pub const DT_ANDROID_REL: u32 = 0x6000_000f;
pub const DT_ANDROID_RELSZ: u32 = 0x6000_0010;
pub const DT_ANDROID_RELA: u32 = 0x6000_0011;
pub const DT_ANDROID_RELASZ: u32 = 0x6000_0012;
pub const DT_ANDROID_RELR: u32 = 0x6fff_e000;
pub const DT_ANDROID_RELRSZ: u32 = 0x6fff_e001;
pub const DT_ANDROID_RELRENT: u32 = 0x6fff_e003;
pub const DT_GNU_HASH: u32 = 0x6fff_fef5;

pub const RELOC_ARM_NONE: u32 = 0;
pub const RELOC_ARM_ABS32: u32 = 2;
pub const RELOC_ARM_TLS_DESC: u32 = 13;
pub const RELOC_ARM_TLS_DTPMOD32: u32 = 17;
pub const RELOC_ARM_TLS_DTPOFF32: u32 = 18;
pub const RELOC_ARM_TLS_TPOFF32: u32 = 19;
pub const RELOC_ARM_COPY: u32 = 20;
pub const RELOC_ARM_GLOB_DAT: u32 = 21;
pub const RELOC_ARM_JUMP_SLOT: u32 = 22;
pub const RELOC_ARM_RELATIVE: u32 = 23;
pub const RELOC_ARM_IRELATIVE: u32 = 160;

/// Per-thread guest TLS block size (bionic header slots plus static `PT_TLS` data).
pub const TLS_BLOCK_SIZE: u32 = 0x1000;
/// Alignment of every thread's `tls_block` in guest memory.
pub const TLS_BLOCK_ALIGNMENT: u32 = 64;
/// First byte inside a thread's `tls_block` available for static `PT_TLS` templates.
pub const STATIC_TLS_START: u32 = 0x80;
/// Bridge-internal symbol name used as the resolver stub for `R_ARM_TLS_DESC` GOT entries.
pub const TLSDESC_STUB_NAME: &str = "__arm32_bridge_tlsdesc";

const ANDROID_PACKED_MAGIC: &[u8; 4] = b"APS2";
const GROUPED_BY_INFO: i64 = 1;
const GROUPED_BY_OFFSET_DELTA: i64 = 2;
const GROUPED_BY_ADDEND: i64 = 4;
const GROUP_HAS_ADDEND: i64 = 8;
const ALLOWED_GROUP_FLAGS: i64 = GROUPED_BY_INFO | GROUPED_BY_OFFSET_DELTA | GROUPED_BY_ADDEND | GROUP_HAS_ADDEND;
const MAX_PACKED_RELOCATIONS: usize = 1_000_000;
const GNU_HASH_HEADER_BYTES: u32 = 16;
const RELR_BITMAP_BITS: u32 = 31;
const WORD_BYTES: u32 = 4;
const SYMBOL_ENTRY_BYTES: u32 = 16;
const MIN_TLS_ALIGNMENT: u32 = 8;
const MAX_TLS_ALIGNMENT: u32 = 0x1000;

/// One relocation entry decoded from `DT_REL`, `DT_RELA`, or Android APS2 packed tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodedRelocation {
    pub offset: u32,
    pub info: u32,
    pub addend: Option<i32>,
}

struct TlsModule {
    initial_bytes: Vec<u8>,
    memory_size: u32,
    alignment: u32,
    static_offset: Option<u32>,
}

struct TlsDescriptor {
    module_id: u32,
    offset: u32,
}

struct TlsState {
    next_module_id: u32,
    next_static_offset: u32,
    modules: HashMap<u32, TlsModule>,
    descriptors: Vec<TlsDescriptor>,
    active_blocks: HashSet<u32>,
    dynamic_blocks: HashMap<(u32, u32), u32>,
    exports: HashMap<String, (u32, u32)>,
}

impl Default for TlsState {
    fn default() -> Self {
        Self {
            next_module_id: 1,
            next_static_offset: STATIC_TLS_START,
            modules: HashMap::new(),
            descriptors: Vec::new(),
            active_blocks: HashSet::new(),
            dynamic_blocks: HashMap::new(),
            exports: HashMap::new(),
        }
    }
}

/// Computes the dynamic symbol table count from `DT_HASH` or `DT_GNU_HASH`, bounded by `symbol_table`.
pub fn symbol_count_from_tags(
    base: u32,
    image_size: u32,
    symbol_table_offset: u32,
    tags: &[(u32, u32)],
) -> Result<u32, String> {
    if symbol_table_offset > image_size {
        return Err("DT_SYMTAB outside image".into());
    }
    let max_symbols = (image_size - symbol_table_offset) / SYMBOL_ENTRY_BYTES;
    let find_tag = |wanted: u32| {
        tags.iter()
            .find(|(entry_tag, _)| *entry_tag == wanted)
            .map(|(_, value)| *value)
    };
    let count = if let Some(hash_offset) = find_tag(DT_HASH) {
        let count_offset = hash_offset.checked_add(WORD_BYTES).ok_or("DT_HASH offset overflow")?;
        let count_address = checked_image_address(base, image_size, count_offset, WORD_BYTES)?;
        mem().read_u32(count_address)
    } else if let Some(gnu_offset) = find_tag(DT_GNU_HASH) {
        symbol_count_from_gnu_hash(base, image_size, gnu_offset, max_symbols)?
    } else {
        return Err("no DT_HASH or DT_GNU_HASH".into());
    };
    if count > max_symbols {
        return Err(format!("symbol count {count} exceeds image capacity {max_symbols}"));
    }
    Ok(count)
}

/// Applies 32-bit ELF `RELR` (`DT_RELR` or `DT_ANDROID_RELR`) relative relocations.
pub fn apply_relr(
    base: u32,
    image_size: u32,
    table_offset: u32,
    table_size: u32,
    entry_size: Option<u32>,
) -> Result<(), String> {
    if let Some(size) = entry_size.filter(|&size| size != WORD_BYTES) {
        return Err(format!("unsupported RELR entry size {size}"));
    }
    if table_size == 0 {
        return Ok(());
    }
    if !table_size.is_multiple_of(WORD_BYTES) {
        return Err(format!("misaligned RELR table size {table_size}"));
    }
    let table_address = checked_image_address(base, image_size, table_offset, table_size)?;
    let entry_count = table_size / WORD_BYTES;
    let guest_memory = mem();
    let mut where_offset: Option<u32> = None;

    for i in 0..entry_count {
        let entry = guest_memory.read_u32(table_address + i * WORD_BYTES);
        if entry & 1 == 0 {
            let place = checked_image_address(base, image_size, entry, WORD_BYTES)?;
            guest_memory.write_u32(place, guest_memory.read_u32(place).wrapping_add(base));
            where_offset = entry.checked_add(WORD_BYTES);
        } else {
            let mut bitmap = entry >> 1;
            let start = where_offset.ok_or("RELR bitmap without valid preceding address")?;
            for bit in 0..RELR_BITMAP_BITS {
                if bitmap & 1 != 0 {
                    let target_offset = start
                        .checked_add(bit * WORD_BYTES)
                        .ok_or("RELR target offset overflow")?;
                    let place = checked_image_address(base, image_size, target_offset, WORD_BYTES)?;
                    guest_memory.write_u32(place, guest_memory.read_u32(place).wrapping_add(base));
                }
                bitmap >>= 1;
            }
            where_offset = start.checked_add(RELR_BITMAP_BITS * WORD_BYTES);
        }
    }
    Ok(())
}

/// Decodes Android APS2 SLEB128-packed `DT_ANDROID_REL` / `DT_ANDROID_RELA` tables.
pub fn decode_android_relocations(bytes: &[u8], has_rela: bool) -> Result<Vec<DecodedRelocation>, String> {
    if bytes.len() < ANDROID_PACKED_MAGIC.len() || &bytes[..4] != ANDROID_PACKED_MAGIC {
        return Err("bad APS2 Android relocation header".into());
    }
    let mut cursor = 4usize;
    let total_count = read_sleb128(bytes, &mut cursor)?;
    if total_count < 0 || total_count as usize > MAX_PACKED_RELOCATIONS {
        return Err(format!("invalid Android relocation count {total_count}"));
    }
    let mut current_offset = read_sleb128(bytes, &mut cursor)?;
    let mut current_addend: i64 = 0;
    let mut remaining = total_count as usize;
    let mut entries = Vec::with_capacity(remaining.min(65_536));

    while remaining > 0 {
        let group_size = read_sleb128(bytes, &mut cursor)?;
        if group_size <= 0 || group_size as usize > remaining {
            return Err(format!("invalid Android relocation group size {group_size}"));
        }
        let group_flags = read_sleb128(bytes, &mut cursor)?;
        if group_flags & !ALLOWED_GROUP_FLAGS != 0 {
            return Err(format!("unsupported Android relocation group flags {group_flags:#x}"));
        }
        let grouped_by_info = group_flags & GROUPED_BY_INFO != 0;
        let grouped_by_offset = group_flags & GROUPED_BY_OFFSET_DELTA != 0;
        let grouped_by_addend = group_flags & GROUPED_BY_ADDEND != 0;
        let group_has_addend = group_flags & GROUP_HAS_ADDEND != 0;
        if group_has_addend && !has_rela {
            return Err("Android REL group unexpectedly carries addends".into());
        }

        let shared_delta = if grouped_by_offset {
            read_sleb128(bytes, &mut cursor)?
        } else {
            0
        };
        let shared_info = if grouped_by_info {
            sleb_to_u32(read_sleb128(bytes, &mut cursor)?, "relocation info")?
        } else {
            0
        };
        if grouped_by_addend && group_has_addend {
            current_addend = current_addend
                .checked_add(read_sleb128(bytes, &mut cursor)?)
                .ok_or("Android relocation addend overflow")?;
        } else if !group_has_addend {
            current_addend = 0;
        }

        for _ in 0..group_size {
            let delta = if grouped_by_offset {
                shared_delta
            } else {
                read_sleb128(bytes, &mut cursor)?
            };
            current_offset = current_offset
                .checked_add(delta)
                .ok_or("Android relocation offset overflow")?;
            let offset = sleb_to_u32(current_offset, "relocation offset")?;
            let info = if grouped_by_info {
                shared_info
            } else {
                sleb_to_u32(read_sleb128(bytes, &mut cursor)?, "relocation info")?
            };
            if group_has_addend && !grouped_by_addend {
                current_addend = current_addend
                    .checked_add(read_sleb128(bytes, &mut cursor)?)
                    .ok_or("Android relocation addend overflow")?;
            }
            let addend = if has_rela {
                Some(i32::try_from(current_addend).map_err(|_| "Android relocation addend out of range")?)
            } else {
                None
            };
            entries.push(DecodedRelocation { offset, info, addend });
        }
        remaining -= group_size as usize;
    }
    Ok(entries)
}

/// Validates and registers a library's `PT_TLS` template, returning its unique module ID.
pub fn register_tls_module(initial_bytes: Vec<u8>, memory_size: u32, alignment: u32) -> Result<u32, String> {
    if initial_bytes.len() as u64 > u64::from(memory_size) {
        return Err("PT_TLS file size exceeds memory size".into());
    }
    if alignment > MAX_TLS_ALIGNMENT || (alignment != 0 && !alignment.is_power_of_two()) {
        return Err(format!("invalid PT_TLS alignment {alignment:#x}"));
    }
    let effective_alignment = alignment.max(MIN_TLS_ALIGNMENT);
    let mut state = tls_state().lock().unwrap_or_else(|poison| poison.into_inner());
    let module_id = state.next_module_id;
    state.next_module_id += 1;
    let static_offset = if effective_alignment <= TLS_BLOCK_ALIGNMENT {
        let aligned = align_up(state.next_static_offset, effective_alignment);
        aligned
            .checked_add(memory_size)
            .filter(|&end| end <= TLS_BLOCK_SIZE)
            .map(|end| {
                state.next_static_offset = end;
                aligned
            })
    } else {
        None
    };
    if let Some(offset) = static_offset {
        let active_blocks: Vec<u32> = state.active_blocks.iter().copied().collect();
        for block in active_blocks {
            write_tls_template(block + offset, &initial_bytes, memory_size);
        }
    }
    state.modules.insert(
        module_id,
        TlsModule {
            initial_bytes,
            memory_size,
            alignment: effective_alignment,
            static_offset,
        },
    );
    Ok(module_id)
}

/// Removes a partially registered `PT_TLS` module if loading its library fails before completion.
pub fn rollback_tls_module(module_id: u32) {
    let mut state = tls_state().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(module) = state.modules.remove(&module_id) {
        if let Some(offset) = module.static_offset {
            if offset.saturating_add(module.memory_size) == state.next_static_offset {
                state.next_static_offset = offset;
            }
        }
    }
}

/// Records an exported `STT_TLS` symbol's `(module_id, tls_offset)` for cross-library TLS lookups.
pub fn register_tls_export(name: String, module_id: u32, offset: u32) {
    let mut state = tls_state().lock().unwrap_or_else(|poison| poison.into_inner());
    state.exports.entry(name).or_insert((module_id, offset));
}

/// Looks up a cross-library `STT_TLS` symbol's `(module_id, tls_offset)`.
pub fn lookup_tls_export(name: &str) -> Option<(u32, u32)> {
    let state = tls_state().lock().unwrap_or_else(|poison| poison.into_inner());
    state.exports.get(name).copied()
}

/// Returns the static `TPIDRURO`-relative offset assigned to `module_id`, if it fits in static TLS.
pub fn static_tls_offset(module_id: u32) -> Result<u32, String> {
    let state = tls_state().lock().unwrap_or_else(|poison| poison.into_inner());
    let module = state
        .modules
        .get(&module_id)
        .ok_or_else(|| format!("unknown TLS module {module_id}"))?;
    module
        .static_offset
        .ok_or_else(|| format!("static TLS space exhausted for module {module_id}"))
}

/// Allocates a descriptor entry for an `R_ARM_TLS_DESC` GOT slot and returns its ID.
pub fn register_tls_descriptor(module_id: u32, offset: u32) -> u32 {
    let mut state = tls_state().lock().unwrap_or_else(|poison| poison.into_inner());
    let descriptor_id = state.descriptors.len() as u32;
    state.descriptors.push(TlsDescriptor { module_id, offset });
    descriptor_id
}

/// Initializes static `PT_TLS` data in a newly adopted guest thread's `tls_block`.
pub fn initialize_thread_static_tls(tls_block: u32) {
    if tls_block == 0 {
        return;
    }
    let mut state = tls_state().lock().unwrap_or_else(|poison| poison.into_inner());
    state.active_blocks.insert(tls_block);
    for module in state.modules.values() {
        if let Some(offset) = module.static_offset {
            write_tls_template(tls_block + offset, &module.initial_bytes, module.memory_size);
        }
    }
}

/// Drops static-block tracking and frees dynamic TLS allocations when a guest thread finishes.
pub fn unregister_thread_tls(tls_block: u32, thread_handle: u32) {
    let blocks_to_free: Vec<u32> = {
        let mut state = tls_state().lock().unwrap_or_else(|poison| poison.into_inner());
        state.active_blocks.remove(&tls_block);
        let mut freed = Vec::new();
        state.dynamic_blocks.retain(|&(owner, _), &mut address| {
            if owner == thread_handle {
                freed.push(address);
                false
            } else {
                true
            }
        });
        freed
    };
    for address in blocks_to_free {
        runtime::heap().free(address);
    }
}

/// Resolves `__tls_get_addr({ module_id, offset })`, sharing static storage when assigned.
pub fn resolve_tls_address(thread_handle: u32, tls_block: u32, module_id: u32, offset: u32) -> u32 {
    if module_id == 0 {
        return 0;
    }
    let (template, memory_size, alignment) = {
        let state = tls_state().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(module) = state.modules.get(&module_id) else {
            return 0;
        };
        if let Some(static_offset) = module.static_offset {
            if tls_block != 0 {
                return tls_block.wrapping_add(static_offset).wrapping_add(offset);
            }
        }
        if let Some(&existing) = state.dynamic_blocks.get(&(thread_handle, module_id)) {
            return existing.wrapping_add(offset);
        }
        (module.initial_bytes.clone(), module.memory_size, module.alignment)
    };
    let allocation_size = memory_size.max(MIN_TLS_ALIGNMENT);
    let block = runtime::heap().memalign(alignment, allocation_size);
    if block == 0 {
        return 0;
    }
    write_tls_template(block, &template, memory_size);
    let mut state = tls_state().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(&existing) = state.dynamic_blocks.get(&(thread_handle, module_id)) {
        drop(state);
        runtime::heap().free(block);
        return existing.wrapping_add(offset);
    }
    state.dynamic_blocks.insert((thread_handle, module_id), block);
    block.wrapping_add(offset)
}

/// Resolves an `R_ARM_TLS_DESC` descriptor slot into a `TPIDRURO`-relative offset.
pub fn resolve_tls_descriptor(thread_handle: u32, tls_block: u32, thread_pointer: u32, descriptor_id: u32) -> u32 {
    let entry = {
        let state = tls_state().lock().unwrap_or_else(|poison| poison.into_inner());
        state
            .descriptors
            .get(descriptor_id as usize)
            .map(|descriptor| (descriptor.module_id, descriptor.offset))
    };
    let Some((module_id, offset)) = entry else {
        return 0;
    };
    if module_id == 0 {
        return 0u32.wrapping_sub(thread_pointer);
    }
    let target = resolve_tls_address(thread_handle, tls_block, module_id, offset);
    target.wrapping_sub(thread_pointer)
}

/// Checks that `[offset, offset + length)` lies inside `[0, image_size)` and returns `base + offset`.
pub(super) fn checked_image_address(base: u32, image_size: u32, offset: u32, length: u32) -> Result<u32, String> {
    let end = offset
        .checked_add(length)
        .ok_or_else(|| format!("ELF table offset overflow at {offset:#x}"))?;
    if end > image_size {
        return Err(format!(
            "ELF table {offset:#x}+{length:#x} outside image ({image_size:#x})"
        ));
    }
    base.checked_add(offset)
        .ok_or_else(|| format!("ELF address overflow at {base:#x}+{offset:#x}"))
}

fn tls_state() -> &'static Mutex<TlsState> {
    static STATE: OnceLock<Mutex<TlsState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(TlsState::default()))
}

fn symbol_count_from_gnu_hash(base: u32, image_size: u32, gnu_offset: u32, max_symbols: u32) -> Result<u32, String> {
    let header_address = checked_image_address(base, image_size, gnu_offset, GNU_HASH_HEADER_BYTES)?;
    let guest_memory = mem();
    let bucket_count = guest_memory.read_u32(header_address);
    let symbol_offset = guest_memory.read_u32(header_address + 4);
    let bloom_size = guest_memory.read_u32(header_address + 8);
    if symbol_offset > max_symbols {
        return Err("GNU_HASH symoffset exceeds symbol table".into());
    }
    let bloom_bytes = bloom_size.checked_mul(WORD_BYTES).ok_or("GNU_HASH bloom overflow")?;
    let buckets_offset = gnu_offset
        .checked_add(GNU_HASH_HEADER_BYTES)
        .and_then(|value| value.checked_add(bloom_bytes))
        .ok_or("GNU_HASH buckets overflow")?;
    let buckets_bytes = bucket_count
        .checked_mul(WORD_BYTES)
        .ok_or("GNU_HASH bucket size overflow")?;
    let buckets_address = checked_image_address(base, image_size, buckets_offset, buckets_bytes)?;

    let mut highest_symbol = 0u32;
    for i in 0..bucket_count {
        let bucket = guest_memory.read_u32(buckets_address + i * WORD_BYTES);
        if bucket != 0 && bucket < symbol_offset {
            return Err(format!("GNU_HASH bucket {bucket} below symoffset {symbol_offset}"));
        }
        highest_symbol = highest_symbol.max(bucket);
    }
    if highest_symbol == 0 {
        return Ok(symbol_offset);
    }

    let chains_offset = buckets_offset
        .checked_add(buckets_bytes)
        .ok_or("GNU_HASH chains overflow")?;
    let mut current_symbol = highest_symbol;
    loop {
        if current_symbol >= max_symbols {
            return Err("GNU_HASH chain extends past symbol table".into());
        }
        let chain_index = current_symbol - symbol_offset;
        let entry_offset = chain_index
            .checked_mul(WORD_BYTES)
            .and_then(|bytes| chains_offset.checked_add(bytes))
            .ok_or("GNU_HASH chain offset overflow")?;
        let entry_address = checked_image_address(base, image_size, entry_offset, WORD_BYTES)?;
        let chain_word = guest_memory.read_u32(entry_address);
        current_symbol = current_symbol.checked_add(1).ok_or("GNU_HASH symbol count overflow")?;
        if chain_word & 1 != 0 {
            return Ok(current_symbol);
        }
    }
}

fn read_sleb128(bytes: &[u8], cursor: &mut usize) -> Result<i64, String> {
    let mut result: i64 = 0;
    let mut shift: u32 = 0;
    loop {
        let byte = *bytes
            .get(*cursor)
            .ok_or("truncated SLEB128 in Android relocation table")?;
        *cursor += 1;
        if shift == 63 {
            // The 10th byte of a signed 64-bit SLEB128 may only carry bit 0 and its sign extension.
            if byte != 0x00 && byte != 0x7f {
                return Err("overflowing SLEB128 in Android relocation table".into());
            }
            if byte == 0x7f {
                result |= 1i64 << 63;
            }
            return Ok(result);
        }
        let chunk = i64::from(byte & 0x7f);
        result |= chunk.wrapping_shl(shift);
        shift += 7;
        if byte & 0x80 == 0 {
            if shift < 64 && (byte & 0x40) != 0 {
                result |= !0i64 << shift;
            }
            return Ok(result);
        }
    }
}

fn sleb_to_u32(value: i64, label: &str) -> Result<u32, String> {
    u32::try_from(value).map_err(|_| format!("Android {label} {value} out of 32-bit range"))
}

fn write_tls_template(destination: u32, initial_bytes: &[u8], memory_size: u32) {
    let guest_memory = mem();
    let copy_length = initial_bytes.len().min(memory_size as usize);
    if copy_length > 0 {
        guest_memory.write_bytes(destination, &initial_bytes[..copy_length]);
    }
    let zero_length = (memory_size as usize).saturating_sub(copy_length);
    if zero_length > 0 {
        unsafe { std::ptr::write_bytes(guest_memory.host(destination + copy_length as u32), 0, zero_length) };
    }
}

fn align_up(value: u32, alignment: u32) -> u32 {
    let mask = alignment - 1;
    value.saturating_add(mask) & !mask
}

#[cfg(test)]
#[path = "elf_modern_tests.rs"]
mod tests;
