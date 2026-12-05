//! Scans game dex files and applies Android 8–14+ runtime compatibility call redirects.
//!
//! Used by `rewrite.rs` and `raise_target.rs` whenever raising a game's target Android version crosses
//! Android 8, 9, 12, or 14 compatibility boundaries. Uses `dex_shim_rules.rs`, `dex_sections.rs`,
//! `dex_tables.rs`, and `little_endian.rs`.
//!
//! Every matched invoke instruction is redirected in place to `dev.braxten.gamebridge.LegacyCompat`,
//! keeping instruction lengths, branch offsets, and try/catch ranges unchanged. All DEX reads are
//! bounds-checked so malformed dex input fails safely without panicking.
//!
//! Main parts, in order: `RuntimeShimFlags` re-export, `MatchedCall` and `CheckedDex`,
//! `collect_superclasses()`, `needs_runtime_shims()`, `patch_runtime_shims()`, and the DEX scanner.

use std::collections::{HashMap, HashSet};

use crate::dex::Fix;
use crate::dex_sections::{read_uleb, safe_instruction_length, CallRedirect};
pub use crate::dex_shim_rules::RuntimeShimFlags;
use crate::dex_shim_rules::{match_call, COMPAT_CLASS};
use crate::dex_tables::{rebuild_dex_with_methods, MethodSpec};
use crate::little_endian::{read_half, read_word};

struct MatchedCall {
    code_offset: usize,
    unit_index: usize,
    file_offset: usize,
    new_opcode: u8,
    spec: MethodSpec,
    reason: &'static str,
    old_method: String,
}

struct CheckedDex<'a> {
    data: &'a [u8],
    string_count: u32,
    string_offset: usize,
    type_count: u32,
    type_offset: usize,
    proto_count: u32,
    proto_offset: usize,
    method_count: u32,
    method_offset: usize,
    class_count: usize,
    class_offset: usize,
}

/// Builds a cross-dex map of `class descriptor -> superclass descriptor` for subclass checks.
pub fn collect_superclasses(dexes: &[Vec<u8>]) -> HashMap<String, String> {
    let mut superclasses = HashMap::new();
    for data in dexes {
        let Some(dex) = CheckedDex::open(data) else {
            continue;
        };
        for index in 0..dex.class_count {
            let class_def = dex.class_offset + index * 32;
            let Some(class_name) = read_word(data, class_def).and_then(|id| dex.type_name(id)) else {
                continue;
            };
            if class_name == COMPAT_CLASS {
                continue;
            }
            let Some(superclass_index) = read_word(data, class_def + 8) else {
                continue;
            };
            if superclass_index != 0xFFFF_FFFF {
                if let Some(parent_name) = dex.type_name(superclass_index) {
                    superclasses.insert(class_name, parent_name);
                }
            }
        }
    }
    superclasses
}

/// True when any dex file in `dexes` contains a call that `flags` should redirect to `LegacyCompat`.
pub fn needs_runtime_shims(dexes: &[Vec<u8>], superclasses: &HashMap<String, String>, flags: RuntimeShimFlags) -> bool {
    if !flags.any() {
        return false;
    }
    dexes
        .iter()
        .any(|data| scan_matches(data, superclasses, flags).is_some_and(|list| !list.is_empty()))
}

/// Redirects Android 8–14 framework calls in `data` to `LegacyCompat`, rebuilding DEX tables as needed.
///
/// Returns `Some(Vec::new())` when nothing needed rewriting, `Some(fixes)` when `data` was rebuilt, and
/// `None` when the DEX was malformed or could not be rebuilt safely (leaving `data` untouched).
pub fn patch_runtime_shims(
    data: &mut Vec<u8>,
    superclasses: &HashMap<String, String>,
    flags: RuntimeShimFlags,
) -> Option<Vec<Fix>> {
    if !flags.any() {
        return Some(Vec::new());
    }
    let matches = scan_matches(data, superclasses, flags)?;
    if matches.is_empty() {
        return Some(Vec::new());
    }
    let mut specs: Vec<MethodSpec> = Vec::new();
    let mut spec_lookup: HashMap<MethodSpec, usize> = HashMap::new();
    let mut redirects = Vec::with_capacity(matches.len());
    for matched in &matches {
        let target_spec = match spec_lookup.get(&matched.spec) {
            Some(&index) => index,
            None => {
                let index = specs.len();
                specs.push(matched.spec);
                spec_lookup.insert(matched.spec, index);
                index
            }
        };
        redirects.push(CallRedirect {
            code_offset: matched.code_offset,
            unit_index: matched.unit_index,
            new_opcode: matched.new_opcode,
            target_spec,
        });
    }
    let rebuilt = rebuild_dex_with_methods(data, &specs, &redirects)?;
    *data = rebuilt;
    let fixes = matches
        .into_iter()
        .map(|matched| Fix {
            offset: matched.file_offset,
            reason: matched.reason,
            old: matched.old_method,
            new: format!("{}.{}", COMPAT_CLASS, matched.spec.method_name),
        })
        .collect();
    Some(fixes)
}

impl<'a> CheckedDex<'a> {
    fn open(data: &'a [u8]) -> Option<Self> {
        if data.len() < 0x70 || !data.starts_with(b"dex\n") {
            return None;
        }
        let table = |count_at: usize, offset_at: usize, entry_size: usize| -> Option<(u32, usize)> {
            let count = read_word(data, count_at)?;
            let offset = read_word(data, offset_at)? as usize;
            let bytes = (count as usize).checked_mul(entry_size)?;
            if count > 0 && offset.checked_add(bytes)? > data.len() {
                return None;
            }
            Some((count, offset))
        };
        let (string_count, string_offset) = table(0x38, 0x3C, 4)?;
        let (type_count, type_offset) = table(0x40, 0x44, 4)?;
        let (proto_count, proto_offset) = table(0x48, 0x4C, 12)?;
        let (method_count, method_offset) = table(0x58, 0x5C, 8)?;
        let (class_count, class_offset) = table(0x60, 0x64, 32)?;
        Some(Self {
            data,
            string_count,
            string_offset,
            type_count,
            type_offset,
            proto_count,
            proto_offset,
            method_count,
            method_offset,
            class_count: class_count as usize,
            class_offset,
        })
    }

    fn string(&self, index: u32) -> Option<String> {
        if index >= self.string_count {
            return None;
        }
        let mut at = read_word(self.data, self.string_offset + index as usize * 4)? as usize;
        read_uleb(self.data, &mut at)?;
        let rest = self.data.get(at..)?;
        let end = rest.iter().position(|&byte| byte == 0)?;
        Some(String::from_utf8_lossy(&rest[..end]).into_owned())
    }

    fn type_name(&self, index: u32) -> Option<String> {
        if index >= self.type_count {
            return None;
        }
        let descriptor = read_word(self.data, self.type_offset + index as usize * 4)?;
        self.string(descriptor)
    }

    fn method(&self, index: u32) -> Option<(String, String, String, String)> {
        if index >= self.method_count {
            return None;
        }
        let entry = self.method_offset + index as usize * 8;
        let class_index = u32::from(read_half(self.data, entry)?);
        let proto_index = u32::from(read_half(self.data, entry + 2)?);
        let name_index = read_word(self.data, entry + 4)?;
        if proto_index >= self.proto_count {
            return None;
        }
        let proto_entry = self.proto_offset + proto_index as usize * 12;
        let return_type = self.type_name(read_word(self.data, proto_entry + 4)?)?;
        let parameters_offset = read_word(self.data, proto_entry + 8)? as usize;
        let mut signature = String::from("(");
        if parameters_offset != 0 {
            let parameter_count = read_word(self.data, parameters_offset)? as usize;
            for i in 0..parameter_count {
                let type_index = u32::from(read_half(self.data, parameters_offset + 4 + i * 2)?);
                signature.push_str(&self.type_name(type_index)?);
            }
        }
        signature.push(')');
        signature.push_str(&return_type);
        let class_name = self.type_name(class_index)?;
        let method_name = self.string(name_index)?;
        let full_name = format!("{class_name}.{method_name}:{signature}");
        Some((full_name, class_name, method_name, signature))
    }

    fn class_code_offsets(&self, class_def: usize) -> Option<Vec<usize>> {
        let class_data_offset = read_word(self.data, class_def + 24)? as usize;
        if class_data_offset == 0 {
            return Some(Vec::new());
        }
        let mut cursor = class_data_offset;
        let static_fields = read_uleb(self.data, &mut cursor)?;
        let instance_fields = read_uleb(self.data, &mut cursor)?;
        let direct_methods = read_uleb(self.data, &mut cursor)?;
        let virtual_methods = read_uleb(self.data, &mut cursor)?;
        for _ in 0..static_fields.checked_add(instance_fields)? {
            read_uleb(self.data, &mut cursor)?;
            read_uleb(self.data, &mut cursor)?;
        }
        let mut found = Vec::new();
        for method_count in [direct_methods, virtual_methods] {
            for _ in 0..method_count {
                read_uleb(self.data, &mut cursor)?;
                read_uleb(self.data, &mut cursor)?;
                let code_offset = read_uleb(self.data, &mut cursor)? as usize;
                if code_offset != 0 {
                    found.push(code_offset);
                }
            }
        }
        Some(found)
    }

    fn code_units(&self, code_offset: usize) -> Option<Vec<u16>> {
        let instruction_count = read_word(self.data, code_offset + 12)? as usize;
        let start = code_offset.checked_add(16)?;
        let end = start.checked_add(instruction_count.checked_mul(2)?)?;
        if end > self.data.len() {
            return None;
        }
        let mut units = Vec::with_capacity(instruction_count);
        for index in 0..instruction_count {
            units.push(read_half(self.data, start + index * 2)?);
        }
        Some(units)
    }
}

fn scan_matches(
    data: &[u8],
    superclasses: &HashMap<String, String>,
    flags: RuntimeShimFlags,
) -> Option<Vec<MatchedCall>> {
    let dex = CheckedDex::open(data)?;
    let mut seen_code = HashSet::new();
    let mut found = Vec::new();
    for class_index in 0..dex.class_count {
        let class_def = dex.class_offset + class_index * 32;
        if dex.type_name(read_word(data, class_def)?)? == COMPAT_CLASS {
            continue;
        }
        for code_offset in dex.class_code_offsets(class_def)? {
            if !seen_code.insert(code_offset) {
                continue;
            }
            let units = dex.code_units(code_offset)?;
            let mut unit_index = 0usize;
            while unit_index < units.len() {
                let length = safe_instruction_length(&units[unit_index..])?;
                let first = units[unit_index];
                if !matches!(first, 0x0100 | 0x0200 | 0x0300) && length == 3 {
                    let opcode = (first & 0xFF) as u8;
                    if matches!(opcode, 0x6E | 0x71 | 0x74 | 0x77) {
                        let method_index = u32::from(units[unit_index + 1]);
                        let (full_name, class_name, method_name, signature) = dex.method(method_index)?;
                        if let Some((spec, new_opcode, reason)) =
                            match_call(opcode, &class_name, &method_name, &signature, superclasses, flags)
                        {
                            found.push(MatchedCall {
                                code_offset,
                                unit_index,
                                file_offset: code_offset + 16 + unit_index * 2,
                                new_opcode,
                                spec,
                                reason,
                                old_method: full_name,
                            });
                        }
                    }
                }
                unit_index += length;
            }
        }
    }
    Some(found)
}
