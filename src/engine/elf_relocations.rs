//! Relocation application and IFUNC resolution for 32-bit ARM ELF libraries.
//!
//! Used by `super::elf` during library loading and start-up. Uses `super::elf` (`Library`,
//! `resolve_symbol`), `super::elf_modern`, and `super::runtime` (`call_guest`, `mem`, `shared`,
//! `stub_for`).
//!
//! Main parts, in order: table entry points (`apply_relocation_table`,
//! `apply_android_packed_relocations`, `run_irelative_fixups`) and per-entry ARM relocation
//! dispatch (`apply_one_relocation`, `resolve_tls_symbol`).

use super::elf::{resolve_symbol, Library, STT_FUNC};
use super::elf_modern::{
    self, checked_image_address, DecodedRelocation, RELOC_ARM_ABS32, RELOC_ARM_COPY, RELOC_ARM_GLOB_DAT,
    RELOC_ARM_IRELATIVE, RELOC_ARM_JUMP_SLOT, RELOC_ARM_NONE, RELOC_ARM_RELATIVE, RELOC_ARM_TLS_DESC,
    RELOC_ARM_TLS_DTPMOD32, RELOC_ARM_TLS_DTPOFF32, RELOC_ARM_TLS_TPOFF32, TLSDESC_STUB_NAME,
};
use super::runtime::{call_guest, mem, shared, stub_for, Uc};

const WORD_BYTES: u32 = 4;
const TLSDESC_BYTES: u32 = 8;

/// Applies a standard `DT_REL`, `DT_RELA`, or `DT_JMPREL` table in guest memory.
pub(super) fn apply_relocation_table(
    uc: &mut Uc,
    library: &mut Library,
    table: Option<u32>,
    table_size: Option<u32>,
    has_rela: bool,
) -> Result<(), String> {
    let (Some(table), Some(table_size)) = (table, table_size) else {
        return Ok(());
    };
    let stride = if has_rela { 12 } else { 8 };
    if !table_size.is_multiple_of(stride) {
        return Err(format!(
            "misaligned relocation table size {table_size} in {}",
            library.name
        ));
    }
    let table_address = checked_image_address(library.base, library.size, table, table_size)?;
    let guest_memory = mem();
    for i in 0..table_size / stride {
        let entry = table_address + i * stride;
        let offset = guest_memory.read_u32(entry);
        let info = guest_memory.read_u32(entry + 4);
        let addend = has_rela.then(|| guest_memory.read_u32(entry + 8) as i32);
        apply_one_relocation(uc, library, DecodedRelocation { offset, info, addend })?;
    }
    Ok(())
}

/// Decodes and applies an Android APS2 packed `DT_ANDROID_REL` / `DT_ANDROID_RELA` table.
pub(super) fn apply_android_packed_relocations(
    uc: &mut Uc,
    library: &mut Library,
    table: u32,
    table_size: u32,
    has_rela: bool,
) -> Result<(), String> {
    if table_size == 0 {
        return Ok(());
    }
    let table_address = checked_image_address(library.base, library.size, table, table_size)?;
    let bytes = unsafe { std::slice::from_raw_parts(mem().host(table_address), table_size as usize) };
    let decoded = elf_modern::decode_android_relocations(bytes, has_rela)?;
    for entry in decoded {
        apply_one_relocation(uc, library, entry)?;
    }
    Ok(())
}

/// Runs deferred `R_ARM_IRELATIVE` IFUNC resolvers and writes each returned target address.
pub(super) fn run_irelative_fixups(uc: &mut Uc, library_name: &str, fixups: &[(u32, u32)]) -> Result<(), String> {
    let guest_memory = mem();
    for &(place, resolver) in fixups {
        let resolved = call_guest(uc, resolver, &[])
            .map_err(|error| format!("IFUNC resolver of {library_name} ({resolver:#010x}) failed: {error}"))?;
        guest_memory.write_u32(place, resolved as u32);
    }
    Ok(())
}

fn apply_one_relocation(uc: &mut Uc, library: &mut Library, entry: DecodedRelocation) -> Result<(), String> {
    let guest_memory = mem();
    let (kind, symbol_index) = (entry.info & 0xFF, entry.info >> 8);
    if kind == RELOC_ARM_NONE {
        return Ok(());
    }
    let write_bytes = if kind == RELOC_ARM_TLS_DESC {
        TLSDESC_BYTES
    } else {
        WORD_BYTES
    };
    let place = checked_image_address(library.base, library.size, entry.offset, write_bytes)?;
    match kind {
        RELOC_ARM_RELATIVE => {
            let addend = entry
                .addend
                .map(|value| value as u32)
                .unwrap_or_else(|| guest_memory.read_u32(place));
            guest_memory.write_u32(place, library.base.wrapping_add(addend));
            Ok(())
        }
        RELOC_ARM_ABS32 | RELOC_ARM_GLOB_DAT | RELOC_ARM_JUMP_SLOT => {
            let symbol = library.checked_symbol(uc, symbol_index)?;
            let target = resolve_symbol(uc, library, &symbol);
            let value = match kind {
                RELOC_ARM_ABS32 => {
                    let addend = entry
                        .addend
                        .map(|value| value as u32)
                        .unwrap_or_else(|| guest_memory.read_u32(place));
                    if symbol.kind == STT_FUNC && (target & 1) != 0 {
                        (target & !1).wrapping_add(addend) | 1
                    } else {
                        target.wrapping_add(addend)
                    }
                }
                RELOC_ARM_GLOB_DAT | RELOC_ARM_JUMP_SLOT => {
                    let addend = entry.addend.map_or(0, |value| value as u32);
                    target.wrapping_add(addend)
                }
                _ => target,
            };
            guest_memory.write_u32(place, value);
            Ok(())
        }
        RELOC_ARM_COPY => {
            let symbol = library.checked_symbol(uc, symbol_index)?;
            if symbol.size > 0 {
                let destination = checked_image_address(library.base, library.size, entry.offset, symbol.size)?;
                if let Some(&source) = shared().guest_exports.get(&symbol.name) {
                    if source != 0 && source != destination {
                        unsafe {
                            std::ptr::copy(
                                guest_memory.host(source),
                                guest_memory.host(destination),
                                symbol.size as usize,
                            );
                        }
                    }
                }
            }
            Ok(())
        }
        RELOC_ARM_IRELATIVE => {
            let addend = entry
                .addend
                .map(|value| value as u32)
                .unwrap_or_else(|| guest_memory.read_u32(place));
            library.push_irelative_fixup(place, library.base.wrapping_add(addend));
            Ok(())
        }
        RELOC_ARM_TLS_DTPMOD32 => {
            let (module_id, _) = resolve_tls_symbol(uc, library, symbol_index)?;
            guest_memory.write_u32(place, module_id);
            Ok(())
        }
        RELOC_ARM_TLS_DTPOFF32 => {
            let (_, tls_offset) = resolve_tls_symbol(uc, library, symbol_index)?;
            let addend = entry
                .addend
                .map(|value| value as u32)
                .unwrap_or_else(|| guest_memory.read_u32(place));
            guest_memory.write_u32(place, tls_offset.wrapping_add(addend));
            Ok(())
        }
        RELOC_ARM_TLS_TPOFF32 => {
            let (module_id, tls_offset) = resolve_tls_symbol(uc, library, symbol_index)?;
            let static_offset = if module_id == 0 {
                0
            } else {
                elf_modern::static_tls_offset(module_id)?
            };
            let addend = entry
                .addend
                .map(|value| value as u32)
                .unwrap_or_else(|| guest_memory.read_u32(place));
            guest_memory.write_u32(place, static_offset.wrapping_add(tls_offset).wrapping_add(addend));
            Ok(())
        }
        // AArch32 `struct tlsdesc` is `{ void *arg; void *(*entry)(struct tlsdesc *); }`:
        // word 0 holds the argument (and implicit REL addend); word 1 holds the resolver pointer.
        RELOC_ARM_TLS_DESC => {
            let (module_id, tls_offset) = resolve_tls_symbol(uc, library, symbol_index)?;
            let addend = entry
                .addend
                .map(|value| value as u32)
                .unwrap_or_else(|| guest_memory.read_u32(place));
            let descriptor_id = elf_modern::register_tls_descriptor(module_id, tls_offset.wrapping_add(addend));
            guest_memory.write_u32(place, descriptor_id);
            guest_memory.write_u32(place.wrapping_add(WORD_BYTES), stub_for(TLSDESC_STUB_NAME));
            Ok(())
        }
        other => Err(format!("unsupported relocation type {other} in {}", library.name)),
    }
}

fn resolve_tls_symbol(uc: &Uc, library: &Library, symbol_index: u32) -> Result<(u32, u32), String> {
    if symbol_index == 0 {
        let module_id = library
            .tls_module_id()
            .ok_or_else(|| format!("local TLS relocation without PT_TLS in {}", library.name))?;
        return Ok((module_id, 0));
    }
    let symbol = library.checked_symbol(uc, symbol_index)?;
    if symbol.defined {
        let module_id = library
            .tls_module_id()
            .ok_or_else(|| format!("defined TLS symbol {} without PT_TLS in {}", symbol.name, library.name))?;
        return Ok((module_id, symbol.value));
    }
    if let Some(found) = elf_modern::lookup_tls_export(&symbol.name) {
        return Ok(found);
    }
    if symbol.weak {
        return Ok((0, 0));
    }
    Err(format!("undefined TLS symbol {} in {}", symbol.name, library.name))
}
