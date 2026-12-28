//! Unit tests for binary `NIBArchive` parsing, struct decoding, and malformed archive rejection.
//!
//! Used by `cargo test` via `super::archive_tests`. Exercises `super::archive::{parse,
//! struct_fields, Value}` with synthetic archives built by `super::test_support` and optionally
//! checks local game storyboard nibs when present on disk.
//!
//! Main parts, in order: shared scene-archive fixtures (`scene_controller_nib`, `scene_view_nib`)
//! and reader tests covering value kinds, error handling, scene shapes, and local game files.

use super::archive::{parse, struct_fields, Value};
use super::test_support::{floats, text_of, Builder, Put};

/// Builds a storyboard scene controller nib shaped like Xcode's output.
///
/// Contains a `UIClassSwapper` controller with its view nib name, external objects table,
/// `UIProxyObject` placeholders, and storyboard/scene outlet connections.
pub(super) fn scene_controller_nib() -> Vec<u8> {
    let mut builder = Builder::new();
    let class_name = builder.string("NibTestSceneController");
    let original = builder.string("UIViewController");
    let view_nib = builder.string("Scene-1-view-2");
    let upstream = builder.string("UpstreamPlaceholder-1");
    let controller = builder.objects.len() + 1;
    let table = builder.list("NSDictionary", &[upstream, controller]);
    let swapped = builder.object(
        "UIClassSwapper",
        vec![
            ("UIExternalObjectsTableForViewLoading", Put::Ref(table)),
            ("UINibName", Put::Ref(view_nib)),
            ("UIWantsFullScreenLayout", Put::True),
            ("UIClassName", Put::Ref(class_name)),
            ("UIOriginalClassName", Put::Ref(original)),
        ],
    );
    assert_eq!(swapped, controller);
    let owner = builder.proxy("IBFilesOwner");
    let responder = builder.proxy("IBFirstResponder");
    let storyboard = builder.proxy("UIStoryboardPlaceholder");
    let storyboard_label = builder.string("storyboard");
    let scene_label = builder.string("sceneViewController");
    let outlet = |builder: &mut Builder, label: usize, source: usize, destination: usize| {
        builder.object(
            "UIRuntimeOutletConnection",
            vec![
                ("UILabel", Put::Ref(label)),
                ("UISource", Put::Ref(source)),
                ("UIDestination", Put::Ref(destination)),
            ],
        )
    };
    let to_storyboard = outlet(&mut builder, storyboard_label, controller, storyboard);
    let to_scene = outlet(&mut builder, scene_label, owner, controller);
    builder.standard_root(
        &[controller, responder, owner, storyboard],
        &[controller, responder, owner, storyboard],
        &[to_storyboard, to_scene],
    );
    builder.bytes()
}

/// Builds a storyboard view nib with subviews, fonts, colors, structs, outlets, and an action.
fn scene_view_nib() -> Vec<u8> {
    let mut builder = Builder::new();
    let owner = builder.proxy("IBFilesOwner");
    let responder = builder.proxy("IBFirstResponder");
    let helvetica = builder.string("Helvetica-Bold");
    let font = builder.object(
        "UIFont",
        vec![
            ("UIFontName", Put::Ref(helvetica)),
            ("UIFontPointSize", Put::F64(15.0)),
            ("UIFontTraits", Put::I8(2)),
            ("UISystemFont", Put::True),
        ],
    );
    let white = builder.object(
        "UIColor",
        vec![
            ("UIColorComponentCount", Put::I8(4)),
            ("UIRed", Put::F32(1.0)),
            ("UIGreen", Put::F32(1.0)),
            ("UIBlue", Put::F32(1.0)),
            ("UIAlpha", Put::F32(1.0)),
            ("NSRGB", Put::Data(b"1 1 1".to_vec())),
            ("NSColorSpace", Put::I8(2)),
        ],
    );
    let text = builder.object("NSMutableString", vec![("NS.bytes", Put::Data(b"Some words".to_vec()))]);
    let label = builder.object(
        "UILabel",
        vec![
            ("UIBounds", Put::Data(floats(6, &[0.0, 0.0, 440.0, 236.0]))),
            ("UICenter", Put::Data(floats(6, &[240.0, 118.0]))),
            ("UIAutoresizingMask", Put::I8(39)),
            ("UIText", Put::Ref(text)),
            ("UIFont", Put::Ref(font)),
            ("UITextColor", Put::Ref(white)),
            ("UIShadowOffset", Put::Data(floats(6, &[0.0, -1.0]))),
            ("UINumberOfLines", Put::I8(0)),
            ("UIMinimumScaleFactor", Put::F32(0.5)),
        ],
    );
    let picture_name = builder.string("made-up-picture.png");
    let picture = builder.object(
        "UIImageNibPlaceholder",
        vec![
            ("UIImageWidth", Put::F32(1.0)),
            ("UIImageHeight", Put::F32(1.0)),
            ("UIResourceName", Put::Ref(picture_name)),
        ],
    );
    let image_view = builder.object(
        "UIImageView",
        vec![
            ("UIBounds", Put::Data(floats(6, &[0.0, 0.0, 26.0, 23.0]))),
            ("UICenter", Put::Data(floats(6, &[183.0, 215.5]))),
            ("UIAlpha", Put::F32(0.8)),
            ("UIImage", Put::Ref(picture)),
        ],
    );
    let normal_state = builder.object("NSNumber", vec![("NS.intval", Put::I8(0))]);
    let title = builder.string("Done");
    let content = builder.object(
        "UIButtonContent",
        vec![("UITitle", Put::Ref(title)), ("UITitleColor", Put::Ref(white))],
    );
    let states = builder.list("NSMutableDictionary", &[normal_state, content]);
    let button = builder.object(
        "UIButton",
        vec![
            ("UIBounds", Put::Data(floats(6, &[0.0, 0.0, 83.0, 38.0]))),
            ("UICenter", Put::Data(floats(6, &[240.5, 295.0]))),
            ("UIButtonStatefulContent", Put::Ref(states)),
            ("UIFont", Put::Ref(font)),
            ("UITitleShadowOffset", Put::Data(floats(6, &[1.0, 1.0]))),
        ],
    );
    let subviews = builder.list("NSMutableArray", &[label, image_view, button]);
    let view = builder.object(
        "UIView",
        vec![
            ("UIBounds", Put::Data(floats(6, &[0.0, 0.0, 480.0, 320.0]))),
            ("UICenter", Put::Data(floats(6, &[240.0, 160.0]))),
            ("UISubviews", Put::Ref(subviews)),
            ("UIBackgroundColor", Put::Ref(white)),
            ("UIOpaque", Put::True),
            ("UIAutoresizingMask", Put::I8(36)),
        ],
    );
    let view_label = builder.string("view");
    let text_label = builder.string("textLabel");
    let done = builder.string("done:");
    let mut connections = Vec::new();
    for (label_name, destination) in [(view_label, view), (text_label, label)] {
        connections.push(builder.object(
            "UIRuntimeOutletConnection",
            vec![
                ("UILabel", Put::Ref(label_name)),
                ("UISource", Put::Ref(owner)),
                ("UIDestination", Put::Ref(destination)),
            ],
        ));
    }
    connections.push(builder.object(
        "UIRuntimeEventConnection",
        vec![
            ("UILabel", Put::Ref(done)),
            ("UISource", Put::Ref(button)),
            ("UIDestination", Put::Ref(owner)),
            ("UIEventMask", Put::I8(64)),
        ],
    ));
    builder.standard_root(
        &[view, owner, responder, label, image_view, button],
        &[view, owner, responder],
        &connections,
    );
    builder.bytes()
}

#[own_test]
fn nib_reader_reads_every_value_kind() {
    let mut builder = Builder::new();
    let thing = builder.object_with_fallbacks("NibTestThing", &["UIView"], vec![("name", Put::Data(b"x".to_vec()))]);
    builder.root(vec![
        ("small", Put::I8(-5)),
        ("medium", Put::I16(300)),
        ("large", Put::I32(-70000)),
        ("huge", Put::I64(1 << 40)),
        ("no", Put::False),
        ("yes", Put::True),
        ("single", Put::F32(1.5)),
        ("double", Put::F64(2.25)),
        ("UICenter", Put::Data(floats(6, &[1.0, 2.0]))),
        ("nothing", Put::Nil),
        ("thing", Put::Ref(thing)),
    ]);
    let archive = parse(&builder.bytes()).expect("archive reads");
    assert_eq!(archive.objects.len(), 2);
    assert_eq!(archive.value(0, "small"), Some(&Value::Integer(-5)));
    assert_eq!(archive.value(0, "medium"), Some(&Value::Integer(300)));
    assert_eq!(archive.value(0, "large"), Some(&Value::Integer(-70000)));
    assert_eq!(archive.value(0, "huge"), Some(&Value::Integer(1 << 40)));
    assert_eq!(archive.value(0, "no"), Some(&Value::Bool(false)));
    assert_eq!(archive.value(0, "yes"), Some(&Value::Bool(true)));
    assert_eq!(archive.value(0, "single"), Some(&Value::Float(1.5)));
    assert_eq!(archive.value(0, "double"), Some(&Value::Double(2.25)));
    assert_eq!(archive.value(0, "nothing"), Some(&Value::Nil));
    assert_eq!(archive.value(0, "thing"), Some(&Value::Object(1)));
    assert_eq!(archive.value(0, "missing"), None);
    assert_eq!(archive.class_name(0), "NSObject");
    assert_eq!(archive.class_name(1), "NibTestThing");
    let class = &archive.classes[archive.objects[1].class];
    let fallbacks: Vec<&str> = class
        .fallbacks
        .iter()
        .map(|&fallback| archive.classes[fallback].name.as_str())
        .collect();
    assert_eq!(fallbacks, ["UIView"]);
    let Some(Value::Data(center)) = archive.value(0, "UICenter") else {
        panic!("UICenter is data")
    };
    assert_eq!(struct_fields(center), Some(vec![1.0, 2.0]));
    // Marker 7: 64-bit floats.
    let mut doubles = vec![7];
    doubles.extend(3.5f64.to_le_bytes());
    doubles.extend((-1.0f64).to_le_bytes());
    assert_eq!(struct_fields(&doubles), Some(vec![3.5, -1.0]));
    assert_eq!(struct_fields(&[9, 0, 0]), None);
    assert_eq!(struct_fields(&[6, 0, 0]), None, "not a whole number of fields");
}

#[own_test]
fn nib_reader_rejects_damaged_archives() {
    let mut builder = Builder::new();
    let name = builder.string("hello");
    builder.root(vec![("name", Put::Ref(name))]);
    let good = builder.bytes();
    assert!(parse(&good).is_ok());
    let mut wrong_magic = good.clone();
    wrong_magic[0] = b'X';
    assert!(parse(&wrong_magic).is_err());
    assert!(parse(&good[..good.len() - 3]).is_err());
    assert!(parse(&good[..20]).is_err());
    let mut broken = Builder::new();
    broken.root(vec![("name", Put::Ref(99))]);
    assert!(
        parse(&broken.bytes()).is_err(),
        "a reference past the last object is refused"
    );
}

#[own_test]
fn nib_reader_reads_scene_controller_nib() {
    let archive = parse(&scene_controller_nib()).expect("scene nib reads");
    for key in [
        "UINibTopLevelObjectsKey",
        "UINibObjectsKey",
        "UINibConnectionsKey",
        "UINibVisibleWindowsKey",
    ] {
        assert!(
            matches!(archive.value(0, key), Some(Value::Object(_))),
            "root has {key}"
        );
    }
    let Some(&Value::Object(top)) = archive.value(0, "UINibTopLevelObjectsKey") else {
        unreachable!()
    };
    let controller = archive.items(top)[0];
    assert_eq!(archive.class_name(controller), "UIClassSwapper");
    assert_eq!(
        text_of(&archive, archive.value(controller, "UIClassName")),
        "NibTestSceneController"
    );
    assert_eq!(
        text_of(&archive, archive.value(controller, "UIOriginalClassName")),
        "UIViewController"
    );
    assert_eq!(
        text_of(&archive, archive.value(controller, "UINibName")),
        "Scene-1-view-2"
    );
    assert_eq!(
        archive.value(controller, "UIWantsFullScreenLayout"),
        Some(&Value::Bool(true))
    );
    // The table refers back to the controller itself.
    let Some(&Value::Object(table)) = archive.value(controller, "UIExternalObjectsTableForViewLoading") else {
        unreachable!()
    };
    assert_eq!(archive.items(table)[1], controller);
}

/// Positions and sizes are stored as data with 32-bit floats.
#[own_test]
fn nib_reader_reads_scene_view_nib() {
    let archive = parse(&scene_view_nib()).expect("view nib reads");
    let Some(&Value::Object(top)) = archive.value(0, "UINibTopLevelObjectsKey") else {
        unreachable!()
    };
    let view = archive.items(top)[0];
    assert_eq!(archive.class_name(view), "UIView");
    let fields = |object: usize, key: &str| match archive.value(object, key) {
        Some(Value::Data(bytes)) => struct_fields(bytes).unwrap(),
        other => panic!("{key} is {other:?}"),
    };
    assert_eq!(fields(view, "UIBounds"), [0.0, 0.0, 480.0, 320.0]);
    assert_eq!(fields(view, "UICenter"), [240.0, 160.0]);
    assert_eq!(archive.value(view, "UIAutoresizingMask"), Some(&Value::Integer(36)));
    let Some(&Value::Object(subviews)) = archive.value(view, "UISubviews") else {
        unreachable!()
    };
    let [label, image_view, button] = archive.items(subviews)[..] else {
        panic!("three subviews")
    };
    assert_eq!(archive.class_name(label), "UILabel");
    assert_eq!(fields(label, "UIShadowOffset"), [0.0, -1.0]);
    assert_eq!(text_of(&archive, archive.value(label, "UIText")), "Some words");
    let Some(&Value::Object(font)) = archive.value(label, "UIFont") else {
        unreachable!()
    };
    assert_eq!(archive.value(font, "UIFontPointSize"), Some(&Value::Double(15.0)));
    assert_eq!(archive.value(image_view, "UIAlpha"), Some(&Value::Float(0.8)));
    let Some(&Value::Object(picture)) = archive.value(image_view, "UIImage") else {
        unreachable!()
    };
    assert_eq!(archive.class_name(picture), "UIImageNibPlaceholder");
    let Some(&Value::Object(states)) = archive.value(button, "UIButtonStatefulContent") else {
        unreachable!()
    };
    let [state, content] = archive.items(states)[..] else {
        panic!("one state and its content")
    };
    assert_eq!(archive.value(state, "NS.intval"), Some(&Value::Integer(0)));
    assert_eq!(text_of(&archive, archive.value(content, "UITitle")), "Done");
}

/// Checks real storyboard nibs from a local game copy when present on this computer.
#[own_test]
fn nib_reader_reads_the_local_game_nibs_when_present() {
    let folder = "/home/braxtenchenay/.cache/ipa-inspect/dungeon-plunder/Payload/Dungeon Plunder.app/en.lproj/MainStoryboard_iPhone.storyboardc";
    let Ok(entries) = std::fs::read_dir(folder) else {
        eprintln!("skipped: no game folder at {folder}");
        return;
    };
    let mut read = 0;
    for path in entries
        .filter_map(|entry| entry.ok().map(|item| item.path()))
        .filter(|candidate| candidate.extension().is_some_and(|extension| extension == "nib"))
    {
        let archive =
            parse(&std::fs::read(&path).unwrap()).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        assert!(
            matches!(archive.value(0, "UINibObjectsKey"), Some(Value::Object(_))),
            "{}",
            path.display()
        );
        for (key, value) in (0..archive.objects.len()).flat_map(|object| archive.entries(object).collect::<Vec<_>>()) {
            if let (true, Value::Data(bytes)) = (["UIBounds", "UICenter", "UIShadowOffset"].contains(&key), value) {
                assert!(struct_fields(bytes).is_some(), "{}: {key}", path.display());
            }
        }
        read += 1;
    }
    assert!(read > 0, "the game folder has nibs");
}
