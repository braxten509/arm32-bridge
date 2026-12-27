//! Remaining PhotosUI classes: `PHLivePhotoView`, `PHPickerAspectRatio`, `PHPickerSearchText`, `PHSharedAlbumCreationResult`, `PHSharedAlbumCustomizationViewController`, and `PHPhotoLibrary` limited-library picker methods.
//!
//! Used by `super::register`. Uses `core_data::string`, `graphics::geometry`, `shared::{counted,
//! described, object, properties}`, `apple_objects::runtime`, and `loader::symbols`.
//!
//! Main parts, in order: class tables, `register`, `PHLivePhotoView` playback/rect methods,
//! `PHPickerAspectRatio`, and `PHPhotoLibrary` limited-library picker handlers.

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, extend, Answer, Described, Kind, Told, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const PHOTOS_UI_ERROR_DOMAIN: &str = "PHPhotosUIErrorDomain";

const CLASSES: &[Described] = &[
    Described {
        name: "PHLivePhotoView",
        parent: "UIView",
        properties: &[
            ("delegate", Kind::Weak),
            ("livePhoto", Kind::Strong),
            ("muted", Kind::Flag(false)),
            ("audioVolume", Kind::Single(1.0)),
            ("livePhotoBadgeView", Kind::Strong),
            ("playbackGestureRecognizer", Kind::Strong),
        ],
        of_class: &[("livePhotoBadgeImageWithOptions:", Answer::Nothing)],
        of_object: &[
            ("startPlaybackWithStyle:", Answer::Nothing),
            ("stopPlayback", Answer::Nothing),
            ("stopPlaybackAnimated:", Answer::Nothing),
        ],
    },
    Described {
        name: "PHPickerAspectRatio",
        properties: &[("aspectRatio", Kind::Real(1.0))],
        of_object: &[("initWithAspectRatio:", Answer::Fill(&["aspectRatio"]))],
        ..BARE
    },
    Described {
        name: "PHPickerSearchText",
        properties: &[("text", Kind::Copied), ("prefersAutomaticFocus", Kind::Flag(false))],
        of_object: &[
            ("initWithString:", Answer::Fill(&["text"])),
            ("initWithPhotoSearchSuggestion:", Answer::Itself),
        ],
        ..BARE
    },
    Described {
        name: "PHSharedAlbumCreationResult",
        properties: &[("albumIdentifier", Kind::Copied), ("albumURL", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "PHSharedAlbumCustomizationViewController",
        parent: "UIViewController",
        properties: &[
            ("albumIdentifier", Kind::Copied),
            ("photoLibrary", Kind::Strong),
            ("delegate", Kind::Weak),
        ],
        of_object: &[(
            "initWithAlbumIdentifier:photoLibrary:",
            Answer::Fill(&["albumIdentifier", "photoLibrary"]),
        )],
        ..BARE
    },
];

const EXTEND_PICKER: &[Described] = &[
    Described {
        name: "PHPickerConfiguration",
        properties: &[("aspectRatio", Kind::Copied), ("searchText", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "PHPickerUpdateConfiguration",
        properties: &[("searchText", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "PHSharedAlbumCreationViewController",
        properties: &[("creationResult", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "PHPhotoLibrary",
        of_object: &[
            ("presentLimitedLibraryPickerFromViewController:", Answer::Nothing),
            (
                "presentLimitedLibraryPickerFromViewController:completionHandler:",
                Answer::Tell(1, &[Told::EmptyList]),
            ),
        ],
        ..BARE
    },
];

/// Registers remaining PhotosUI classes, symbols, and category methods.
pub(super) fn register(registry: &mut Registry) {
    registry.data("PHPhotosUIErrorDomain", leak(string::make(PHOTOS_UI_ERROR_DOMAIN)));
    describe(CLASSES);
    extend(EXTEND_PICKER);

    let live_view = runtime::class_named("PHLivePhotoView");
    methods(
        live_view,
        &[
            ("contentsRect", live_view_contents_rect as usize),
            ("setContentsRect:", live_view_set_contents_rect as usize),
            ("startPlaybackWithStyle:", live_view_start_playback as usize),
            ("stopPlayback", live_view_stop_playback as usize),
            ("stopPlaybackAnimated:", live_view_stop_playback_animated as usize),
        ],
    );

    let aspect = runtime::class_named("PHPickerAspectRatio");
    class_methods(aspect, &[("deviceAspectRatio", device_aspect_ratio as usize)]);

    let customize = runtime::class_named("PHSharedAlbumCustomizationViewController");
    methods(customize, &[("gamebridgeAnswerShown", close_controller as usize)]);
}

extern "C" fn live_view_contents_rect(this: Id, _: Sel) -> Rect {
    let read = |key, fallback| property_get(this, key).map_or(fallback, f64::from_bits);
    Rect {
        origin: Point {
            x: read("contentsRectX", 0.0),
            y: read("contentsRectY", 0.0),
        },
        size: Size {
            width: read("contentsRectW", 1.0),
            height: read("contentsRectH", 1.0),
        },
    }
}

extern "C" fn live_view_set_contents_rect(this: Id, _: Sel, rect: Rect) {
    property_set(this, "contentsRectX", rect.origin.x.to_bits());
    property_set(this, "contentsRectY", rect.origin.y.to_bits());
    property_set(this, "contentsRectW", rect.size.width.to_bits());
    property_set(this, "contentsRectH", rect.size.height.to_bits());
}

extern "C" fn live_view_start_playback(this: Id, _: Sel, style: isize) {
    let live_photo = property_get(this, "livePhoto").unwrap_or(0) as Id;
    if live_photo == 0 || style == 0 {
        return;
    }
    if property_get(this, "isPlaying").unwrap_or(0) != 0 {
        return;
    }
    let delegate = property_get(this, "delegate").unwrap_or(0) as Id;
    if delegate != 0
        && runtime::responds(delegate, "livePhotoView:canBeginPlaybackWithStyle:")
        && runtime::send(
            delegate,
            "livePhotoView:canBeginPlaybackWithStyle:",
            &[this, style as usize],
        ) & 0xFF
            == 0
    {
        return;
    }
    property_set(this, "isPlaying", 1);
    property_set(this, "playingStyle", style as u64);
    if delegate != 0 && runtime::responds(delegate, "livePhotoView:willBeginPlaybackWithStyle:") {
        runtime::send(
            delegate,
            "livePhotoView:willBeginPlaybackWithStyle:",
            &[this, style as usize],
        );
    }
}

extern "C" fn live_view_stop_playback(this: Id, _: Sel) {
    if property_get(this, "isPlaying").unwrap_or(0) == 0 {
        return;
    }
    let style = property_get(this, "playingStyle").unwrap_or(0) as usize;
    property_set(this, "isPlaying", 0);
    property_set(this, "playingStyle", 0);
    let delegate = property_get(this, "delegate").unwrap_or(0) as Id;
    if delegate != 0 && runtime::responds(delegate, "livePhotoView:didEndPlaybackWithStyle:") {
        runtime::send(delegate, "livePhotoView:didEndPlaybackWithStyle:", &[this, style]);
    }
}

extern "C" fn live_view_stop_playback_animated(this: Id, selector: Sel, _animated: u8) {
    live_view_stop_playback(this, selector);
}

extern "C" fn device_aspect_ratio(class: Class, _: Sel) -> Id {
    let object = counted::autorelease(runtime::alloc_instance(class));
    property_set(object, "aspectRatio", (9.0f64 / 19.5).to_bits());
    object
}

extern "C" fn close_controller(this: Id, _: Sel) {
    runtime::send(this, "dismissViewControllerAnimated:completion:", &[1, 0]);
}
