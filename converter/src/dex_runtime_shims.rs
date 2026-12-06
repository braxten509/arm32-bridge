//! Scans game dex files and applies Android 8–14+ runtime and offline network call redirects.
//!
//! Used by `rewrite.rs`, `convert.rs`, and `raise_target.rs` to redirect Android framework calls
//! and Java networking calls across single APKs and split bundles. Uses `dex_shim_rules.rs`,
//! `dex_offline_shims.rs`, `dex_sections.rs`, `dex_tables.rs`, and `little_endian.rs`.
//!
//! Scans `invoke-virtual` (`0x6E`/`0x74`), `invoke-static` (`0x71`/`0x77`), and `invoke-interface`
//! (`0x72`/`0x78`), never rewriting constructors (`<init>`) or `invoke-super`. Applies 65K table
//! and 16-bit `const-string` overflow protection before mutating any DEX file.
//!
//! Main parts, in order: re-exports and structs, cross-dex hierarchy collectors
//! (`collect_superclasses`, `collect_interfaces`), `needs_runtime_shims()`, `patch_runtime_shims()`,
//! `patch_combined_shims()`, and the bounds-checked DEX scanner plus unit tests.

use std::collections::{HashMap, HashSet};

use crate::dex::Fix;
use crate::dex_offline_shims::match_offline_call;
pub use crate::dex_offline_shims::OfflineShimFlags;
use crate::dex_sections::{read_uleb, safe_instruction_length, CallRedirect};
pub use crate::dex_shim_rules::RuntimeShimFlags;
use crate::dex_shim_rules::{match_call, COMPAT_CLASS};
use crate::dex_tables::{rebuild_dex_with_methods, MethodSpec};
use crate::little_endian::{read_half, read_word};

const GAMEBRIDGE_PACKAGE_PREFIX: &str = "Ldev/braxten/gamebridge/";
const OFFLINE_APACHE_CLIENT: &str = "Lorg/apache/http/impl/client/OfflineHttpClient;";

struct MatchedCall {
    code_offset: usize,
    unit_index: usize,
    file_offset: usize,
    new_opcode: u8,
    spec: MethodSpec,
    reason: &'static str,
    old_method: String,
    is_offline: bool,
}

/// Outcome of applying runtime compatibility and/or offline network shims to one DEX file.
pub struct CombinedShimOutcome {
    pub runtime_fixes: Vec<Fix>,
    pub offline_fixes: Vec<Fix>,
    pub runtime_skipped: bool,
    pub offline_skipped: bool,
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
            if is_gamebridge_helper(&class_name) {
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

/// Builds a cross-dex map of `class descriptor -> implemented interface descriptors`.
pub fn collect_interfaces(dexes: &[Vec<u8>]) -> HashMap<String, Vec<String>> {
    let mut interfaces: HashMap<String, Vec<String>> = HashMap::new();
    for data in dexes {
        let Some(dex) = CheckedDex::open(data) else {
            continue;
        };
        for index in 0..dex.class_count {
            let class_def = dex.class_offset + index * 32;
            let Some(class_name) = read_word(data, class_def).and_then(|id| dex.type_name(id)) else {
                continue;
            };
            if is_gamebridge_helper(&class_name) {
                continue;
            }
            let Some(interfaces_offset) = read_word(data, class_def + 12).map(|offset| offset as usize) else {
                continue;
            };
            if interfaces_offset == 0 {
                continue;
            }
            let Some(count) = read_word(data, interfaces_offset).map(|size| size as usize) else {
                continue;
            };
            let mut list = Vec::with_capacity(count);
            for item_index in 0..count {
                let Some(type_id) = read_half(data, interfaces_offset + 4 + item_index * 2) else {
                    break;
                };
                if let Some(interface_name) = dex.type_name(u32::from(type_id)) {
                    list.push(interface_name);
                }
            }
            if !list.is_empty() {
                interfaces.insert(class_name, list);
            }
        }
    }
    interfaces
}

/// True when any dex file in `dexes` contains a call that `flags` should redirect to `LegacyCompat`.
pub fn needs_runtime_shims(dexes: &[Vec<u8>], superclasses: &HashMap<String, String>, flags: RuntimeShimFlags) -> bool {
    if !flags.any() {
        return false;
    }
    let empty_interfaces = HashMap::new();
    dexes.iter().any(|data| {
        scan_matches(
            data,
            superclasses,
            &empty_interfaces,
            flags,
            OfflineShimFlags::default(),
        )
        .is_some_and(|list| !list.is_empty())
    })
}

/// Redirects Android 8–14 framework calls in `data` to `LegacyCompat`, rebuilding DEX tables as needed.
pub fn patch_runtime_shims(
    data: &mut Vec<u8>,
    superclasses: &HashMap<String, String>,
    flags: RuntimeShimFlags,
) -> Option<Vec<Fix>> {
    if !flags.any() {
        return Some(Vec::new());
    }
    let empty_interfaces = HashMap::new();
    let matches = scan_matches(
        data,
        superclasses,
        &empty_interfaces,
        flags,
        OfflineShimFlags::default(),
    )?;
    apply_matches(data, matches)
}

/// Applies runtime compatibility shims and offline network shims in a single atomic DEX rebuild.
///
/// If combining both overflows 16-bit DEX table limits or `const-string` indices, falls back to
/// applying runtime compatibility shims alone and marks `offline_skipped = true` so the converter
/// and Diagnostics report the exact skipped DEX cleanly.
pub fn patch_combined_shims(
    data: &mut Vec<u8>,
    superclasses: &HashMap<String, String>,
    interfaces: &HashMap<String, Vec<String>>,
    runtime_flags: RuntimeShimFlags,
    offline_flags: OfflineShimFlags,
) -> CombinedShimOutcome {
    if !runtime_flags.any() && !offline_flags.enabled {
        return CombinedShimOutcome {
            runtime_fixes: Vec::new(),
            offline_fixes: Vec::new(),
            runtime_skipped: false,
            offline_skipped: false,
        };
    }
    let Some(all_matches) = scan_matches(data, superclasses, interfaces, runtime_flags, offline_flags) else {
        return CombinedShimOutcome {
            runtime_fixes: Vec::new(),
            offline_fixes: Vec::new(),
            runtime_skipped: runtime_flags.any(),
            offline_skipped: offline_flags.enabled,
        };
    };
    if all_matches.is_empty() {
        return CombinedShimOutcome {
            runtime_fixes: Vec::new(),
            offline_fixes: Vec::new(),
            runtime_skipped: false,
            offline_skipped: false,
        };
    }
    let has_runtime = all_matches.iter().any(|item| !item.is_offline);
    let has_offline = all_matches.iter().any(|item| item.is_offline);
    let flags_by_match: Vec<bool> = all_matches.iter().map(|item| item.is_offline).collect();

    if let Some(fixes) = apply_matches(data, all_matches) {
        let mut runtime_fixes = Vec::new();
        let mut offline_fixes = Vec::new();
        for (fix, is_offline) in fixes.into_iter().zip(flags_by_match) {
            if is_offline {
                offline_fixes.push(fix);
            } else {
                runtime_fixes.push(fix);
            }
        }
        return CombinedShimOutcome {
            runtime_fixes,
            offline_fixes,
            runtime_skipped: false,
            offline_skipped: false,
        };
    }

    // Combined rebuild failed (for example, 65K method ID or 16-bit const-string overflow).
    // If runtime shims were also needed, retry runtime shims alone so the game still starts.
    if has_runtime && has_offline {
        if let Some(runtime_matches) = scan_matches(
            data,
            superclasses,
            interfaces,
            runtime_flags,
            OfflineShimFlags::default(),
        ) {
            if let Some(runtime_fixes) = apply_matches(data, runtime_matches) {
                return CombinedShimOutcome {
                    runtime_fixes,
                    offline_fixes: Vec::new(),
                    runtime_skipped: false,
                    offline_skipped: true,
                };
            }
        }
    }

    CombinedShimOutcome {
        runtime_fixes: Vec::new(),
        offline_fixes: Vec::new(),
        runtime_skipped: has_runtime,
        offline_skipped: has_offline,
    }
}

fn apply_matches(data: &mut Vec<u8>, matches: Vec<MatchedCall>) -> Option<Vec<Fix>> {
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
            new: format!("{}.{}", matched.spec.class_descriptor, matched.spec.method_name),
        })
        .collect();
    Some(fixes)
}

fn is_gamebridge_helper(class_name: &str) -> bool {
    class_name == COMPAT_CLASS
        || class_name == OFFLINE_APACHE_CLIENT
        || class_name.starts_with(GAMEBRIDGE_PACKAGE_PREFIX)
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
        let mut cursor = read_word(self.data, self.string_offset + index as usize * 4)? as usize;
        read_uleb(self.data, &mut cursor)?;
        let rest = self.data.get(cursor..)?;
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
    interfaces: &HashMap<String, Vec<String>>,
    runtime_flags: RuntimeShimFlags,
    offline_flags: OfflineShimFlags,
) -> Option<Vec<MatchedCall>> {
    let dex = CheckedDex::open(data)?;
    let mut seen_code = HashSet::new();
    let mut found = Vec::new();
    for class_index in 0..dex.class_count {
        let class_def = dex.class_offset + class_index * 32;
        let own_class = dex.type_name(read_word(data, class_def)?)?;
        if is_gamebridge_helper(&own_class) {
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
                    if matches!(opcode, 0x6E | 0x71 | 0x72 | 0x74 | 0x77 | 0x78) {
                        let method_index = u32::from(units[unit_index + 1]);
                        let (full_name, class_name, method_name, signature) = dex.method(method_index)?;
                        if method_name == "<init>" || method_name == "<clinit>" {
                            unit_index += length;
                            continue;
                        }
                        if let Some((spec, new_opcode, reason)) = match_call(
                            opcode,
                            &class_name,
                            &method_name,
                            &signature,
                            superclasses,
                            runtime_flags,
                        ) {
                            found.push(MatchedCall {
                                code_offset,
                                unit_index,
                                file_offset: code_offset + 16 + unit_index * 2,
                                new_opcode,
                                spec,
                                reason,
                                old_method: full_name,
                                is_offline: false,
                            });
                        } else if let Some((spec, new_opcode, reason)) = match_offline_call(
                            opcode,
                            &class_name,
                            &method_name,
                            &signature,
                            superclasses,
                            interfaces,
                            offline_flags,
                        ) {
                            found.push(MatchedCall {
                                code_offset,
                                unit_index,
                                file_offset: code_offset + 16 + unit_index * 2,
                                new_opcode,
                                spec,
                                reason,
                                old_method: full_name,
                                is_offline: true,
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

#[cfg(test)]
#[path = "dex_offline_shims_tests.rs"]
mod tests;
