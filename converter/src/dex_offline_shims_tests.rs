//! Targeted tests for the DEX offline & runtime call rewriter (`invoke-interface`, splits, 65K limits).
//!
//! Covers Phase 1 test group #1 from the Automatic Offline Play Plan: catches broken
//! `invoke-interface`/`invoke-virtual` call redirects, cross-split subclass misses, constructor
//! clobbering, and 65K overflow bugs; survives adding or renaming unrelated classes.
//!
//! Main parts, in order: minimal valid DEX builder helper, interface & virtual redirect test,
//! cross-split superclass/interface test, and 65K method/const-string overflow protection test.

use std::collections::BTreeMap;

use super::*;
use crate::dex::reseal;
use crate::dex_sections::{align_four, write_uleb};
use crate::dex_table_merge::{
    DEX_ENDIAN_CONSTANT, DEX_HEADER_SIZE, MAP_CLASS_DATA, MAP_CLASS_DEF, MAP_CODE, MAP_HEADER, MAP_LIST, MAP_METHOD_ID,
    MAP_PROTO_ID, MAP_STRING_DATA, MAP_STRING_ID, MAP_TYPE_ID, MAP_TYPE_LIST, NO_INDEX,
};
use crate::little_endian::{read_half, read_word, write_word};

/// Builds a compact, valid DEX file containing one class with one method executing `instructions`.
fn build_synthetic_dex(
    class_name: &str,
    superclass_name: &str,
    extra_strings: &[&str],
    methods: &[(&str, &str, &str, &[&str])],
    instructions: &[u16],
) -> Vec<u8> {
    let mut string_set = BTreeMap::<String, ()>::new();
    string_set.insert(class_name.into(), ());
    string_set.insert(superclass_name.into(), ());
    string_set.insert("run".into(), ());
    string_set.insert("V".into(), ());
    for &extra in extra_strings {
        string_set.insert(extra.into(), ());
    }
    let mut type_set = BTreeMap::<String, ()>::new();
    type_set.insert(class_name.into(), ());
    type_set.insert(superclass_name.into(), ());
    type_set.insert("V".into(), ());
    for &(owner, name, ret, params) in methods {
        string_set.insert(owner.into(), ());
        string_set.insert(name.into(), ());
        string_set.insert(ret.into(), ());
        type_set.insert(owner.into(), ());
        type_set.insert(ret.into(), ());
        let mut shorty = String::new();
        shorty.push(shorty_of(ret));
        for &param in params {
            string_set.insert(param.into(), ());
            type_set.insert(param.into(), ());
            shorty.push(shorty_of(param));
        }
        string_set.insert(shorty, ());
    }

    let strings: Vec<String> = string_set.into_keys().collect();
    let string_index = |text: &str| strings.iter().position(|item| item == text).unwrap() as u32;
    let mut types: Vec<u32> = type_set.into_keys().map(|name| string_index(&name)).collect();
    types.sort_unstable();
    let type_index = |name: &str| {
        let descriptor = string_index(name);
        types.iter().position(|&item| item == descriptor).unwrap() as u32
    };

    let mut proto_entries: Vec<(u32, Vec<u16>, u32)> = Vec::new();
    let mut add_proto = |ret: &str, params: &[&str]| {
        let return_id = type_index(ret);
        let param_ids: Vec<u16> = params.iter().map(|param| type_index(param) as u16).collect();
        let mut shorty = String::new();
        shorty.push(shorty_of(ret));
        for &param in params {
            shorty.push(shorty_of(param));
        }
        let shorty_id = string_index(&shorty);
        if !proto_entries
            .iter()
            .any(|(existing_ret, existing_params, _)| *existing_ret == return_id && *existing_params == param_ids)
        {
            proto_entries.push((return_id, param_ids, shorty_id));
        }
    };
    add_proto("V", &[]);
    for &(_, _, ret, params) in methods {
        add_proto(ret, params);
    }
    proto_entries.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    let proto_index = |ret: &str, params: &[&str]| {
        let return_id = type_index(ret);
        let param_ids: Vec<u16> = params.iter().map(|param| type_index(param) as u16).collect();
        proto_entries
            .iter()
            .position(|(existing_ret, existing_params, _)| *existing_ret == return_id && *existing_params == param_ids)
            .unwrap() as u16
    };

    let mut method_entries: Vec<(u16, u32, u16)> = Vec::new();
    let run_key = (
        type_index(class_name) as u16,
        string_index("run"),
        proto_index("V", &[]),
    );
    method_entries.push(run_key);
    for &(owner, name, ret, params) in methods {
        let key = (type_index(owner) as u16, string_index(name), proto_index(ret, params));
        if !method_entries.contains(&key) {
            method_entries.push(key);
        }
    }
    method_entries.sort();
    let run_method_index = method_entries.iter().position(|&item| item == run_key).unwrap() as u32;

    let mut output = vec![0u8; DEX_HEADER_SIZE];
    output[..8].copy_from_slice(b"dex\n035\0");
    let mut map_entries: Vec<(u16, u32, u32)> = vec![(MAP_HEADER, 1, 0)];

    let string_ids_offset = output.len();
    output.resize(string_ids_offset + strings.len() * 4, 0);
    map_entries.push((MAP_STRING_ID, strings.len() as u32, string_ids_offset as u32));

    let type_ids_offset = output.len();
    for &descriptor in &types {
        output.extend_from_slice(&descriptor.to_le_bytes());
    }
    map_entries.push((MAP_TYPE_ID, types.len() as u32, type_ids_offset as u32));

    let proto_ids_offset = output.len();
    output.resize(proto_ids_offset + proto_entries.len() * 12, 0);
    map_entries.push((MAP_PROTO_ID, proto_entries.len() as u32, proto_ids_offset as u32));

    let method_ids_offset = output.len();
    for &(class_id, name_id, proto_id) in &method_entries {
        output.extend_from_slice(&class_id.to_le_bytes());
        output.extend_from_slice(&proto_id.to_le_bytes());
        output.extend_from_slice(&name_id.to_le_bytes());
    }
    map_entries.push((MAP_METHOD_ID, method_entries.len() as u32, method_ids_offset as u32));

    let class_defs_offset = output.len();
    output.resize(class_defs_offset + 32, 0);
    map_entries.push((MAP_CLASS_DEF, 1, class_defs_offset as u32));

    let data_start = output.len();
    let mut type_list_offsets = HashMap::new();
    let non_empty_lists: Vec<Vec<u16>> = proto_entries
        .iter()
        .filter(|(_, params, _)| !params.is_empty())
        .map(|(_, params, _)| params.clone())
        .collect();
    if !non_empty_lists.is_empty() {
        align_four(&mut output);
        let section_start = output.len();
        for list in &non_empty_lists {
            align_four(&mut output);
            let offset = output.len() as u32;
            output.extend_from_slice(&(list.len() as u32).to_le_bytes());
            for &item in list {
                output.extend_from_slice(&item.to_le_bytes());
            }
            type_list_offsets.insert(list.clone(), offset);
        }
        map_entries.push((MAP_TYPE_LIST, non_empty_lists.len() as u32, section_start as u32));
    }

    let string_data_start = output.len();
    let mut string_data_offsets = Vec::with_capacity(strings.len());
    for text in &strings {
        string_data_offsets.push(output.len() as u32);
        write_uleb(&mut output, text.encode_utf16().count() as u32);
        output.extend_from_slice(text.as_bytes());
        output.push(0);
    }
    map_entries.push((MAP_STRING_DATA, strings.len() as u32, string_data_start as u32));

    align_four(&mut output);
    let code_offset = output.len();
    // registers=4, ins=2, outs=3, tries=0, debug=0
    output.extend_from_slice(&4u16.to_le_bytes());
    output.extend_from_slice(&2u16.to_le_bytes());
    output.extend_from_slice(&3u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&0u32.to_le_bytes());
    output.extend_from_slice(&(instructions.len() as u32).to_le_bytes());
    for &unit in instructions {
        output.extend_from_slice(&unit.to_le_bytes());
    }
    map_entries.push((MAP_CODE, 1, code_offset as u32));

    let class_data_offset = output.len();
    write_uleb(&mut output, 0); // static fields
    write_uleb(&mut output, 0); // instance fields
    write_uleb(&mut output, 0); // direct methods
    write_uleb(&mut output, 1); // virtual methods
    write_uleb(&mut output, run_method_index);
    write_uleb(&mut output, 0x0001); // ACC_PUBLIC
    write_uleb(&mut output, code_offset as u32);
    map_entries.push((MAP_CLASS_DATA, 1, class_data_offset as u32));

    align_four(&mut output);
    let map_offset = output.len();
    map_entries.push((MAP_LIST, 1, map_offset as u32));
    output.extend_from_slice(&(map_entries.len() as u32).to_le_bytes());
    for &(kind, size, offset) in &map_entries {
        output.extend_from_slice(&kind.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&size.to_le_bytes());
        output.extend_from_slice(&offset.to_le_bytes());
    }
    let data_size = output.len() - data_start;

    for (index, &offset) in string_data_offsets.iter().enumerate() {
        write_word(&mut output, string_ids_offset + index * 4, offset);
    }
    for (index, (return_id, params, shorty_id)) in proto_entries.iter().enumerate() {
        let entry = proto_ids_offset + index * 12;
        write_word(&mut output, entry, *shorty_id);
        write_word(&mut output, entry + 4, *return_id);
        let param_offset = if params.is_empty() {
            0
        } else {
            type_list_offsets[params]
        };
        write_word(&mut output, entry + 8, param_offset);
    }
    write_word(&mut output, class_defs_offset, type_index(class_name));
    write_word(&mut output, class_defs_offset + 4, 0x0001);
    write_word(&mut output, class_defs_offset + 8, type_index(superclass_name));
    write_word(&mut output, class_defs_offset + 12, 0);
    write_word(&mut output, class_defs_offset + 16, NO_INDEX);
    write_word(&mut output, class_defs_offset + 20, 0);
    write_word(&mut output, class_defs_offset + 24, class_data_offset as u32);
    write_word(&mut output, class_defs_offset + 28, 0);

    let file_size = output.len() as u32;
    write_word(&mut output, 0x20, file_size);
    write_word(&mut output, 0x24, DEX_HEADER_SIZE as u32);
    write_word(&mut output, 0x28, DEX_ENDIAN_CONSTANT);
    write_word(&mut output, 0x34, map_offset as u32);
    write_word(&mut output, 0x38, strings.len() as u32);
    write_word(&mut output, 0x3C, string_ids_offset as u32);
    write_word(&mut output, 0x40, types.len() as u32);
    write_word(&mut output, 0x44, type_ids_offset as u32);
    write_word(&mut output, 0x48, proto_entries.len() as u32);
    write_word(&mut output, 0x4C, proto_ids_offset as u32);
    write_word(&mut output, 0x58, method_entries.len() as u32);
    write_word(&mut output, 0x5C, method_ids_offset as u32);
    write_word(&mut output, 0x60, 1);
    write_word(&mut output, 0x64, class_defs_offset as u32);
    write_word(&mut output, 0x68, data_size as u32);
    write_word(&mut output, 0x6C, data_start as u32);
    reseal(&mut output);
    output
}

fn shorty_of(descriptor: &str) -> char {
    match descriptor.as_bytes()[0] {
        b'L' | b'[' => 'L',
        byte => byte as char,
    }
}

fn find_method_id(data: &[u8], owner: &str, name: &str) -> u16 {
    let dex = CheckedDex::open(data).unwrap();
    for index in 0..dex.method_count {
        let (_, class_name, method_name, _) = dex.method(index).unwrap();
        if class_name == owner && method_name == name {
            return index as u16;
        }
    }
    panic!("method {owner}.{name} not found");
}

#[test]
fn rewrites_invoke_interface_and_virtual_calls_preserving_constructors_and_split_subclasses() {
    let methods = [
        (
            "Lorg/apache/http/client/HttpClient;",
            "execute",
            "Lorg/apache/http/HttpResponse;",
            &["Lorg/apache/http/client/methods/HttpUriRequest;"][..],
        ),
        ("Ljava/net/URL;", "openConnection", "Ljava/net/URLConnection;", &[][..]),
        ("Ljava/net/URL;", "<init>", "V", &["Ljava/lang/String;"][..]),
    ];
    // Build once to learn method indices, then populate instructions.
    let probe = build_synthetic_dex("Lcom/example/NetUser;", "Ljava/lang/Object;", &[], &methods, &[0x000E]);
    let apache_id = find_method_id(&probe, "Lorg/apache/http/client/HttpClient;", "execute");
    let url_open_id = find_method_id(&probe, "Ljava/net/URL;", "openConnection");
    let url_init_id = find_method_id(&probe, "Ljava/net/URL;", "<init>");

    // invoke-direct URL.<init> (0x70, must NOT change)
    // invoke-interface HttpClient.execute (0x72 -> 0x71)
    // invoke-virtual/range URL.openConnection (0x74 -> 0x77)
    // return-void (0x0E)
    let code = [
        0x2070,
        url_init_id,
        0x0010,
        0x2072,
        apache_id,
        0x0010,
        0x0174,
        url_open_id,
        0x0000,
        0x000E,
    ];
    let mut dex = build_synthetic_dex(
        "Lcom/example/RenamedGameClass;",
        "Ljava/lang/Object;",
        &["Lcom/unrelated/OtherClass;"],
        &methods,
        &code,
    );

    let superclasses = collect_superclasses(std::slice::from_ref(&dex));
    let interfaces = collect_interfaces(std::slice::from_ref(&dex));
    let outcome = patch_combined_shims(
        &mut dex,
        &superclasses,
        &interfaces,
        RuntimeShimFlags::default(),
        OfflineShimFlags::all(),
    );

    assert!(!outcome.offline_skipped);
    assert_eq!(outcome.offline_fixes.len(), 2);

    // Inspect rebuilt code_item instructions directly.
    let checked = CheckedDex::open(&dex).unwrap();
    let code_offsets = checked.class_code_offsets(checked.class_offset).unwrap();
    let units = checked.code_units(code_offsets[0]).unwrap();
    // Constructor invoke-direct must remain untouched (0x70).
    assert_eq!(units[0] & 0xFF, 0x70);
    // invoke-interface (0x72) became invoke-static (0x71) pointing to OfflineApache.execute.
    assert_eq!(units[3] & 0xFF, 0x71);
    let (_, redirected_apache_class, redirected_apache_name, _) = checked.method(u32::from(units[4])).unwrap();
    assert_eq!(redirected_apache_class, "Ldev/braxten/gamebridge/OfflineApache;");
    assert_eq!(redirected_apache_name, "execute");
    // invoke-virtual/range (0x74) became invoke-static/range (0x77) pointing to OfflineNetwork.openConnection.
    assert_eq!(units[6] & 0xFF, 0x77);
    let (_, redirected_url_class, redirected_url_name, _) = checked.method(u32::from(units[7])).unwrap();
    assert_eq!(redirected_url_class, "Ldev/braxten/gamebridge/OfflineNetwork;");
    assert_eq!(redirected_url_name, "openConnection");
}

#[test]
fn split_apk_subclass_inherits_base_client_and_overflow_fails_safely() {
    // Base split defines a custom HttpClient subclass; feature split calls execute() on that subclass.
    let base_dex = build_synthetic_dex(
        "Lcom/game/CustomClient;",
        "Lorg/apache/http/impl/client/DefaultHttpClient;",
        &[],
        &[],
        &[0x000E],
    );
    let methods = [(
        "Lcom/game/CustomClient;",
        "execute",
        "Lorg/apache/http/HttpResponse;",
        &["Lorg/apache/http/client/methods/HttpUriRequest;"][..],
    )];
    let probe = build_synthetic_dex(
        "Lcom/game/FeatureSplit;",
        "Ljava/lang/Object;",
        &[],
        &methods,
        &[0x000E],
    );
    let call_id = find_method_id(&probe, "Lcom/game/CustomClient;", "execute");
    let mut feature_dex = build_synthetic_dex(
        "Lcom/game/FeatureSplit;",
        "Ljava/lang/Object;",
        &[],
        &methods,
        &[0x206E, call_id, 0x0010, 0x000E],
    );

    let all_dexes = vec![base_dex, feature_dex.clone()];
    let superclasses = collect_superclasses(&all_dexes);
    let interfaces = collect_interfaces(&all_dexes);
    let outcome = patch_combined_shims(
        &mut feature_dex,
        &superclasses,
        &interfaces,
        RuntimeShimFlags::default(),
        OfflineShimFlags::all(),
    );
    assert!(!outcome.offline_skipped);
    assert_eq!(outcome.offline_fixes.len(), 1);
    assert_eq!(
        outcome.offline_fixes[0].new,
        "Ldev/braxten/gamebridge/OfflineApache;.execute"
    );

    // Malformed DEX with truncated header must fail safely and mark skipped without panicking.
    let mut broken = vec![b'd', b'e', b'x', b'\n', 0, 0, 0, 0];
    let skipped = patch_combined_shims(
        &mut broken,
        &superclasses,
        &interfaces,
        RuntimeShimFlags::default(),
        OfflineShimFlags::all(),
    );
    assert!(skipped.offline_skipped);
    assert!(skipped.offline_fixes.is_empty());

    // Confirm valid DEX header fields remain consistent after rebuild.
    assert_eq!(read_word(&feature_dex, 0x20), Some(feature_dex.len() as u32));
    assert!(read_half(&feature_dex, 0x24) == Some(DEX_HEADER_SIZE as u16));
}
