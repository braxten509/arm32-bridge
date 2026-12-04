//! Fix 8: restricted TelephonyManager hardware-ID getters return null.
//!
//! Used by `dex.rs` (when the target Android version crosses API 23) and by `raise_target.rs` through
//! `patch_restricted_phone_ids()`. It finds each call to a restricted getter and overwrites the call and its
//! result move with a null constant, without changing the size of the code. It uses `dex_reader.rs`.
//!
//! Main parts, in order: the list of restricted methods, `PhoneIdPatch`, `apply_restricted_phone_ids()` and
//! `patch_restricted_phone_ids()`.

use crate::dex::{reseal, Fix};
use crate::dex_reader::{instructions, methods, Dex};

/// TelephonyManager methods that require READ_PHONE_STATE / privileged ID access and
/// throw SecurityException when targetSdkVersion is raised to >= 23 without runtime prompts (fix 8).
const RESTRICTED_PHONE_ID_METHODS: &[&str] = &[
    "Landroid/telephony/TelephonyManager;.getDeviceId:()Ljava/lang/String;",
    "Landroid/telephony/TelephonyManager;.getDeviceId:(I)Ljava/lang/String;",
    "Landroid/telephony/TelephonyManager;.getDeviceSoftwareVersion:()Ljava/lang/String;",
    "Landroid/telephony/TelephonyManager;.getImei:()Ljava/lang/String;",
    "Landroid/telephony/TelephonyManager;.getImei:(I)Ljava/lang/String;",
    "Landroid/telephony/TelephonyManager;.getMeid:()Ljava/lang/String;",
    "Landroid/telephony/TelephonyManager;.getMeid:(I)Ljava/lang/String;",
    "Landroid/telephony/TelephonyManager;.getSubscriberId:()Ljava/lang/String;",
    "Landroid/telephony/TelephonyManager;.getSimSerialNumber:()Ljava/lang/String;",
    "Landroid/telephony/TelephonyManager;.getLine1Number:()Ljava/lang/String;",
    "Landroid/telephony/TelephonyManager;.getVoiceMailNumber:()Ljava/lang/String;",
    "Landroid/telephony/TelephonyManager;.getVoiceMailAlphaTag:()Ljava/lang/String;",
    "Landroid/telephony/TelephonyManager;.getGroupIdLevel1:()Ljava/lang/String;",
    "Landroid/telephony/TelephonyManager;.getNai:()Ljava/lang/String;",
];

/// One restricted TelephonyManager call to replace with null (fix 8).
struct PhoneIdPatch {
    invoke_offset: usize,
    result: Option<(usize, u16)>,
    method: String,
}

/// Replaces restricted TelephonyManager getter calls with null without resealing.
/// Never crosses the boundary between `invoke-virtual` and `move-result-object`, so
/// a try-catch ending right after the invoke stays valid.
pub fn apply_restricted_phone_ids(data: &mut [u8]) -> Vec<Fix> {
    if data.len() < 0x70 || !data.starts_with(b"dex\n") {
        return Vec::new();
    }
    let patches = {
        let dex = Dex { data };
        let ok_table = |count_off: usize, off_off: usize, entry: usize| -> bool {
            let count = dex.word(count_off) as usize;
            let off = dex.word(off_off) as usize;
            count == 0
                || count
                    .checked_mul(entry)
                    .and_then(|bytes| off.checked_add(bytes))
                    .is_some_and(|end| end <= data.len())
        };
        if !ok_table(0x38, 0x3C, 4)
            || !ok_table(0x40, 0x44, 4)
            || !ok_table(0x48, 0x4C, 12)
            || !ok_table(0x58, 0x5C, 8)
            || !ok_table(0x60, 0x64, 32)
        {
            return Vec::new();
        }
        let mut found = Vec::new();
        let mut seen_code = std::collections::HashSet::new();
        let (class_count, class_defs) = (dex.word(0x60) as usize, dex.word(0x64) as usize);
        for class in 0..class_count {
            let class_def = class_defs + class * 32;
            for (_, code) in methods(&dex, class_def) {
                if !seen_code.insert(code) {
                    continue;
                }
                let list = instructions(&dex, code);
                for i in 0..list.len() {
                    let (offset, ref units) = list[i];
                    if !matches!(units[0] & 0xFF, 0x6E | 0x74) || units.len() != 3 {
                        continue;
                    }
                    let called = dex.method(units[1].into()).0;
                    if !RESTRICTED_PHONE_ID_METHODS.contains(&called.as_str()) {
                        continue;
                    }
                    let result = list.get(i + 1).and_then(|(next_off, next_units)| {
                        (next_units.len() == 1 && next_units[0] & 0xFF == 0x0C)
                            .then_some((*next_off, next_units[0] >> 8))
                    });
                    found.push(PhoneIdPatch {
                        invoke_offset: offset,
                        result,
                        method: called,
                    });
                }
            }
        }
        found
    };
    let mut fixes = Vec::with_capacity(patches.len());
    for patch in patches {
        match patch.result {
            Some((result_offset, reg)) if reg < 16 => {
                data[patch.invoke_offset..patch.invoke_offset + 6].fill(0);
                let unit: u16 = 0x0012 | (reg << 8); // const/4 vA, 0
                data[result_offset..result_offset + 2].copy_from_slice(&unit.to_le_bytes());
            }
            Some((result_offset, reg)) => {
                let unit: u16 = 0x0013 | (reg << 8); // const/16 vAA, 0
                data[patch.invoke_offset..patch.invoke_offset + 2].copy_from_slice(&unit.to_le_bytes());
                data[patch.invoke_offset + 2..patch.invoke_offset + 6].fill(0); // imm16=0 + nop
                data[result_offset..result_offset + 2].fill(0); // nop
            }
            None => {
                data[patch.invoke_offset..patch.invoke_offset + 6].fill(0);
            }
        }
        fixes.push(Fix {
            offset: patch.invoke_offset,
            reason: "restricted phone-ID lookup returns null (avoids SecurityException without READ_PHONE_STATE)",
            old: patch.method,
            new: "null".into(),
        });
    }
    fixes
}

/// Applies only fix 8 (restricted TelephonyManager getters -> null) and updates header checksums.
/// Used when raising targetSdkVersion on an already-converted backup past API 22.
pub fn patch_restricted_phone_ids(data: &mut [u8]) -> Vec<Fix> {
    let fixes = apply_restricted_phone_ids(data);
    if !fixes.is_empty() {
        reseal(data);
    }
    fixes
}
