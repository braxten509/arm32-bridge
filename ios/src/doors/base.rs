//! What the base part (system calls, objects, Foundation, the loader) needs from the parts above it.
//!
//! Used by `loader`, `apple_system` and `apple::core_data`. Opened by `crate::open_doors`.
//!
//! Main parts, in order: starting, the run loop, pictures and films, the phone, 32-bit games, and tests.

use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

crate::doors! {
    /// Registers every part's classes and functions, in the order they need each other.
    fn register_everything(registry: &mut Registry);
    /// Our own methods and their types: class, whether a class method, selector, types.
    fn method_types() -> &'static [(&'static str, bool, &'static str, &'static str)];

    /// Lays out every view that asked for it.
    fn layout_pass();
    /// Draws every view that asked for it.
    fn display_pass();
    /// Whether a finger moves a scroll view now.
    fn scroll_tracking() -> bool;
    /// Shows the frame an OpenGL ES game left waiting; gives when the next one is due.
    fn show_waiting_frame() -> Option<f64>;
    /// Starts the animations made in this turn.
    fn commit_animations();
    /// Tells running animations that the time their pictures take to show has changed.
    fn animation_lead_changed();
    /// Whether the app is drawn from its views and layers.
    fn pictures_active() -> bool;
    /// Draws the next picture if it is due.
    fn draw_pictures();
    /// The time between two pictures.
    fn pictures_gap() -> f64;
    /// Asks for a new picture soon.
    fn draw_soon();
    /// Tells the pictures that the main thread is about to sleep.
    fn sleep_starting(seconds: f64);

    /// Retains `object` if it is a data provider.
    fn retain_provider(object: Id) -> bool;
    /// Releases `object` if it is a data provider.
    fn release_provider(object: Id) -> bool;
    /// Counts one more owner of a film's picture or sample.
    fn core_video_retained(object: Id);
    /// Counts one owner less of a film's picture or sample.
    fn core_video_released(object: Id);
    /// The address of an OpenGL ES function.
    fn graphics_function(name: &str) -> Option<usize>;
    /// How many frames an OpenGL ES game has shown.
    fn frames_shown() -> usize;
    /// What a web address holds.
    fn fetch_url_bytes(address: &str) -> Option<Vec<u8>>;

    /// Width, height and scale of the screen.
    fn screen_points() -> (f64, f64, f64);
    /// Tells whoever waits for a line of the log that it was written.
    fn line_logged(text: &str);
    /// Tells the game that the phone's network changed.
    #[cfg(target_os = "android")]
    fn network_changed(path: crate::apple::services::connectivity::Path);
    /// This thread's Java environment and a fresh local reference to the current activity (caller deletes it).
    #[cfg(target_os = "android")]
    fn current_java_environment() -> Option<(*mut jni_sys::JNIEnv, jni_sys::jobject)>;

    /// Runs a wait without keeping 32-bit code of other threads from running.
    fn wait_apart(wait: &mut dyn FnMut());
    /// Logs where a crashing thread's 32-bit code is.
    fn describe_guest_state();
    /// The last log lines about a 32-bit game.
    fn guest_summary() -> String;

    /// How the 32-bit side hands over a message's parameters, if it knows the message.
    #[cfg(feature = "own_tests")]
    fn guest_encoding(selector: &str) -> Option<String>;
    /// Lets a test say whether a finger moves a scroll view.
    #[cfg(feature = "own_tests")]
    fn set_test_tracking(tracking: Option<bool>);
}
