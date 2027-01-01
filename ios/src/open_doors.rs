//! Opens the doors between the parts: gives each lower part the functions it needs from above.
//!
//! Used by `loader::start`, `loader::android` and the own tests' start. Uses every part.
//!
//! Main parts, in order: `open_doors`, the doors of each part, the method types and `register_everything`.

use std::sync::atomic::Ordering;

use crate::apple::{graphics, media, screens, services};
use crate::doors::{self, base, graphics as drawing};
use crate::loader::symbols::Registry;
use crate::loader::translator_link;

/// Opens every door. Runs first at each way into the program; more than once does no harm.
pub fn open_doors() {
    open_base();
    open_graphics();
    open_sound_and_films();
    open_screens_and_services();
}

fn open_graphics() {
    drawing::open(drawing::Doors {
        content_scale: screens::views::content_scale,
        detach: screens::views::detach,
        display_tree: screens::views::display_tree,
        drawn_windows: screens::views::drawn_windows,
        draws_itself: screens::views::draws_itself,
        will_change: screens::views::will_change,
        pass_touch: screens::views::pass_touch,
        look_of: |object| {
            screens::traits::Look::if_changed(object).map(|look| Box::new(look) as Box<dyn std::any::Any>)
        },
        color_now: screens::traits::resolved_now,
        make_dynamic: screens::traits::make_dynamic,
        has_interface_file: screens::storyboard::has_interface_file,
        load_view: |controller| screens::storyboard::controller_load_view(controller, 0),
        image_view_animating_at: screens::views::image_view_animating_at,
        image_view_drawn: screens::views::image_view_drawn,
        image_view_shown: screens::views::image_view_shown,
        button_press_pictures: screens::controls::button_press_pictures,
        field_pieces: screens::controls::field_pieces,
        picker_pieces: screens::pickers::pieces,
        label_look: screens::controls::label_look,
        cell_fill: screens::tables::cell_fill,
        ensure_rows: screens::tables::ensure_rows,
        display: screens::views::display,
        window_turn: screens::views::window_turn,
        scrolling: screens::controls::scrolling,
        fingers_down: screens::touch::fingers_down,
        screen_settled: screens::touch::screen_settled,
        request_redraw: screens::views::request_redraw,
        shows_video: media::media::shows_video,
        layer_shows_video: media::media::layer_shows_video,
        video_showing: media::media::video_showing,
        newest_video_frame: media::media::newest_video_frame,
    });
}

fn open_sound_and_films() {
    doors::audio::open(doors::audio::Doors {
        mix_sample_renderers: media::media::mix_sample_renderers,
        mix_audio_mix_players: media::media::mix_audio_mix_players,
        mix_streaming_audio: media::media::mix_streaming_audio,
    });
    doors::media::open(doors::media::Doors {
        #[cfg(target_os = "android")]
        perform_live_http: crate::loader::android_http::perform_live_http,
        #[cfg(target_os = "android")]
        cancel_live_http: crate::loader::android_http::cancel_live_http,
    });
}

fn open_screens_and_services() {
    doors::screens::open(doors::screens::Doors {
        extension_activities: services::app_extensions::sheet_activities,
        app_state: || services::app::STATE.load(Ordering::SeqCst),
        app_is_running: services::app::is_running,
        update_button: services::game_controller::update_button,
        update_dpad: services::game_controller::update_dpad,
        matching_cookies: services::web_kit::matching_cookies,
        #[cfg(feature = "own_tests")]
        type_through_jni: crate::loader::java_text::type_through_jni,
    });
    doors::services::open(doors::services::Doors {
        #[cfg(target_os = "android")]
        pick_media: crate::loader::android_photos::pick_media,
    });
}

fn open_base() {
    base::open(base::Doors {
        register_everything,
        method_types: || METHOD_TYPES,
        layout_pass: screens::views::layout_pass,
        display_pass: screens::views::display_pass,
        scroll_tracking: screens::controls::tracking,
        show_waiting_frame: graphics::eagl::show_waiting_frame,
        commit_animations: graphics::animation::commit,
        animation_lead_changed: graphics::animation::lead_changed,
        pictures_active: graphics::pictures::active,
        draw_pictures: graphics::pictures::tick,
        pictures_gap: graphics::pictures::gap,
        draw_soon: graphics::pictures::draw_soon,
        sleep_starting: graphics::pictures::sleep_starting,
        retain_provider: graphics::drawing::cf_retain_provider,
        release_provider: graphics::drawing::cf_release_provider,
        core_video_retained: media::core_video::retained,
        core_video_released: media::core_video::released,
        graphics_function: graphics::opengl::core_function,
        frames_shown: graphics::eagl::frames_shown,
        fetch_url_bytes: media::web::fetch_url_bytes,
        screen_points: screens::views::screen_points,
        line_logged: screens::touch::line_logged,
        #[cfg(target_os = "android")]
        network_changed: |path| {
            crate::apple::services::reachability::changed(path);
            crate::apple::services::network::path_monitor::changed(path);
        },
        #[cfg(target_os = "android")]
        current_java_environment: || unsafe {
            crate::loader::android::current_java_activity().map(crate::loader::android::JavaActivity::into_raw)
        },
        wait_apart: |wait| translator_link::waiting(wait),
        describe_guest_state: translator_link::describe_guest_state,
        guest_summary: translator_link::summary,
        #[cfg(feature = "own_tests")]
        guest_encoding,
        #[cfg(feature = "own_tests")]
        set_test_tracking: screens::controls::set_test_tracking,
    });
}

// `METHOD_TYPES`, which `ios/build.rs` makes from our Rust `extern "C" fn` signatures.
include!(concat!(env!("OUT_DIR"), "/method_types.rs"));

fn register_everything(registry: &mut Registry) {
    crate::apple::register(registry);
    crate::apple_objects::register(registry);
    crate::apple_system::register(registry);
    crate::loader::cxx::register(registry);
}

#[cfg(all(feature = "own_tests", feature = "games_32_bit"))]
fn guest_encoding(selector: &str) -> Option<String> {
    let table = crate::iphone_32bit::objects::selectors::FrameworkSelectors::builtin();
    table.get(selector).map(|row| row.encoding.to_string())
}

#[cfg(all(feature = "own_tests", not(feature = "games_32_bit")))]
fn guest_encoding(_: &str) -> Option<String> {
    None
}
