//! Android 8, 12, and 14+ runtime compatibility call redirects in game dex files.
//!
//! Used by `rewrite.rs` and `raise_target.rs` whenever raising a game's target Android version crosses
//! API 26 (notification channels), API 31 (`PendingIntent` mutability flags), or API 34 (`Context.registerReceiver`
//! export flags). Uses `dex_sections.rs`, `dex_tables.rs`, and `little_endian.rs`.
//!
//! Each matched call is rewritten in place as a 6-byte invoke redirect to `dev.braxten.gamebridge.LegacyCompat`,
//! keeping instruction lengths, branch offsets, and try/catch ranges unchanged. All DEX reads are bounds-checked
//! so malformed dex input fails safely without panicking.
//!
//! Main parts, in order: the wrapper specifications and known `Context` base classes, `RuntimeShimFlags`,
//! `collect_superclasses()`, `needs_runtime_shims()`, `patch_runtime_shims()`, the bounds-checked DEX scanner,
//! and the call matcher.

use std::collections::{HashMap, HashSet};

use crate::dex::Fix;
use crate::dex_sections::{read_uleb, safe_instruction_length, CallRedirect};
use crate::dex_tables::{rebuild_dex_with_methods, MethodSpec};
use crate::little_endian::{read_half, read_word};

const COMPAT_CLASS: &str = "Ldev/braxten/gamebridge/LegacyCompat;";
const PENDING_INTENT_CLASS: &str = "Landroid/app/PendingIntent;";
const NOTIFICATION_BUILDER_CLASS: &str = "Landroid/app/Notification$Builder;";
const NOTIFICATION_MANAGER_CLASS: &str = "Landroid/app/NotificationManager;";

const KNOWN_CONTEXT_CLASSES: &[&str] = &[
    "Landroid/content/Context;",
    "Landroid/content/ContextWrapper;",
    "Landroid/view/ContextThemeWrapper;",
    "Landroid/app/Activity;",
    "Landroid/app/NativeActivity;",
    "Landroid/app/ListActivity;",
    "Landroid/app/ActivityGroup;",
    "Landroid/app/TabActivity;",
    "Landroid/app/ExpandableListActivity;",
    "Landroid/app/Application;",
    "Landroid/app/Service;",
    "Landroid/app/IntentService;",
    "Landroid/app/JobIntentService;",
    "Landroid/inputmethodservice/InputMethodService;",
    "Landroid/support/v4/app/FragmentActivity;",
    "Landroid/support/v4/app/SupportActivity;",
    "Landroid/support/v7/app/AppCompatActivity;",
    "Landroid/support/v7/app/ActionBarActivity;",
    "Landroidx/fragment/app/FragmentActivity;",
    "Landroidx/appcompat/app/AppCompatActivity;",
    "Landroidx/activity/ComponentActivity;",
    "Landroidx/core/app/ComponentActivity;",
];

const PENDING_GET_ACTIVITY_4: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "getActivity",
    return_type: PENDING_INTENT_CLASS,
    parameter_types: &["Landroid/content/Context;", "I", "Landroid/content/Intent;", "I"],
};

const PENDING_GET_ACTIVITY_5: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "getActivity",
    return_type: PENDING_INTENT_CLASS,
    parameter_types: &[
        "Landroid/content/Context;",
        "I",
        "Landroid/content/Intent;",
        "I",
        "Landroid/os/Bundle;",
    ],
};

const PENDING_GET_ACTIVITIES_4: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "getActivities",
    return_type: PENDING_INTENT_CLASS,
    parameter_types: &["Landroid/content/Context;", "I", "[Landroid/content/Intent;", "I"],
};

const PENDING_GET_ACTIVITIES_5: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "getActivities",
    return_type: PENDING_INTENT_CLASS,
    parameter_types: &[
        "Landroid/content/Context;",
        "I",
        "[Landroid/content/Intent;",
        "I",
        "Landroid/os/Bundle;",
    ],
};

const PENDING_GET_BROADCAST: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "getBroadcast",
    return_type: PENDING_INTENT_CLASS,
    parameter_types: &["Landroid/content/Context;", "I", "Landroid/content/Intent;", "I"],
};

const PENDING_GET_SERVICE: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "getService",
    return_type: PENDING_INTENT_CLASS,
    parameter_types: &["Landroid/content/Context;", "I", "Landroid/content/Intent;", "I"],
};

const PENDING_GET_FOREGROUND_SERVICE: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "getForegroundService",
    return_type: PENDING_INTENT_CLASS,
    parameter_types: &["Landroid/content/Context;", "I", "Landroid/content/Intent;", "I"],
};

const REGISTER_RECEIVER_2: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "registerReceiver",
    return_type: "Landroid/content/Intent;",
    parameter_types: &[
        "Landroid/content/Context;",
        "Landroid/content/BroadcastReceiver;",
        "Landroid/content/IntentFilter;",
    ],
};

const REGISTER_RECEIVER_3: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "registerReceiver",
    return_type: "Landroid/content/Intent;",
    parameter_types: &[
        "Landroid/content/Context;",
        "Landroid/content/BroadcastReceiver;",
        "Landroid/content/IntentFilter;",
        "I",
    ],
};

const REGISTER_RECEIVER_4: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "registerReceiver",
    return_type: "Landroid/content/Intent;",
    parameter_types: &[
        "Landroid/content/Context;",
        "Landroid/content/BroadcastReceiver;",
        "Landroid/content/IntentFilter;",
        "Ljava/lang/String;",
        "Landroid/os/Handler;",
    ],
};

const REGISTER_RECEIVER_5: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "registerReceiver",
    return_type: "Landroid/content/Intent;",
    parameter_types: &[
        "Landroid/content/Context;",
        "Landroid/content/BroadcastReceiver;",
        "Landroid/content/IntentFilter;",
        "Ljava/lang/String;",
        "Landroid/os/Handler;",
        "I",
    ],
};

const BUILD_NOTIFICATION: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "buildNotification",
    return_type: "Landroid/app/Notification;",
    parameter_types: &[NOTIFICATION_BUILDER_CLASS],
};

const GET_NOTIFICATION: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "getNotification",
    return_type: "Landroid/app/Notification;",
    parameter_types: &[NOTIFICATION_BUILDER_CLASS],
};

const NOTIFY_2: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "notify",
    return_type: "V",
    parameter_types: &[NOTIFICATION_MANAGER_CLASS, "I", "Landroid/app/Notification;"],
};

const NOTIFY_3: MethodSpec = MethodSpec {
    class_descriptor: COMPAT_CLASS,
    method_name: "notify",
    return_type: "V",
    parameter_types: &[
        NOTIFICATION_MANAGER_CLASS,
        "Ljava/lang/String;",
        "I",
        "Landroid/app/Notification;",
    ],
};

/// Which Android runtime shims are active for a target-SDK transition.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct RuntimeShimFlags {
    pub notification_channels: bool,
    pub pending_intent_flags: bool,
    pub receiver_export_flags: bool,
}

impl RuntimeShimFlags {
    /// Returns the shims needed when raising `targetSdkVersion` from `old_target` to `new_target`.
    pub fn from_sdk_transition(old_target: u32, new_target: u32) -> Self {
        Self {
            notification_channels: old_target < 26 && new_target >= 26,
            pending_intent_flags: old_target < 31 && new_target >= 31,
            receiver_export_flags: old_target < 34 && new_target >= 34,
        }
    }

    /// True when at least one runtime shim is enabled.
    pub fn any(self) -> bool {
        self.notification_channels || self.pending_intent_flags || self.receiver_export_flags
    }
}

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

/// Redirects Android 8/12/14 framework calls in `data` to `LegacyCompat`, rebuilding DEX tables as needed.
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

fn match_call(
    opcode: u8,
    class_name: &str,
    method_name: &str,
    signature: &str,
    superclasses: &HashMap<String, String>,
    flags: RuntimeShimFlags,
) -> Option<(MethodSpec, u8, &'static str)> {
    let static_opcode = match opcode {
        0x6E | 0x71 => 0x71,
        0x74 | 0x77 => 0x77,
        _ => return None,
    };
    if flags.pending_intent_flags && matches!(opcode, 0x71 | 0x77) && class_name == PENDING_INTENT_CLASS {
        let spec = match (method_name, signature) {
            ("getActivity", "(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;") => {
                PENDING_GET_ACTIVITY_4
            }
            (
                "getActivity",
                "(Landroid/content/Context;ILandroid/content/Intent;ILandroid/os/Bundle;)Landroid/app/PendingIntent;",
            ) => PENDING_GET_ACTIVITY_5,
            ("getActivities", "(Landroid/content/Context;I[Landroid/content/Intent;I)Landroid/app/PendingIntent;") => {
                PENDING_GET_ACTIVITIES_4
            }
            (
                "getActivities",
                "(Landroid/content/Context;I[Landroid/content/Intent;ILandroid/os/Bundle;)Landroid/app/PendingIntent;",
            ) => PENDING_GET_ACTIVITIES_5,
            ("getBroadcast", "(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;") => {
                PENDING_GET_BROADCAST
            }
            ("getService", "(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;") => {
                PENDING_GET_SERVICE
            }
            (
                "getForegroundService",
                "(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;",
            ) => PENDING_GET_FOREGROUND_SERVICE,
            _ => return None,
        };
        return Some((spec, static_opcode, "PendingIntent mutability flag shim (Android 12+)"));
    }
    if !matches!(opcode, 0x6E | 0x74) {
        return None;
    }
    if flags.receiver_export_flags && method_name == "registerReceiver" && is_context_subtype(class_name, superclasses)
    {
        let spec = match signature {
            "(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;)Landroid/content/Intent;" => {
                REGISTER_RECEIVER_2
            }
            "(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;I)Landroid/content/Intent;" => {
                REGISTER_RECEIVER_3
            }
            "(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;Ljava/lang/String;Landroid/os/Handler;)Landroid/content/Intent;" => {
                REGISTER_RECEIVER_4
            }
            "(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;Ljava/lang/String;Landroid/os/Handler;I)Landroid/content/Intent;" => {
                REGISTER_RECEIVER_5
            }
            _ => return None,
        };
        return Some((
            spec,
            static_opcode,
            "Context.registerReceiver export flag shim (Android 14+)",
        ));
    }
    if flags.notification_channels {
        if signature == "()Landroid/app/Notification;"
            && is_subtype_of(class_name, NOTIFICATION_BUILDER_CLASS, superclasses)
        {
            let spec = match method_name {
                "build" => BUILD_NOTIFICATION,
                "getNotification" => GET_NOTIFICATION,
                _ => return None,
            };
            return Some((
                spec,
                static_opcode,
                "Notification channel compatibility shim (Android 8+)",
            ));
        }
        if method_name == "notify" && is_subtype_of(class_name, NOTIFICATION_MANAGER_CLASS, superclasses) {
            let spec = match signature {
                "(ILandroid/app/Notification;)V" => NOTIFY_2,
                "(Ljava/lang/String;ILandroid/app/Notification;)V" => NOTIFY_3,
                _ => return None,
            };
            return Some((
                spec,
                static_opcode,
                "Notification channel compatibility shim (Android 8+)",
            ));
        }
    }
    None
}

fn is_context_subtype(class_name: &str, superclasses: &HashMap<String, String>) -> bool {
    let mut current = class_name;
    for _ in 0..32 {
        if KNOWN_CONTEXT_CLASSES.contains(&current) {
            return true;
        }
        let Some(parent) = superclasses.get(current) else {
            return false;
        };
        current = parent.as_str();
    }
    false
}

fn is_subtype_of(class_name: &str, ancestor: &str, superclasses: &HashMap<String, String>) -> bool {
    let mut current = class_name;
    for _ in 0..32 {
        if current == ancestor {
            return true;
        }
        let Some(parent) = superclasses.get(current) else {
            return false;
        };
        current = parent.as_str();
    }
    false
}
