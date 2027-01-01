//! Apple framework stand-ins organized by feature and registered in dependency order.
//!
//! Used by `loader::run` (via `apple::register`) and across the iPhone layer. Uses
//! `apple_objects`, `apple_system`, and `loader`.
//!
//! Main parts, in order: feature submodules (`audio`, `core_data`, `graphics`, `media`, `screens`,
//! `services`, `shared`), public `register`, and `immutable_copies` for value-like classes.

pub use gamebridge_services::apple::{audio, core_data, graphics, media, screens, services, shared};

use crate::apple_objects::runtime::{class_named, Id, Sel};
use crate::loader::symbols::Registry;

const IMMUTABLE_COPY_CLASSES: &[&str] = &[
    "NSRegularExpression",
    "NSTextCheckingResult",
    "NSDate",
    "NSURL",
    "NSUUID",
    "NSNull",
    "NSLocale",
    "UIColor",
    "UIImage",
    "NSURLRequest",
];

/// Registers every Apple framework class, selector, and C symbol in dependency order.
pub fn register(registry: &mut Registry) {
    shared::object::define(registry);
    shared::object::define_proxy();
    shared::object::define_old_root();
    crate::apple_system::logging::define_log_class(registry);
    core_data::string::register(registry);
    services::contacts::register(registry);
    services::map_math::register(registry);
    core_data::attributed::register(registry);
    core_data::register_grammar();
    core_data::collections::register(registry);
    core_data::data::register(registry);
    core_data::plist::register(registry);
    services::extras::register(registry);
    shared::object::register_collection_coding();
    core_data::predicate::register(registry);
    core_data::foundation::register(registry);
    services::app::register(registry);
    screens::views::register(registry);
    services::links::register();
    graphics::layers::register();
    graphics::animation::register(registry);
    screens::controls::register(registry);
    screens::pickers::register();
    screens::dynamics::register(registry);
    core_data::progress::register(registry);
    screens::controls::register_layout();
    screens::typing::register(registry);
    screens::tables::register(registry);
    screens::nib::register(registry);
    services::unavailable::register(registry);
    services::core_location::register(registry);
    services::local_authentication::register();
    screens::storyboard::register(registry);
    graphics::drawing::register(registry);
    graphics::vision::register(registry);
    graphics::core_text::register(registry);
    graphics::image_files::register(registry);
    graphics::bezier::register();
    core_data::run_loop::register(registry);
    media::media::register(registry);
    core_data::keychain::register(registry);
    core_data::security_key::register(registry);
    graphics::opengl::register(registry);
    graphics::eagl::register(registry);
    graphics::model_io::register(registry);
    graphics::glkit::register(registry);
    graphics::io_surface::register(registry);
    graphics::metal::register(registry);
    graphics::metal_fx::register(registry);
    graphics::scene_kit::register(registry);
    core_data::files::register(registry);
    services::services::register(registry);
    services::background_scheduler::register(registry);
    services::network::register(registry);
    media::web::register(registry);
    media::javascript::register(registry);
    core_data::xml_parser::register(registry);
    core_data::sqlite::register(registry);
    core_data::bzip2::register(registry);
    core_data::unicode::register(registry);
    core_data::xml_library::register(registry);
    core_data::accelerate::register(registry);
    core_data::regex::register(registry);
    core_data::locks::register(registry);
    core_data::crypto::register(registry);
    core_data::json::register(registry);
    services::system::register(registry);
    // After `services::system`: `MPSKeyedUnarchiver` is a kind of `NSKeyedUnarchiver`.
    graphics::performance_shaders::register(registry);
    screens::touch::register(registry);
    screens::gestures::register();
    graphics::sprite_kit::register(registry);
    audio::sound::register(registry);
    services::game_center::register(registry);
    services::gameplay_kit::register();
    audio::openal::register(registry);
    services::store_kit::register(registry);
    core_data::dates::register(registry);
    core_data::numbers::register(registry);
    core_data::scanner::register(registry);
    core_data::core_foundation::register(registry);
    core_data::core_foundation::attributed_strings::register(registry);
    core_data::system_version::register(registry);
    core_data::invocation::register(registry);
    core_data::operations::register(registry);
    services::small_classes::register(registry);
    services::credentials::register();
    core_data::exception::register(registry);
    audio::audio_file::register(registry);
    audio::audio_file_stream::register(registry);
    audio::audio_converter::register(registry);
    audio::extended_audio_file::register(registry);
    audio::audio_queue::register(registry);
    audio::music_sequence::register(registry);
    audio::later_calls::register(registry);
    audio::listeners::register(registry);
    audio::midi::register(registry);
    media::core_video::register(registry);
    media::video_toolbox::register(registry);
    media::core_media::register(registry);
    media::video_assets::register(registry);
    media::photos::register(registry);
    media::photo_manager::register(registry);
    media::photo_kit::register(registry);
    core_data::data::deallocators::register(registry);
    services::file_kinds::register(registry);
    services::refused_functions::register(registry);
    services::user_activity::register(registry);
    services::item_providers::register(registry);
    services::web_kit::register(registry);
    services::apple_archive::register(registry);
    services::authentication_services::register(registry);
    services::contacts_framework::register(registry);
    services::pass_kit::register();
    services::photos_ui::register(registry);
    core_data::core_ml::register(registry);
    services::natural_language::register();
    services::os_log_store::register();
    services::xpc::register(registry);
    services::accessibility::register(registry);
    services::everyday::register();
    services::haptics::register(registry);
    services::game_controller::register(registry);
    shared::sdk_constants::register(registry);
    services::older_calls::register();
    immutable_copies();
    core_data::newer::register();
    core_data::saved_objects::register(registry);
    services::newer::register();
    services::event_kit::register(registry);
    services::core_bluetooth::register();
    services::multipeer::register();
    services::contacts_framework::register_pickers();
    media::media::media_player::register(registry);
    audio::sequencer::register(registry);
    // Before `avfaudio_extras`, which adds to these classes.
    audio::speaking::register();
    audio::avfaudio_extras::register(registry);
    audio::audio_units::register(registry);
    audio::phase::register();
    services::map_kit::register(registry);
    services::core_location::register_map();
    screens::controls::modern::register();
    screens::pencil_kit::register(registry);
    services::capture_and_vision_kit::register(registry);
    media::video_assets::capture::register();
    services::augmented_reality::register(registry);
    services::photos_ui::camera_screen::register();
    // After every table that answers for a phone without a microphone.
    media::recording::register();
    // After every table that answers for a phone that shows the game no photos.
    media::photo_library::register(registry);
    // After every table that answers for a phone that can't record the screen.
    media::screen_recording::register();
    audio::speech::register(registry);
    media::media::register_speech_feed();
    // After every table that answers for a phone without music.
    media::media::register_own_music();
    audio::sound_analysis::register(registry);
    audio::shazam_kit::register(registry);
    screens::register_late(registry);
    // After `screens::register_late`: its share sheet rows are a kind of `UIActivity`.
    services::app_extensions::register(registry);
    services::quick_look::register();
    screens::traits::register_owners();
    services::system::register_careful_classes();
    shared::object::register_kind_questions();
}

/// Installs retain-self `-copyWithZone:` handlers on immutable Apple value classes.
fn immutable_copies() {
    extern "C" fn same_object(this: Id, _: Sel, _zone: usize) -> Id {
        shared::counted::retain(this)
    }
    for name in IMMUTABLE_COPY_CLASSES {
        let class = class_named(name);
        if class != 0 {
            shared::object::methods(class, &[("copyWithZone:", same_object as usize)]);
        }
    }
}
