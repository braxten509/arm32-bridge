//! Unit tests for `UIImage`, `UIImageView`, and `UIColor`.
//!
//! Covers 32-bit selector table rows for `UIImageView` animations, copied animation arrays,
//! named `UIColor` values, resizable/stretchable image cap insets, nine-patch slicing, and
//! backing-pixel lifetime after source image release.
//!
//! Uses `super::{image, view}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::{drawing, geometry, png}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, `crate::iphone_32bit::objects::selectors`, and `crate::loader::run`.
//!
//! Main parts, in order: `UIImageView` animation tests, named `UIColor` checks, and `UIImage`
//! cap-inset and lifetime tests.

use std::sync::Once;

use super::image::{image_from_path, image_info, image_points, make_image, ImageInfo};
use super::view::send_rect;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{self, Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::png;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::iphone_32bit::objects::selectors::FrameworkSelectors;
use crate::loader::run;

/// Checks 32-bit selector table encodings for `UIImageView` animations and `CAShapeLayer` dash phase.
#[test]
fn image_view_animation_and_dash_phase_selectors_have_32_bit_rows() {
    let table = FrameworkSelectors::builtin();
    let image_view = |class: &str| class == "UIImageView";
    for (selector, encoding) in [
        ("animationImages", "@@:"),
        ("setAnimationImages:", "v@:@"),
        ("highlightedAnimationImages", "@@:"),
        ("setHighlightedAnimationImages:", "v@:@"),
        ("animationDuration", "d@:"),
        ("setAnimationDuration:", "v@:d"),
        ("animationRepeatCount", "i@:"),
        ("setAnimationRepeatCount:", "v@:i"),
        ("startAnimating", "v@:"),
        ("stopAnimating", "v@:"),
        ("isAnimating", "c@:"),
        ("lineDashPhase", "f@:"),
        ("setLineDashPhase:", "v@:f"),
    ] {
        let row = table.get_for(selector, image_view).map(|row| row.encoding);
        assert_eq!(row, Some(encoding), "{selector}");
    }
    let view_class = table.get_for("setAnimationRepeatCount:", |_| false).unwrap();
    assert!(
        view_class.real_float && view_class.encoding == "v@:f",
        "UIView's class method keeps its C float"
    );
}

/// Checks that `animationImages` and `highlightedAnimationImages` copy their array on set.
#[test]
fn image_view_animation_lists_are_copied() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let view = runtime::send(runtime::class_named("UIImageView"), "alloc", &[]);
    send_rect(view, "initWithFrame:", Rect::new(0.0, 0.0, 4.0, 4.0));
    for (set, get) in [
        ("setAnimationImages:", "animationImages"),
        ("setHighlightedAnimationImages:", "highlightedAnimationImages"),
    ] {
        let list = runtime::send(runtime::class_named("NSMutableArray"), "array", &[]);
        runtime::send(list, "addObject:", &[string::make("one")]);
        runtime::send(view, set, &[list]);
        runtime::send(list, "addObject:", &[string::make("two")]);
        assert_eq!(
            collections::array_items(runtime::send(view, get, &[])).len(),
            1,
            "{get} kept the game's array"
        );
    }
}

/// Checks that every named `UIColor` constructor matches Apple's RGBA values and has a 32-bit row.
#[test]
fn every_named_colour_has_apples_value() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let (third, two_thirds) = (1.0 / 3.0, 2.0 / 3.0);
    let named: [(&str, [f64; 4]); 15] = [
        ("blackColor", [0.0, 0.0, 0.0, 1.0]),
        ("darkGrayColor", [third, third, third, 1.0]),
        ("lightGrayColor", [two_thirds, two_thirds, two_thirds, 1.0]),
        ("whiteColor", [1.0, 1.0, 1.0, 1.0]),
        ("grayColor", [0.5, 0.5, 0.5, 1.0]),
        ("redColor", [1.0, 0.0, 0.0, 1.0]),
        ("greenColor", [0.0, 1.0, 0.0, 1.0]),
        ("blueColor", [0.0, 0.0, 1.0, 1.0]),
        ("cyanColor", [0.0, 1.0, 1.0, 1.0]),
        ("yellowColor", [1.0, 1.0, 0.0, 1.0]),
        ("magentaColor", [1.0, 0.0, 1.0, 1.0]),
        ("orangeColor", [1.0, 0.5, 0.0, 1.0]),
        ("purpleColor", [0.5, 0.0, 0.5, 1.0]),
        ("brownColor", [0.6, 0.4, 0.2, 1.0]),
        ("clearColor", [0.0, 0.0, 0.0, 0.0]),
    ];
    let class = runtime::class_named("UIColor");
    let table = FrameworkSelectors::builtin();
    for (name, rgba) in named {
        assert!(runtime::responds(class, name), "+[UIColor {name}] is missing");
        assert!(table.get(name).is_some(), "no framework_selectors.tsv row for {name}");
        let got = drawing::color_rgba(runtime::send(class, name, &[])).unwrap();
        assert!(
            got.iter()
                .zip(rgba)
                .all(|(first, second)| (first - second).abs() < 1e-9),
            "{name}: {got:?}, Apple's is {rgba:?}"
        );
    }
}

/// Checks resizable and legacy stretchable image copies, cap insets, and nine-patch slices.
#[test]
fn resizable_images_keep_the_picture_and_their_caps() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let folder = std::env::temp_dir().join(format!("gamebridge-resizable-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("button.png");
    // 6x4, each column its own red (0, 40, ... 200).
    let pixels: Vec<u8> = (0..6 * 4).flat_map(|i| [(i % 6) as u8 * 40, 0, 0, 255]).collect();
    std::fs::write(&path, png::encode(6, 4, &pixels, false)).unwrap();
    let image = image_from_path(&path.to_string_lossy());
    assert_ne!(image, 0);
    let selector = runtime::sel("resizableImageWithCapInsets:");
    let implementation = runtime::imp_for(image, selector).expect("-[UIImage resizableImageWithCapInsets:] is missing");
    let resizable: extern "C" fn(Id, Sel, f64, f64, f64, f64) -> Id = unsafe { std::mem::transmute(implementation) };
    let stretched = resizable(image, selector, 1.0, 2.0, 1.0, 2.0);
    assert!(stretched != 0 && stretched != image);
    assert_eq!(
        image_points(stretched),
        Size {
            width: 6.0,
            height: 4.0
        }
    );
    assert_eq!(
        image_info(stretched).map(|info| info.path.clone()),
        Some(path.to_string_lossy().into_owned())
    );
    assert_eq!(image_info(stretched).unwrap().caps, Some([1.0, 2.0, 1.0, 2.0]));
    assert_eq!(image_info(image).unwrap().caps, None);
    let selector = runtime::sel("resizableImageWithCapInsets:resizingMode:");
    let implementation =
        runtime::imp_for(image, selector).expect("-[UIImage resizableImageWithCapInsets:resizingMode:] is missing");
    let with_mode: extern "C" fn(Id, Sel, f64, f64, f64, f64, isize) -> Id =
        unsafe { std::mem::transmute(implementation) };
    assert_eq!(
        image_info(with_mode(image, selector, 1.0, 1.0, 1.0, 1.0, 1))
            .unwrap()
            .caps,
        Some([1.0; 4])
    );
    // UIImageResizingModeTile 0, Stretch 1.
    let tiles = |mode| {
        image_info(with_mode(image, selector, 1.0, 1.0, 1.0, 1.0, mode))
            .unwrap()
            .tile
    };
    assert_eq!((tiles(0), tiles(1)), (true, false));
    let selector = runtime::sel("stretchableImageWithLeftCapWidth:topCapHeight:");
    let implementation = runtime::imp_for(image, selector)
        .expect("-[UIImage stretchableImageWithLeftCapWidth:topCapHeight:] is missing");
    let stretchable: extern "C" fn(Id, Sel, isize, isize) -> Id = unsafe { std::mem::transmute(implementation) };
    let old_style = stretchable(image, selector, 2, 1);
    assert_eq!(image_info(old_style).unwrap().caps, Some([1.0, 2.0, 2.0, 3.0]));
    assert_eq!(
        (
            runtime::send(old_style, "leftCapWidth", &[]),
            runtime::send(old_style, "topCapHeight", &[])
        ),
        (2, 1)
    );
    // No left cap: stretched whole across.
    assert_eq!(
        image_info(stretchable(image, selector, 0, 1)).unwrap().caps,
        Some([1.0, 0.0, 2.0, 0.0])
    );
    // The parts: corners 2x1, the middle 2x2 holding columns 2 and 3.
    let mut parts = Vec::new();
    for _ in 0..500 {
        parts = (0..9)
            .map(|part_index| drawing::picture_part_file(stretched, part_index))
            .collect();
        if parts.iter().all(|part| part.is_some()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let read = |part_index: usize| {
        ::image::open(parts[part_index].as_ref().expect("part file made"))
            .unwrap()
            .to_rgba8()
    };
    let sizes: Vec<(u32, u32)> = (0..9).map(|part_index| read(part_index).dimensions()).collect();
    assert_eq!(
        sizes,
        [(2, 1), (2, 1), (2, 1), (2, 2), (2, 2), (2, 2), (2, 1), (2, 1), (2, 1)]
    );
    let middle = read(4);
    assert_eq!((middle.get_pixel(0, 0)[0], middle.get_pixel(1, 1)[0]), (80, 120));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn resizable_copies_reuse_the_sources_file_bytes_and_pixels() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let folder = std::env::temp_dir().join(format!("gamebridge-cap-reuse-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let selector = runtime::sel("resizableImageWithCapInsets:");
    for source_decoded in [false, true] {
        let path = folder.join(format!("{source_decoded}.png"));
        let pixels: Vec<u8> = (0..6 * 4).flat_map(|i| [(i % 6) as u8 * 40, 0, 0, 255]).collect();
        std::fs::write(&path, png::encode(6, 4, &pixels, false)).unwrap();
        let source = image_from_path(&path.to_string_lossy());
        assert_ne!(source, 0);
        let source_cg = if source_decoded { drawing::image_cg(source) } else { 0 };
        std::fs::remove_file(&path).unwrap();
        let implementation =
            runtime::imp_for(source, selector).expect("-[UIImage resizableImageWithCapInsets:] is missing");
        let resizable: extern "C" fn(Id, Sel, f64, f64, f64, f64) -> Id =
            unsafe { std::mem::transmute(implementation) };
        let copy = resizable(source, selector, 1.0, 2.0, 1.0, 2.0);
        assert_ne!(copy, 0);
        counted::release(source);
        let copy_cg = drawing::image_cg(copy);
        assert_ne!(copy_cg, 0, "source_decoded={source_decoded}");
        assert_eq!(
            drawing::straight_pixels(copy_cg).map(|pixels| pixels.len()),
            Some(6 * 4 * 4)
        );
        if source_decoded {
            assert_eq!(copy_cg, source_cg);
        }
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Checks that retained stretchable image copies outlive their file or in-memory source image.
#[test]
fn stretchable_copies_outlive_their_source() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let selector = runtime::sel("resizableImageWithCapInsets:");
    let stretch = |image: Id| {
        let implementation = runtime::imp_for(image, selector).unwrap();
        let resizable: extern "C" fn(Id, Sel, f64, f64, f64, f64) -> Id =
            unsafe { std::mem::transmute(implementation) };
        counted::retain(resizable(image, selector, 2.0, 2.0, 2.0, 2.0))
    };
    // From a file.
    let source = make_image(ImageInfo {
        path: "/nowhere/frame.png".into(),
        pixels: (8, 8),
        scale: 1.0,
        ..Default::default()
    });
    let stretched = stretch(source);
    counted::release(source);
    assert_eq!(counted::count(source), None, "the source is gone");
    assert!(counted::count(stretched).is_some(), "the copy is still alive");
    assert_eq!(
        image_info(stretched).map(|info| (info.path.as_str(), info.caps)),
        Some(("/nowhere/frame.png", Some([2.0; 4])))
    );
    // Made in memory: the copy keeps the pixels.
    let bitmap = Bitmap {
        width: 8,
        height: 6,
        bits_per_pixel: 32,
        bytes_per_row: 32,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data: vec![255; 8 * 6 * 4],
    };
    let pixels = drawing::make_image(bitmap);
    let source = runtime::send(
        runtime::send(runtime::class_named("UIImage"), "alloc", &[]),
        "initWithCGImage:",
        &[pixels],
    );
    counted::release(pixels);
    let stretched = stretch(source);
    counted::release(source);
    assert_eq!(counted::count(source), None, "the source is gone");
    let kept = drawing::image_cg(stretched);
    assert!(
        kept != 0 && counted::count(kept).is_some(),
        "the copy still holds the pixels"
    );
    assert_eq!(
        image_points(stretched),
        Size {
            width: 8.0,
            height: 6.0
        }
    );
}
