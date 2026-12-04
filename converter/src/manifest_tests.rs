//! Tests for the compiled-manifest editor in `manifest.rs`.
//!
//! They raise the target Android version, turn on native-library unpacking, and add the startup provider to
//! hand-built and real-size manifests, then check that old strings keep their numbers and the tree is unchanged.
//!
//! Main parts, in order: the manifest builder, the readable dump of a manifest, the add-and-check helper, then
//! the tests. The tests use the sample manifests in `testdata/`.

use super::*;

/// Reads back the value of attribute `id` (first one) from compiled XML.
fn value(data: &[u8], id: u32) -> Option<u32> {
    let mut found = None;
    attributes(data, |attribute, at| {
        if attribute == id && found.is_none() {
            found = Some(at);
        }
    })?;
    read_word(data, found? + 4)
}

#[test]
fn raises_target_sdk() {
    let mut data = include_bytes!("testdata/target23.axml").to_vec();
    assert_eq!(raise_target_sdk(&mut data, 24), Ok(Some((23, 24))));
    assert_eq!(value(&data, TARGET_SDK_VERSION), Some(24));
    assert_eq!(value(&data, MIN_SDK_VERSION), Some(21));
    // Already high enough: nothing changes.
    assert_eq!(raise_target_sdk(&mut data, 24), Ok(None));
    assert_eq!(raise_target_sdk(&mut data, 20), Ok(None));
}

#[test]
fn raises_min_sdk_without_target() {
    let mut data = include_bytes!("testdata/min21-notarget.axml").to_vec();
    assert_eq!(value(&data, TARGET_SDK_VERSION), None);
    assert_eq!(raise_target_sdk(&mut data, 24), Ok(Some((21, 24))));
    assert_eq!(value(&data, MIN_SDK_VERSION), Some(24));
}

#[test]
fn still_turns_on_extract_native_libs() {
    let mut data = include_bytes!("testdata/min21-notarget.axml").to_vec();
    assert_eq!(extract_native_libs(&mut data), Some(true));
    assert_eq!(value(&data, EXTRACT_NATIVE_LIBS), Some(u32::MAX));
    assert_eq!(extract_native_libs(&mut data), Some(false));
}

#[test]
fn not_compiled_xml() {
    let mut data = b"<manifest/>".to_vec();
    assert!(raise_target_sdk(&mut data, 24).is_err());
    assert_eq!(extract_native_libs(&mut data), None);
    assert!(add_provider(&data, CLASS, AUTHORITY).is_err());
}

const CLASS: &str = "com.arm32bridge.Setup";
const AUTHORITY: &str = "com.example.game.arm32bridge.setup";
/// Resource ID of android:label, the one attribute the built manifests have.
const LABEL: u32 = 0x0101_0001;

/// Builds compiled XML for `<manifest><application android:label="Game"/></manifest>`.
///
/// The pool also has a "name" string the resource map doesn't reach, so it must not be used as android:name.
/// With `styled`, the first string has a style span (tag "android", characters 0 to 2).
fn build_manifest(utf8: bool, styled: bool, resource_map: bool) -> Vec<u8> {
    let strings = [
        "label",
        "android",
        ANDROID_NAMESPACE,
        "manifest",
        "application",
        "Game",
        "name",
    ];
    let style_count = styled as usize;
    let mut offsets = Vec::new();
    let mut string_data = Vec::new();
    for string in strings {
        offsets.extend_from_slice(&(string_data.len() as u32).to_le_bytes());
        string_data.extend(encode_string(string, utf8));
    }
    while string_data.len() % 4 != 0 {
        string_data.push(0);
    }
    let mut style_offsets = Vec::new();
    let mut style_data = Vec::new();
    if styled {
        style_offsets.extend_from_slice(&0u32.to_le_bytes());
        for field in [1, 0, 2, NO_STRING, NO_STRING, NO_STRING] {
            style_data.extend_from_slice(&field.to_le_bytes());
        }
    }
    let strings_start = 28 + offsets.len() + style_offsets.len();
    let styles_start = if styled { strings_start + string_data.len() } else { 0 };
    let mut pool = Vec::new();
    pool.extend_from_slice(&RESOURCE_STRING_POOL_TYPE.to_le_bytes());
    pool.extend_from_slice(&28u16.to_le_bytes());
    let size = strings_start + string_data.len() + style_data.len();
    let flags = if utf8 { UTF8_FLAG } else { 0 } | SORTED_FLAG;
    for field in [
        size,
        strings.len(),
        style_count,
        flags as usize,
        strings_start,
        styles_start,
    ] {
        pool.extend_from_slice(&(field as u32).to_le_bytes());
    }
    pool.extend(offsets);
    pool.extend(style_offsets);
    pool.extend(string_data);
    pool.extend(style_data);

    let mut out = vec![3, 0, 8, 0, 0, 0, 0, 0];
    out.extend(pool);
    if resource_map {
        out.extend_from_slice(&RESOURCE_XML_RESOURCE_MAP_TYPE.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&12u32.to_le_bytes());
        out.extend_from_slice(&LABEL.to_le_bytes());
    }
    let namespace = |kind: u16| {
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&kind.to_le_bytes());
        chunk.extend_from_slice(&16u16.to_le_bytes());
        for field in [24, 1, NO_STRING, 1, 2] {
            chunk.extend_from_slice(&field.to_le_bytes());
        }
        chunk
    };
    out.extend(namespace(RESOURCE_XML_START_NAMESPACE_TYPE));
    out.extend(start_element(1, 3, &[]));
    out.extend(start_element(2, 4, &[(2, 0, 5, TYPE_STRING, 5)]));
    out.extend(end_element(2, 4));
    out.extend(end_element(3, 3));
    out.extend(namespace(0x0101));
    let size = out.len() as u32;
    write_word(&mut out, 4, size);
    out
}

/// Checks the chunk layout (sizes add up to the file size, every size a
/// multiple of 4) and writes each element as a line, like
/// `2 <application http://...android:label(0x1010001)="Game"` and
/// `2 </application>`. Attribute names show the ID the resource map gives.
fn dump(data: &[u8]) -> Vec<String> {
    assert_eq!(read_word(data, 4), Some(data.len() as u32), "file size");
    let pool = read_string_pool(data, 8).expect("string pool");
    let text = |number: u32| pool.strings.get(number as usize).cloned().unwrap_or_default();
    let mut resource_ids = Vec::new();
    let mut lines = Vec::new();
    let mut at = 8;
    while at < data.len() {
        let (kind, header_size, size) = (
            read_half(data, at).unwrap(),
            read_half(data, at + 2).unwrap() as usize,
            read_word(data, at + 4).unwrap() as usize,
        );
        assert_eq!(size % 4, 0, "chunk at {at} has size {size}");
        let (line, body) = (read_word(data, at + 8).unwrap(), at + header_size);
        match kind {
            RESOURCE_XML_RESOURCE_MAP_TYPE => {
                resource_ids = (body..at + size)
                    .step_by(4)
                    .map(|i| read_word(data, i).unwrap())
                    .collect();
            }
            RESOURCE_XML_START_ELEMENT_TYPE => {
                let mut entry = format!("{line} <{}", text(read_word(data, body + 4).unwrap()));
                for i in 0..read_half(data, body + 12).unwrap() as usize {
                    let attribute = body + 20 + 20 * i;
                    let field = |offset| read_word(data, attribute + offset).unwrap();
                    let id = resource_ids.get(field(4) as usize).copied().unwrap_or(0);
                    let value = match data[attribute + 15] {
                        TYPE_STRING => {
                            assert_eq!(field(8), field(16), "raw value of a string attribute");
                            format!("{:?}", text(field(16)))
                        }
                        kind if field(8) == NO_STRING => format!("{kind:#x}/{}", field(16)),
                        kind => format!("{kind:#x}/{}(raw {:?})", field(16), text(field(8))),
                    };
                    entry += &format!(" {}:{}({id:#x})={value}", text(field(0)), text(field(4)));
                }
                lines.push(entry);
            }
            RESOURCE_XML_END_ELEMENT_TYPE => {
                lines.push(format!("{line} </{}>", text(read_word(data, body + 4).unwrap())))
            }
            _ => {}
        }
        at += size;
    }
    assert_eq!(at, data.len(), "chunks fill the file");
    lines
}

/// Adds the provider and checks the result against the input: old
/// strings keep their numbers, the pool keeps its encoding and loses its
/// sorted flag, and the only change to the tree is the provider right
/// inside `<application>` on the same line.
fn add_and_check(before: &[u8]) -> Vec<u8> {
    let after = add_provider(before, CLASS, AUTHORITY).unwrap();
    let (old_pool, new_pool) = (
        read_string_pool(before, 8).unwrap(),
        read_string_pool(&after, 8).unwrap(),
    );
    assert_eq!(new_pool.strings[..old_pool.strings.len()], old_pool.strings[..]);
    assert_eq!(new_pool.flags & UTF8_FLAG, old_pool.flags & UTF8_FLAG);
    assert_eq!(new_pool.flags & SORTED_FLAG, 0);

    let mut expected = dump(before);
    let application = expected.iter().position(|line| line.contains(" <application")).unwrap();
    let line = expected[application].split(' ').next().unwrap().to_string();
    let android = ANDROID_NAMESPACE;
    let provider = [
        format!("{line} <provider {android}:name(0x1010003)={CLASS:?} {android}:exported(0x1010010)=0x12/0"),
        format!(" {android}:authorities(0x1010018)={AUTHORITY:?} {android}:initOrder(0x101001a)=0x10/2147483647"),
    ]
    .concat();
    expected.splice(
        application + 1..application + 1,
        [provider, format!("{line} </provider>")],
    );
    assert_eq!(dump(&after), expected);
    // The in-place edits still find their attributes through the new map.
    assert_eq!(value(&after, INIT_ORDER), Some(i32::MAX as u32));
    after
}

#[test]
fn adds_provider_with_utf16_strings() {
    let after = add_and_check(&build_manifest(false, false, true));
    let pool = read_string_pool(&after, 8).unwrap();
    // "name" at 6 isn't in the map, so a new one was added.
    assert_eq!(
        pool.strings[7..],
        [
            "name",
            "exported",
            "authorities",
            "initOrder",
            "provider",
            CLASS,
            AUTHORITY
        ]
    );
    // Values reuse a string with the same text.
    let after = add_provider(&build_manifest(false, false, true), CLASS, "Game").unwrap();
    assert_eq!(read_string_pool(&after, 8).unwrap().strings.len(), 13);
    assert!(dump(&after)[2].contains("authorities(0x1010018)=\"Game\""));
}

#[test]
fn adds_provider_with_utf8_strings() {
    let after = add_and_check(&build_manifest(true, false, true));
    assert_ne!(read_string_pool(&after, 8).unwrap().flags & UTF8_FLAG, 0);
    // Long strings need two-byte lengths.
    let long = "x".repeat(300);
    let after = add_provider(&build_manifest(true, false, true), &long, AUTHORITY).unwrap();
    assert!(dump(&after)[2].contains(&long));
}

#[test]
fn keeps_styles() {
    for utf8 in [false, true] {
        let after = add_and_check(&build_manifest(utf8, true, true));
        let pool = read_string_pool(&after, 8).unwrap();
        assert_eq!(pool.style_count, 1);
        let style_offset = read_word(&after, 8 + pool.header_size + 4 * pool.strings.len()).unwrap() as usize;
        let span = 8 + pool.styles_start + style_offset;
        let fields: Vec<u32> = (0..6).map(|i| read_word(&after, span + 4 * i).unwrap()).collect();
        assert_eq!(fields, [1, 0, 2, NO_STRING, NO_STRING, NO_STRING]);
        assert_eq!(pool.styles_start % 4, 0);
        assert_eq!(8 + pool.size, 8 + pool.styles_start + 24);
    }
}

#[test]
fn creates_missing_resource_map() {
    let before = build_manifest(false, false, false);
    let after = add_and_check(&before);
    // The map comes right after the pool and reaches the last attribute name.
    let pool = read_string_pool(&after, 8).unwrap();
    let map = 8 + pool.size;
    assert_eq!(read_half(&after, map), Some(RESOURCE_XML_RESOURCE_MAP_TYPE));
    let entries: Vec<u32> = (0..11).map(|i| read_word(&after, map + 8 + 4 * i).unwrap()).collect();
    assert_eq!(entries, [0, 0, 0, 0, 0, 0, 0, NAME, EXPORTED, AUTHORITIES, INIT_ORDER]);
    assert_eq!(read_word(&after, map + 4), Some(8 + 4 * 11));
}

#[test]
fn adding_twice_changes_nothing() {
    for before in [
        build_manifest(true, true, true),
        include_bytes!("testdata/made-up-unity.axml").to_vec(),
    ] {
        let once = add_provider(&before, CLASS, AUTHORITY).unwrap();
        assert_eq!(add_provider(&once, CLASS, AUTHORITY).unwrap(), once);
        // A provider with another name is still added.
        assert_ne!(add_provider(&once, "com.arm32bridge.Other", AUTHORITY).unwrap(), once);
    }
}

#[test]
fn adds_provider_to_full_size_manifests() {
    let unity = include_bytes!("testdata/made-up-unity.axml");
    let classic = include_bytes!("testdata/made-up-classic.axml");
    for before in [&unity[..], &classic[..]] {
        let after = add_and_check(before);
        assert_eq!(value(&after, TARGET_SDK_VERSION), value(before, TARGET_SDK_VERSION));
        assert_eq!(value(&after, MIN_SDK_VERSION), value(before, MIN_SDK_VERSION));
    }
}

#[test]
fn reads_package_name() {
    let unity = include_bytes!("testdata/made-up-unity.axml");
    let classic = include_bytes!("testdata/made-up-classic.axml");
    assert_eq!(package_name(unity).as_deref(), Some("dev.braxten.testgame.unity"));
    assert_eq!(
        package_name(classic).as_deref(),
        Some("dev.braxten.testgame.classic.android.gplay")
    );
    assert_eq!(
        package_name(&add_provider(unity, CLASS, AUTHORITY).unwrap()),
        package_name(unity)
    );
    // The built manifest has no package attribute.
    assert_eq!(package_name(&build_manifest(true, false, true)), None);
    assert_eq!(package_name(b"<manifest/>"), None);
}
