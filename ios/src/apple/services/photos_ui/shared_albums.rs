//! The screens that make or post to iCloud shared albums, which close themselves: there is no iCloud.
//!
//! Used by `super::register`. Uses `crate::apple::shared`.
//!
//! Main parts, in order: the classes' table, `register`, and closing.

use crate::apple::shared::described::{describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASSES: &[Described] = &[
    Described {
        name: "PHSharedAlbumCreationConfiguration",
        properties: &[
            ("photoLibrary", Kind::Strong),
            ("defaultTitle", Kind::Copied),
            ("defaultPolicy", Kind::Whole(0)),
        ],
        of_object: &[("initWithPhotoLibrary:", Answer::Fill(&["photoLibrary"]))],
        ..BARE
    },
    Described {
        name: "PHSharedAlbumCreationViewController",
        parent: "UIViewController",
        properties: &[("configuration", Kind::Copied), ("delegate", Kind::Weak)],
        of_object: &[("initWithConfiguration:", Answer::Fill(&["configuration"]))],
        ..BARE
    },
    Described {
        name: "PHSharedAlbumPostingViewController",
        parent: "UIViewController",
        properties: &[
            ("items", Kind::Copied),
            ("defaultAlbumIdentifier", Kind::Copied),
            ("photoLibrary", Kind::Strong),
            ("delegate", Kind::Weak),
        ],
        of_object: &[(
            "initWithItems:defaultAlbumIdentifier:photoLibrary:",
            Answer::Fill(&["items", "defaultAlbumIdentifier", "photoLibrary"]),
        )],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    for class in [
        "PHSharedAlbumCreationViewController",
        "PHSharedAlbumPostingViewController",
    ] {
        methods(
            runtime::class_named(class),
            &[("gamebridgeAnswerShown", close as usize)],
        );
    }
}

/// As if the player closed the screen at once.
extern "C" fn close(this: Id, _: Sel) {
    runtime::send(this, "dismissViewControllerAnimated:completion:", &[1, 0]);
}
