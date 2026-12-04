//! Stand-ins for Apple's Foundation and UIKit classes.

pub use crate::apple::audio::audio_file as audiofile;
pub use crate::apple::audio::audio_queue as audioqueue;
pub use crate::apple::audio::extended_audio_file as extaudiofile;
pub use crate::apple::audio::{openal, resample, sound};
pub use crate::apple::core_data::core_foundation as cfbridge;
pub use crate::apple::core_data::run_loop as runloop;
pub use crate::apple::core_data::security_key as seckey;
pub use crate::apple::core_data::{
    attributed, changes, coalesced, collections, crypto, data, dates, exception, files, foundation, invocation, json,
    keychain, locks, numbers, operations, plist, predicate, progress, regex, scanner, sqlite, string, workers, xml,
};
pub use crate::apple::graphics::drawing as graphics;
pub use crate::apple::graphics::opengl as gl;
pub use crate::apple::graphics::{
    animation, bezier, eagl, frame_slots, geometry, layers, pictures, png, pvrtc, texture_cache, vsync,
};
pub use crate::apple::media::core_video as corevideo;
pub use crate::apple::media::video_assets as avasset;
pub use crate::apple::media::{media, photos, web};
pub use crate::apple::services::contacts as addressbook;
pub use crate::apple::services::extras as misc;
pub use crate::apple::services::game_center as gamekit;
pub use crate::apple::services::small_classes as smallclasses;
pub use crate::apple::services::store_kit as storekit;
pub use crate::apple::services::{app, paths, services, system, unavailable};
pub use crate::apple::shared::{counted, object};

pub mod controls;
pub mod gestures;
pub mod nib;
pub mod pickers;
pub mod storyboard;
pub mod tables;
pub mod touch;
pub mod typing;
pub mod uikit;

use crate::symbols::Registry;

pub fn register(r: &mut Registry) {
    object::define(r);
    object::define_proxy();
    string::register(r);
    addressbook::register(r);
    attributed::register(r);
    collections::register(r);
    data::register(r);
    plist::register(r);
    misc::register(r);
    object::register_collection_coding();
    predicate::register(r);
    foundation::register(r);
    app::register(r);
    uikit::register(r);
    layers::register();
    animation::register(r);
    controls::register(r);
    pickers::register();
    progress::register(r);
    typing::register(r);
    tables::register(r);
    nib::register(r);
    unavailable::register(r);
    storyboard::register(r);
    graphics::register(r);
    bezier::register();
    runloop::register(r);
    media::register(r);
    keychain::register(r);
    seckey::register(r);
    gl::register(r);
    eagl::register(r);
    files::register(r);
    services::register(r);
    web::register(r);
    xml::register(r);
    sqlite::register(r);
    regex::register(r);
    locks::register(r);
    crypto::register(r);
    json::register(r);
    system::register(r);
    touch::register(r);
    gestures::register();
    sound::register(r);
    gamekit::register(r);
    openal::register(r);
    storekit::register(r);
    dates::register(r);
    numbers::register(r);
    scanner::register(r);
    cfbridge::register(r);
    invocation::register(r);
    operations::register(r);
    smallclasses::register(r);
    exception::register(r);
    audiofile::register(r);
    extaudiofile::register(r);
    audioqueue::register(r);
    corevideo::register(r);
    avasset::register(r);
    photos::register(r);
    immutable_copies();
}

/// Objects that never change hand back themselves when copied (retained), as on Apple.
fn immutable_copies() {
    extern "C" fn same(
        this: crate::objc::runtime::Id,
        _: crate::objc::runtime::Sel,
        _zone: usize,
    ) -> crate::objc::runtime::Id {
        counted::retain(this)
    }
    for name in [
        "NSRegularExpression",
        "NSTextCheckingResult",
        "NSDate",
        "NSURL",
        "NSUUID",
        "NSNull",
        "NSError",
        "NSLocale",
        "UIColor",
        "UIImage",
        "NSURLRequest",
    ] {
        let class = crate::objc::runtime::class_named(name);
        if class != 0 {
            object::methods(class, &[("copyWithZone:", same as usize)]);
        }
    }
}
