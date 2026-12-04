//! Tests for the dex fixes in `dex.rs`.
//!
//! They build small dex files by hand (a string table, or a one-class file holding the old Play services wait)
//! and check that the fixes change exactly what they should, the header checksums are redone, and the rename of
//! the Apache client is refused when it would break the sorted string table.
//!
//! Main parts, in order: the string-table builder, the HTTP client tests, the checksum test, the one-class dex
//! builder, then the fix 6 tests.

use super::*;

/// A dex file holding only a string table (short ASCII strings).
fn strings_only(strings: &[&str]) -> Vec<u8> {
    let mut data = vec![0u8; 0x70];
    data[0x38..0x3C].copy_from_slice(&(strings.len() as u32).to_le_bytes());
    data[0x3C..0x40].copy_from_slice(&0x70u32.to_le_bytes());
    let mut bodies = Vec::new();
    let first_body = 0x70 + strings.len() * 4;
    for text in strings {
        data.extend_from_slice(&((first_body + bodies.len()) as u32).to_le_bytes());
        bodies.push(text.len() as u8);
        bodies.extend_from_slice(text.as_bytes());
        bodies.push(0);
    }
    data.extend(bodies);
    data
}

#[test]
fn own_data_download() {
    let mod_dex = strings_only(&[
        "main.702.com.ea.game.pvz2_rqm.obb",
        "https://github.com/x/y/releases/download/v1/main.702.com.ea.game.pvz2_rqm.obb",
    ]);
    assert!(fetches_own_data(&mod_dex));
    assert!(!fetches_own_data(&strings_only(&[
        "main.obb",
        "https://example.com/news",
        "getObbDir"
    ])));
}

const DEFAULT_CLIENT: &str = "Lorg/apache/http/impl/client/DefaultHttpClient;";
const OFFLINE_CLIENT: &str = "Lorg/apache/http/impl/client/OfflineHttpClient;";

fn strings_of(data: &[u8]) -> Vec<String> {
    let dex = Dex { data };
    (0..dex.word(0x38)).map(|index| dex.string(index)).collect()
}

/// Fix 7: the game's Apache client class becomes Game Bridge's offline one, in place,
/// with the string table still sorted and the header checksum and signature redone.
#[test]
fn http_client_becomes_the_offline_one() {
    let mut dex = strings_only(&[
        "Lorg/apache/http/entity/StringEntity;",
        DEFAULT_CLIENT,
        "Lorg/apache/http/impl/conn/X;",
    ]);
    let fix = offline_http_client(&mut dex).expect("renamed");
    assert_eq!((fix.old.as_str(), fix.new.as_str()), (DEFAULT_CLIENT, OFFLINE_CLIENT));
    assert_eq!(
        strings_of(&dex),
        [
            "Lorg/apache/http/entity/StringEntity;",
            OFFLINE_CLIENT,
            "Lorg/apache/http/impl/conn/X;"
        ]
    );
    assert_eq!(
        u32::from_le_bytes(dex[8..12].try_into().unwrap()),
        adler32(&dex[12..]),
        "checksum redone"
    );
}

/// The rename is refused when the new name would sort past a neighbour (ART rejects an
/// unsorted string table), and does nothing for a dex without the class.
#[test]
fn http_client_rename_keeps_the_table_sorted() {
    let mut dex = strings_only(&[DEFAULT_CLIENT, "Lorg/apache/http/impl/client/Not;"]);
    let before = dex.clone();
    assert!(offline_http_client(&mut dex).is_none());
    assert_eq!(dex, before, "unchanged when refused");
    let mut other = strings_only(&["Ljava/lang/Object;"]);
    assert!(offline_http_client(&mut other).is_none());
}

/// A refusal is told apart from a dex without the class, so a game with several dex
/// files gets the rename in all of them or in none (a class renamed in one dex only would
/// no longer match the other dex files' references to it).
#[test]
fn http_client_refusal_is_reported() {
    assert!(offline_http_client_refused(&strings_only(&[
        DEFAULT_CLIENT,
        "Lorg/apache/http/impl/client/Not;"
    ])));
    assert!(!offline_http_client_refused(&strings_only(&["Ljava/lang/Object;"])));
    assert!(!offline_http_client_refused(&strings_only(&[
        "Lorg/apache/http/entity/StringEntity;",
        DEFAULT_CLIENT
    ])));
}

#[test]
fn adler32_known_value() {
    assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
}

/// Old Play services' blocking service connection.
const PLAY_CLASS: &str = "Lcom/google/android/gms/common/a;";

fn uleb(mut value: u32, out: &mut Vec<u8>) {
    loop {
        let byte = (value & 0x7F) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            break;
        }
        out.push(byte | 0x80);
    }
}

/// A one-class dex with the old Play services blocking service-connection method.
///
/// The class is `Ltest/Blocker;` (implementing `interfaces`).
///
/// The method is `er()Landroid/os/IBinder;`. It waits in `BlockingQueue.take()` after the `if-eqz` guarded
/// `throw new IllegalStateException()`.
///
/// With `remote`, the dex also refers to `new RemoteException()` (as games with old Play services' ad code do),
/// so the wait can fail the way the library reports "not available".
fn build_dex(class: &str, interfaces: &[&str], remote: bool) -> Vec<u8> {
    let strings = [
        "V",
        "L",
        "Ljava/lang/Object;",
        "Landroid/content/ServiceConnection;",
        "Ljava/lang/IllegalStateException;",
        "Landroid/os/IBinder;",
        "Ljava/util/concurrent/BlockingQueue;",
        "Z",
        class,
        "CN",
        "CO",
        "er",
        "<init>",
        "take",
        "Landroid/os/RemoteException;",
    ];
    let types = [
        "V",
        "Ljava/lang/Object;",
        "Landroid/content/ServiceConnection;",
        "Ljava/lang/IllegalStateException;",
        "Landroid/os/IBinder;",
        "Ljava/util/concurrent/BlockingQueue;",
        "Z",
        class,
        "Landroid/os/RemoteException;",
    ];
    let string_number = |name: &str| strings.iter().position(|x| *x == name).unwrap() as u32;
    let type_number = |name: &str| types.iter().position(|x| *x == name).unwrap() as u32;
    let mut dex_bytes = vec![0u8; 0x70];
    dex_bytes[..8].copy_from_slice(b"dex\n035\0");
    dex_bytes[0x24..0x28].copy_from_slice(&0x70u32.to_le_bytes());
    dex_bytes[0x28..0x2C].copy_from_slice(&0x12345678u32.to_le_bytes());

    // string_ids
    let string_ids_off = dex_bytes.len();
    dex_bytes.resize(dex_bytes.len() + strings.len() * 4, 0);
    // type_ids
    let type_ids_off = dex_bytes.len();
    for name in &types {
        dex_bytes.extend_from_slice(&string_number(name).to_le_bytes());
    }
    // proto_ids: ()V, ()Landroid/os/IBinder;, ()Ljava/lang/Object;
    let proto_ids_off = dex_bytes.len();
    for (shorty, ret) in [("V", "V"), ("L", "Landroid/os/IBinder;"), ("L", "Ljava/lang/Object;")] {
        dex_bytes.extend_from_slice(&string_number(shorty).to_le_bytes());
        dex_bytes.extend_from_slice(&type_number(ret).to_le_bytes());
        dex_bytes.extend_from_slice(&0u32.to_le_bytes());
    }
    // field_ids: CN:Z, CO:BlockingQueue
    let field_ids_off = dex_bytes.len();
    for (class, ftype, name) in [
        (class, "Z", "CN"),
        (class, "Ljava/util/concurrent/BlockingQueue;", "CO"),
    ] {
        dex_bytes.extend_from_slice(&(type_number(class) as u16).to_le_bytes());
        dex_bytes.extend_from_slice(&(type_number(ftype) as u16).to_le_bytes());
        dex_bytes.extend_from_slice(&string_number(name).to_le_bytes());
    }
    // method_ids: er, IllegalStateException.<init>, BlockingQueue.take (, RemoteException.<init>)
    let method_ids_off = dex_bytes.len();
    let mut method_ids = vec![
        (class, 1u16, "er"),
        ("Ljava/lang/IllegalStateException;", 0u16, "<init>"),
        ("Ljava/util/concurrent/BlockingQueue;", 2u16, "take"),
    ];
    if remote {
        method_ids.push(("Landroid/os/RemoteException;", 0u16, "<init>"));
    }
    for &(class, proto, name) in &method_ids {
        dex_bytes.extend_from_slice(&(type_number(class) as u16).to_le_bytes());
        dex_bytes.extend_from_slice(&proto.to_le_bytes());
        dex_bytes.extend_from_slice(&string_number(name).to_le_bytes());
    }
    // class_defs: one class
    let class_defs_off = dex_bytes.len();
    dex_bytes.extend_from_slice(&type_number(class).to_le_bytes());
    dex_bytes.extend_from_slice(&1u32.to_le_bytes());
    dex_bytes.extend_from_slice(&type_number("Ljava/lang/Object;").to_le_bytes());
    let interfaces_at = dex_bytes.len();
    dex_bytes.extend_from_slice(&0u32.to_le_bytes());
    dex_bytes.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    dex_bytes.extend_from_slice(&0u32.to_le_bytes());
    let class_data_at = dex_bytes.len();
    dex_bytes.extend_from_slice(&0u32.to_le_bytes());
    dex_bytes.extend_from_slice(&0u32.to_le_bytes());

    // type_list for the interfaces
    let interfaces_off = if interfaces.is_empty() {
        0
    } else {
        let off = dex_bytes.len();
        dex_bytes.extend_from_slice(&(interfaces.len() as u32).to_le_bytes());
        for name in interfaces {
            dex_bytes.extend_from_slice(&(type_number(name) as u16).to_le_bytes());
        }
        if interfaces.len() % 2 == 1 {
            dex_bytes.extend_from_slice(&0u16.to_le_bytes());
        }
        off
    };

    // class_data: no fields, one direct method (er) with code.
    while !dex_bytes.len().is_multiple_of(4) {
        dex_bytes.push(0);
    }
    let class_data_off = dex_bytes.len();
    for count in [0, 0, 1, 0] {
        uleb(count, &mut dex_bytes);
    }
    uleb(0, &mut dex_bytes); // method index difference
    uleb(1, &mut dex_bytes); // access flags
    let code_at = dex_bytes.len();
    dex_bytes.push(0);
    dex_bytes.push(0); // code offset, two bytes (this dex stays under 16 KiB)

    // code_item for er().
    while !dex_bytes.len().is_multiple_of(4) {
        dex_bytes.push(0);
    }
    let code_off = dex_bytes.len() as u32;
    let insns: [u16; 22] = [
        0x1052, 0x0000, // iget-boolean v0, p0 (v1), CN
        0x0038, 0x0008, // if-eqz v0, +8
        0x0022, 0x0003, // new-instance v0, IllegalStateException
        0x1070, 0x0001, 0x0000, // invoke-direct {v0}, <init>()V
        0x0027, // throw v0
        0x1012, // const/4 v0, 1
        0x1059, 0x0000, // iput-boolean v0, p0, CN
        0x1054, 0x0001, // iget-object v0, p0, CO
        0x1072, 0x0002, 0x0000, // invoke-interface {v0}, take()Object
        0x000C, // move-result-object v0
        0x001F, 0x0004, // check-cast v0, IBinder
        0x0011, // return-object v0
    ];
    dex_bytes.extend_from_slice(&2u16.to_le_bytes()); // registers (v0, p0 = v1)
    dex_bytes.extend_from_slice(&1u16.to_le_bytes()); // ins
    dex_bytes.extend_from_slice(&1u16.to_le_bytes()); // outs
    dex_bytes.extend_from_slice(&0u16.to_le_bytes()); // tries
    dex_bytes.extend_from_slice(&0u32.to_le_bytes()); // debug info
    dex_bytes.extend_from_slice(&(insns.len() as u32).to_le_bytes()); // insns size
    for unit in insns {
        dex_bytes.extend_from_slice(&unit.to_le_bytes());
    }

    // string data
    let mut string_offsets = vec![0u32; strings.len()];
    for (index, text) in strings.iter().enumerate() {
        string_offsets[index] = dex_bytes.len() as u32;
        let mut body = Vec::new();
        uleb(text.len() as u32, &mut body);
        dex_bytes.extend_from_slice(&body);
        dex_bytes.extend_from_slice(text.as_bytes());
        dex_bytes.push(0);
    }

    // patch forward references
    for (index, off) in string_offsets.iter().enumerate() {
        let at = string_ids_off + index * 4;
        dex_bytes[at..at + 4].copy_from_slice(&off.to_le_bytes());
    }
    dex_bytes[interfaces_at..interfaces_at + 4].copy_from_slice(&(interfaces_off as u32).to_le_bytes());
    dex_bytes[class_data_at..class_data_at + 4].copy_from_slice(&(class_data_off as u32).to_le_bytes());
    assert!(code_off < 0x4000, "the code offset needs two uleb bytes");
    dex_bytes[code_at] = (code_off & 0x7F) as u8 | 0x80;
    dex_bytes[code_at + 1] = (code_off >> 7) as u8;

    // header sizes and offsets
    let file_size = dex_bytes.len() as u32;
    dex_bytes[0x20..0x24].copy_from_slice(&file_size.to_le_bytes());
    dex_bytes[0x38..0x3C].copy_from_slice(&(strings.len() as u32).to_le_bytes());
    dex_bytes[0x3C..0x40].copy_from_slice(&(string_ids_off as u32).to_le_bytes());
    dex_bytes[0x40..0x44].copy_from_slice(&(types.len() as u32).to_le_bytes());
    dex_bytes[0x44..0x48].copy_from_slice(&(type_ids_off as u32).to_le_bytes());
    dex_bytes[0x48..0x4C].copy_from_slice(&3u32.to_le_bytes());
    dex_bytes[0x4C..0x50].copy_from_slice(&(proto_ids_off as u32).to_le_bytes());
    dex_bytes[0x50..0x54].copy_from_slice(&2u32.to_le_bytes());
    dex_bytes[0x54..0x58].copy_from_slice(&(field_ids_off as u32).to_le_bytes());
    dex_bytes[0x58..0x5C].copy_from_slice(&(method_ids.len() as u32).to_le_bytes());
    dex_bytes[0x5C..0x60].copy_from_slice(&(method_ids_off as u32).to_le_bytes());
    dex_bytes[0x60..0x64].copy_from_slice(&1u32.to_le_bytes());
    dex_bytes[0x64..0x68].copy_from_slice(&(class_defs_off as u32).to_le_bytes());
    dex_bytes
}

#[test]
fn fix_6_blocks_the_ad_id_wait() {
    let mut dex = build_dex(PLAY_CLASS, &["Landroid/content/ServiceConnection;"], false);
    let fixes = patch(&mut dex, false, false);
    assert_eq!(fixes.len(), 1, "exactly one fix: the blocking ad-ID wait");
    let fix = &fixes[0];
    assert_eq!(fix.old, "if-eqz");
    assert_eq!(fix.new, "nop");
    assert_eq!(
        &dex[fix.offset..fix.offset + 4],
        &[0, 0, 0, 0],
        "the branch became nops"
    );
}

#[test]
fn fix_6_leaves_non_service_connections_alone() {
    let mut dex = build_dex(PLAY_CLASS, &[], true);
    let fixes = patch(&mut dex, false, false);
    assert!(
        fixes.is_empty(),
        "a class that is no ServiceConnection keeps its method"
    );
    let mut dex = build_dex(
        "Lcom/example/game/Connection;",
        &["Landroid/content/ServiceConnection;"],
        true,
    );
    assert!(
        patch(&mut dex, false, false).is_empty(),
        "the game's own connection keeps its wait"
    );
}

/// With `new RemoteException()` in the dex, the wait throws that instead: old Play services
/// turn it into IOException ("not available"), which every caller handles.
#[test]
fn fix_6_fails_the_wait_the_way_play_services_reports_it() {
    let mut dex = build_dex(PLAY_CLASS, &["Landroid/content/ServiceConnection;"], true);
    let fixes = patch(&mut dex, false, false);
    assert_eq!(fixes.len(), 3, "branch, new-instance and constructor");
    let new_instance = fixes[1].offset;
    assert_eq!(
        &dex[new_instance..new_instance + 4],
        &[0x22, 0x00, 8, 0],
        "new-instance v0, RemoteException"
    );
    let constructor = fixes[2].offset;
    assert_eq!(
        &dex[constructor..constructor + 4],
        &[0x70, 0x10, 3, 0],
        "invoke-direct {{v0}}, RemoteException.<init>()V"
    );
}
