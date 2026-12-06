//! Fixes known Java-side problems of old games directly in their dex files.
//!
//! Used by `rewrite.rs`, `raise_target.rs` and `inspect.rs`. This file finds and applies the fixes below; the
//! dex file reader is `dex_reader.rs`, the questions asked of a dex file are in `dex_queries.rs`, and fixes 7
//! and 8 live in `dex_http_client.rs` and `dex_phone_ids.rs`. The public names are re-exported here.
//!
//! - Fix 1 - AudioAttributes FLAG_HW_AV_SYNC (0x10): cocos2d-x 3.x builds its
//!   SoundPool with setFlags(16), which asks for a hardware A/V sync output.
//!   Phones without one refuse every sound effect. The bit is cleared from a
//!   constant passed straight to AudioAttributes.Builder.setFlags.
//! - Fix 2 - cocos2d-x Cocos2dxSound.LOAD_TIME_OUT (5000 ms): the game thread
//!   waits until Android has decoded a new effect, which froze the game for
//!   76-500 ms per effect. The wait becomes 1 ms; the effect still plays as soon
//!   as its load-complete listener fires.
//! - Fix 3 - frame limiters: a Thread.sleep inside a GLSurfaceView renderer's
//!   onDrawFrame only ever holds the game below the screen's rate. The call
//!   becomes nops, so the game draws at the screen's rate.
//! - Fix 4 - expansion-file download screen: games built with Google Play's APK
//!   Expansion kit first open a download screen that fetches the game data from
//!   Play. Copies with the data already inside the APK still open it and get
//!   stuck there. Only for APKs over Play's 100 MB limit for an APK that comes
//!   with expansion files, which therefore must carry their data themselves:
//!   every `const-class` of the download screen outside the screen itself
//!   becomes the screen the download screen opens when it's done (the game).
//! - Fix 5 - text-to-number helpers that call themselves: a method taking one
//!   String and returning a number whose first call is to itself with the same
//!   arguments can only end in StackOverflowError (Assassin's Creed Pirates'
//!   AlarmService.SafeParseInt, run at every start once the game has saved
//!   reminders). The call becomes Java's own parser for that number type
//!   (Integer.parseInt and so on), when the dex already refers to it.
//! - Fix 6 - old Play services' blocking ad-ID wait: the class behind
//!   AdvertisingIdClient and GoogleAuthUtil (com.google.android.gms.common.a)
//!   waits in BlockingQueue.take() for a ServiceConnection callback that Android
//!   delivers on the main thread. When the main thread is itself stuck waiting
//!   on a thread that waits here (Facebook's AppEventsLogger holds its lock while
//!   the game resumes), the two deadlock and the game freezes on a black screen.
//!   Offline old games don't need the ad ID, so the wait becomes the library's
//!   own failure: the branch that skips `throw new IllegalStateException()` is
//!   noped, and the method always throws. When the dex has `new
//!   RemoteException()` that is thrown instead, which old Play services report
//!   as IOException, the "not available" every caller handles.
//! - Fix 7 - offline answers: Apache's DefaultHttpClient becomes Game Bridge's
//!   OfflineHttpClient (`dex_http_client.rs`).
//! - Fix 8 - restricted TelephonyManager hardware-ID / phone-number getters:
//!   old games call getDeviceId(), getLine1Number(), getSubscriberId(), etc.
//!   without runtime permission checks or try/catch. On Android 10+ non-privileged
//!   games never receive hardware IDs anyway (Android returns null when
//!   READ_PHONE_STATE is granted on targetSdk < 29, and throws SecurityException
//!   when READ_PHONE_STATE is denied, which happens automatically whenever
//!   targetSdkVersion is raised to >= 23). Replacing those calls with null matches
//!   legacy Android 10+ behavior and avoids startup crashes (`dex_phone_ids.rs`).
//!
//! Main parts, in order: the constants, `Fix` (one change), `find_fixes()` with the scanners for fixes 1 to 6,
//! `patch()` (applies the fixes and redoes the header checksums), then `reseal()` and `adler32()`.

use std::collections::HashMap;

pub use crate::dex_http_client::{offline_http_client, offline_http_client_refused};
use crate::dex_phone_ids::apply_restricted_phone_ids;
pub use crate::dex_phone_ids::patch_restricted_phone_ids;
use crate::dex_queries::download_screens;
pub use crate::dex_queries::{
    defines_compat_class, defines_offline_class, defines_pacer_class, fetches_own_data, is_compat_dex, is_offline_dex,
    is_pacer_dex, starts_expansion_download, uses_apache_http, uses_expansion_prefs,
};
use crate::dex_reader::{instruction_length, instructions, methods, Dex};
pub use crate::dex_runtime_shims::{
    collect_interfaces, collect_superclasses, needs_runtime_shims, patch_combined_shims, patch_runtime_shims,
    OfflineShimFlags, RuntimeShimFlags,
};

const FLAG_HW_AV_SYNC: i32 = 0x10;
/// Play services' package, where the blocking service connection lives (fix 6).
const PLAY_SERVICES: &str = "Lcom/google/android/gms/";
/// The interface the blocking service connection implements (fix 6).
const SERVICE_CONNECTION: &str = "Landroid/content/ServiceConnection;";
/// The exception the blocked ad-ID wait throws once the branch is noped, and the one it throws
/// instead when the dex has its constructor (fix 6).
const ILLEGAL_STATE: &str = "Ljava/lang/IllegalStateException;";
const ILLEGAL_STATE_INIT: &str = "Ljava/lang/IllegalStateException;.<init>:()V";
const REMOTE_EXCEPTION: &str = "Landroid/os/RemoteException;";
const REMOTE_EXCEPTION_INIT: &str = "Landroid/os/RemoteException;.<init>:()V";

/// Google Play's size limit for an APK that comes with expansion files.
pub const PLAY_EXPANSION_APK_LIMIT: u64 = 100 * 1024 * 1024;
const SHORT_LOAD_WAIT: i32 = 1;

/// One change made to a dex file.
pub struct Fix {
    pub offset: usize,
    pub reason: &'static str,
    pub old: String,
    pub new: String,
}

/// Finds every fix to make in a dex file. `carries_game_data`: the APK is too big to rely on
/// expansion files, so their download screen can be skipped (fix 4).
pub fn find_fixes(data: &[u8], carries_game_data: bool) -> Vec<Fix> {
    let dex = Dex { data };
    let mut fixes = Vec::new();
    let mut seen_code = std::collections::HashSet::new();
    let skipped_screens = if carries_game_data {
        download_screens(&dex)
    } else {
        HashMap::new()
    };
    let (class_count, class_defs) = (dex.word(0x60) as usize, dex.word(0x64) as usize);
    for class in 0..class_count {
        let class_def = class_defs + class * 32;
        let own_type = dex.word(class_def);
        // Fix 6 only in Play services' own classes: a game's own connection may wait on purpose.
        let service_connection = dex.type_name(own_type).starts_with(PLAY_SERVICES)
            && dex
                .interfaces(class_def)
                .iter()
                .any(|&index| dex.type_name(index) == SERVICE_CONNECTION);
        for (method_index, code) in methods(&dex, class_def) {
            if seen_code.insert(code) {
                let (_, name, signature) = dex.method(method_index);
                scan_code(&dex, code, &name, &signature, &mut fixes);
                if let Some(fix) = self_calling_parser(&dex, code, method_index, &signature) {
                    fixes.push(fix);
                }
                if service_connection && signature == "()Landroid/os/IBinder;" {
                    fixes.extend(blocking_ad_id_wait(&dex, code));
                }
                for (offset, units) in instructions(&dex, code) {
                    let Some(&target) = skipped_screens.get(&u32::from(units.get(1).copied().unwrap_or(0))) else {
                        continue;
                    };
                    if units[0] & 0xFF == 0x1C && u32::from(units[1]) != own_type {
                        fixes.push(Fix {
                            offset,
                            reason: "expansion-file download screen skipped (the APK already has the game data)",
                            old: dex.type_name(units[1].into()),
                            new: dex.type_name(target),
                        });
                    }
                }
            }
        }
    }
    fixes
}

/// Java's parser for each number type a String can be turned into.
fn number_parser(signature: &str) -> Option<&'static str> {
    Some(match signature {
        "(Ljava/lang/String;)I" => "Ljava/lang/Integer;.parseInt:(Ljava/lang/String;)I",
        "(Ljava/lang/String;)J" => "Ljava/lang/Long;.parseLong:(Ljava/lang/String;)J",
        "(Ljava/lang/String;)F" => "Ljava/lang/Float;.parseFloat:(Ljava/lang/String;)F",
        "(Ljava/lang/String;)D" => "Ljava/lang/Double;.parseDouble:(Ljava/lang/String;)D",
        "(Ljava/lang/String;)Z" => "Ljava/lang/Boolean;.parseBoolean:(Ljava/lang/String;)Z",
        _ => return None,
    })
}

/// The 35c argument registers of an invoke instruction.
fn invoke_arguments(units: &[u16]) -> Vec<u32> {
    let count = (units[0] >> 12) as usize;
    let packed = [
        units[2] & 0xF,
        (units[2] >> 4) & 0xF,
        (units[2] >> 8) & 0xF,
        units[2] >> 12,
        (units[0] >> 8) & 0xF,
    ];
    packed[..count.min(5)]
        .iter()
        .map(|&register| u32::from(register))
        .collect()
}

/// Fix 5: the method's first call is to itself with its own arguments, after nothing but
/// constants into other registers, so it recurses until the stack runs out.
fn self_calling_parser(dex: &Dex, code: usize, method_index: u32, signature: &str) -> Option<Fix> {
    let parser = number_parser(signature)?;
    let (registers, ins) = (u32::from(dex.half(code)), u32::from(dex.half(code + 2)));
    let incoming: Vec<u32> = (registers - ins..registers).collect();
    for (offset, units) in instructions(dex, code) {
        let opcode = units[0] & 0xFF;
        if (0x12..=0x19).contains(&opcode)
            && !incoming.contains(&u32::from((units[0] >> 8) & if opcode == 0x12 { 0xF } else { 0xFF }))
        {
            continue; // a constant into a scratch register
        }
        let self_call = matches!(opcode, 0x6E | 0x70 | 0x71)
            && units.len() == 3
            && u32::from(units[1]) == method_index
            && invoke_arguments(&units) == incoming;
        if !self_call || dex.method_index(parser).is_none() {
            return None;
        }
        return Some(Fix {
            offset,
            reason: "text-to-number helper calling itself forever",
            old: dex.method(method_index).0,
            new: parser.into(),
        });
    }
    None
}

/// True when `method` is `BlockingQueue.take()` or `LinkedBlockingQueue.take()`, the wait that
/// a blocking service connection uses (fix 6).
fn is_blocking_take(method: &str) -> bool {
    method == "Ljava/util/concurrent/BlockingQueue;.take:()Ljava/lang/Object;"
        || method == "Ljava/util/concurrent/LinkedBlockingQueue;.take:()Ljava/lang/Object;"
}

/// Fix 6: the blocking ad-ID wait of old Play services always fails.
///
/// It finds a no-argument method returning IBinder that waits in `BlockingQueue.take()` for a ServiceConnection
/// callback.
///
/// The `if-eqz`/`if-nez` that skips `throw new IllegalStateException()` (when the connection was already used)
/// is noped, so the method always throws instead of waiting.
///
/// When the dex also refers to `new RemoteException()`, that is thrown instead: old Play services turn it into
/// IOException ("not available"), which every caller handles. An IllegalStateException only suits callers that
/// expect one (it is what a main-thread call gets).
fn blocking_ad_id_wait(dex: &Dex, code: usize) -> Vec<Fix> {
    let list = instructions(dex, code);
    let takes = list.iter().any(|(_, units)| {
        matches!(units[0] & 0xFF, 0x6E..=0x72 | 0x74..=0x78)
            && units.len() > 1
            && is_blocking_take(&dex.method(units[1].into()).0)
    });
    if !takes {
        return Vec::new();
    }
    let Some(at) = list.windows(2).position(|pair| {
        matches!(pair[0].1[0] & 0xFF, 0x38 | 0x39)
            && pair[1].1[0] & 0xFF == 0x22
            && dex.type_name(pair[1].1[1].into()) == ILLEGAL_STATE
    }) else {
        return Vec::new();
    };
    let reason = "old Play services' blocking ad-ID wait always fails (offline game, no deadlock)";
    let branch = &list[at];
    let mut fixes = vec![Fix {
        offset: branch.0,
        reason,
        old: if branch.1[0] & 0xFF == 0x38 {
            "if-eqz".into()
        } else {
            "if-nez".into()
        },
        new: "nop".into(),
    }];
    let constructor = list
        .get(at + 2)
        .filter(|(_, units)| units[0] & 0xFF == 0x70 && dex.method(units[1].into()).0 == ILLEGAL_STATE_INIT);
    if let Some(constructor) = constructor
        .filter(|_| dex.type_index(REMOTE_EXCEPTION).is_some() && dex.method_index(REMOTE_EXCEPTION_INIT).is_some())
    {
        fixes.push(Fix {
            offset: list[at + 1].0,
            reason,
            old: ILLEGAL_STATE.into(),
            new: REMOTE_EXCEPTION.into(),
        });
        fixes.push(Fix {
            offset: constructor.0,
            reason,
            old: ILLEGAL_STATE_INIT.into(),
            new: REMOTE_EXCEPTION_INIT.into(),
        });
    }
    fixes
}

fn scan_code(dex: &Dex, code: usize, method_name: &str, method_signature: &str, fixes: &mut Vec<Fix>) {
    let in_on_draw_frame =
        method_name == "onDrawFrame" && method_signature == "(Ljavax/microedition/khronos/opengles/GL10;)V";
    let size = dex.word(code + 12) as usize;
    let start = code + 16;
    let units: Vec<u16> = (0..size).map(|i| dex.half(start + i * 2)).collect();
    // The previous instruction, if it was `const/16` or `const`: (offset, register, value).
    let mut previous: Option<(usize, u32, i32)> = None;
    let mut pc = 0;
    while pc < size {
        let unit = units[pc];
        let length = instruction_length(&units[pc..]).max(1);
        let offset = start + pc * 2;
        let opcode = unit & 0xFF;
        let operand = u32::from(unit >> 8);
        match opcode {
            // invoke-static(/range) Thread.sleep(J) inside onDrawFrame
            0x71 | 0x77
                if in_on_draw_frame && dex.method(units[pc + 1].into()).0 == "Ljava/lang/Thread;.sleep:(J)V" =>
            {
                fixes.push(Fix {
                    offset,
                    reason: "frame limiter in onDrawFrame removed",
                    old: "Thread.sleep".into(),
                    new: "nop".into(),
                });
            }
            // invoke-virtual {vC, vD}, AudioAttributes$Builder.setFlags(I)
            0x6E if operand >> 4 == 2 => {
                let second = u32::from(units[pc + 2] >> 4) & 0xF;
                if let Some((const_offset, register, value)) = previous {
                    if register == second
                        && value & FLAG_HW_AV_SYNC != 0
                        && dex
                            .method(units[pc + 1].into())
                            .0
                            .starts_with("Landroid/media/AudioAttributes$Builder;.setFlags:(I)")
                    {
                        fixes.push(Fix {
                            offset: const_offset,
                            reason: "AudioAttributes flags (no hardware A/V sync)",
                            old: value.to_string(),
                            new: (value & !FLAG_HW_AV_SYNC).to_string(),
                        });
                    }
                }
            }
            // sput vAA, Cocos2dxSound.LOAD_TIME_OUT
            0x67 => {
                if let Some((const_offset, register, value)) = previous {
                    if register == operand
                        && value > SHORT_LOAD_WAIT
                        && dex.field(units[pc + 1].into()) == "Lorg/cocos2dx/lib/Cocos2dxSound;.LOAD_TIME_OUT:I"
                    {
                        fixes.push(Fix {
                            offset: const_offset,
                            reason: "cocos2d-x sound load wait in ms",
                            old: value.to_string(),
                            new: SHORT_LOAD_WAIT.to_string(),
                        });
                    }
                }
            }
            _ => {}
        }
        previous = match opcode {
            0x13 => Some((offset, operand, units[pc + 1] as i16 as i32)),
            0x14 => Some((
                offset,
                operand,
                (units[pc + 1] as u32 | (units[pc + 2] as u32) << 16) as i32,
            )),
            _ => None,
        };
        pc += length;
    }
}

/// Applies the fixes and updates the header checksums. Returns what changed.
/// `patch_phone_ids` enables fix 8 (used only when targetSdkVersion crosses API 23).
pub fn patch(data: &mut [u8], carries_game_data: bool, patch_phone_ids: bool) -> Vec<Fix> {
    let mut fixes = find_fixes(data, carries_game_data);
    let new_types: Vec<Option<u32>> = fixes.iter().map(|fix| Dex { data }.type_index(&fix.new)).collect();
    let new_methods: Vec<Option<u32>> = fixes
        .iter()
        .map(|fix| number_parser_name(&fix.new).and_then(|name| Dex { data }.method_index(name)))
        .collect();
    for ((fix, new_type), new_method) in fixes.iter().zip(new_types).zip(new_methods) {
        let at = fix.offset;
        if let Some(method) = new_method {
            // invoke-static {vString}, parser: the String is the call's last argument.
            let units = [
                u16::from_le_bytes([data[at], data[at + 1]]),
                0,
                u16::from_le_bytes([data[at + 4], data[at + 5]]),
            ];
            let string = *invoke_arguments(&units).last().unwrap() as u16;
            for (i, unit) in [0x1071, method as u16, string].iter().enumerate() {
                data[at + i * 2..at + i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
            }
            continue;
        }
        match data[at] {
            0x71 | 0x77 => data[at..at + 6].fill(0),
            0x13 => {
                let value: i32 = fix.new.parse().unwrap();
                data[at + 2..at + 4].copy_from_slice(&(value as u16).to_le_bytes());
            }
            0x14 => {
                let value: i32 = fix.new.parse().unwrap();
                data[at + 2..at + 6].copy_from_slice(&(value as u32).to_le_bytes());
            }
            0x1C => {
                let index = new_type.expect("the new class is a type in this dex") as u16;
                data[at + 2..at + 4].copy_from_slice(&index.to_le_bytes());
            }
            0x38 | 0x39 => data[at..at + 4].fill(0), // if-eqz/if-nez -> two nops (fix 6)
            0x22 => {
                let index = new_type.expect("the new exception is a type in this dex") as u16;
                data[at + 2..at + 4].copy_from_slice(&index.to_le_bytes());
            }
            0x70 => {
                let index = Dex { data }
                    .method_index(&fix.new)
                    .expect("the new constructor is a method in this dex") as u16;
                data[at + 2..at + 4].copy_from_slice(&index.to_le_bytes());
            }
            other => panic!("unexpected opcode {other:#x} at {at:#x}"),
        }
    }
    if patch_phone_ids {
        fixes.extend(apply_restricted_phone_ids(data));
    }
    if !fixes.is_empty() {
        reseal(data);
    }
    fixes
}

/// Redoes the header's SHA-1 signature (of [32..]) and adler32 checksum (of [12..]).
pub fn reseal(data: &mut [u8]) {
    use sha1::Digest;
    let digest = sha1::Sha1::digest(&data[32..]);
    data[12..32].copy_from_slice(&digest);
    let checksum = adler32(&data[12..]);
    data[8..12].copy_from_slice(&checksum.to_le_bytes());
}

/// `name` if it is one of Java's number parsers (a fix 5 target).
fn number_parser_name(name: &str) -> Option<&str> {
    ["I", "J", "F", "D", "Z"]
        .iter()
        .any(|kind| number_parser(&format!("(Ljava/lang/String;){kind}")) == Some(name))
        .then_some(name)
}

fn adler32(data: &[u8]) -> u32 {
    let (mut low, mut high) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            low += u32::from(byte);
            high += low;
        }
        low %= 65521;
        high %= 65521;
    }
    high << 16 | low
}

#[cfg(test)]
#[path = "dex_tests.rs"]
mod tests;
