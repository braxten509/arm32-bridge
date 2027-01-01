//! What the graphics part (drawing, pictures, layers, animations, 2D and 3D games) needs from the parts above it.
//!
//! Used by `apple::graphics` and the view files that belong to it. Opened by `crate::open_doors`.
//!
//! Main parts, in order: views, controls and what they show, the screen and touches, and films.

use crate::apple::graphics::drawing::render::pieces::Piece;
use crate::apple::graphics::drawing::TextLook;
use crate::apple::graphics::geometry::{Rect, Transform};
use crate::apple_objects::runtime::Id;

pub use gamebridge_base::doors::base::{display_pass, screen_points};

gamebridge_base::doors! {
    /// How many pixels one point of a view is.
    fn content_scale(view: Id) -> f64;
    /// Takes a view out of the one it is in.
    fn detach(view: Id);
    /// Draws a view and those in it that asked for it.
    fn display_tree(view: Id);
    /// The windows to draw, back to front.
    fn drawn_windows() -> Vec<Id>;
    /// Whether a view draws itself with `-drawRect:`.
    fn draws_itself(view: Id) -> bool;
    /// Tells an open animation block that `key` of a view is about to change.
    fn will_change(view: Id, key: &'static str);
    /// Passes a touch on to the next one that may answer it.
    fn pass_touch(this: Id, name: &'static str, touches: Id, event: Id);
    /// Has colors and pictures chosen as for `object` until the answer is dropped.
    fn look_of(object: Id) -> Option<Box<dyn std::any::Any>>;
    /// The numbers of a color that changes with what is drawn, for now.
    fn color_now(color: Id) -> Option<[f64; 4]>;
    /// A color a program's block chooses for each look; the caller has it.
    fn make_dynamic(block: usize) -> Id;
    /// Whether a controller has an interface file.
    fn has_interface_file(controller: Id) -> bool;
    /// Makes a controller's view as its interface file says.
    fn load_view(controller: Id);

    /// The picture an image view's own animation shows at a time.
    fn image_view_animating_at(view: Id, now: f64) -> Option<Id>;
    /// The picture as an image view draws it: tinted or darkened.
    fn image_view_drawn(view: Id, image: Id) -> Id;
    /// The picture an image view shows.
    fn image_view_shown(view: Id) -> Id;
    /// The pictures a button would show while pressed.
    fn button_press_pictures(button: Id) -> Vec<Id>;
    /// What a text field shows by itself.
    fn field_pieces(field: Id, bounds: Rect) -> Vec<Piece>;
    /// What a picker or a row of page dots shows; `None` for other views.
    fn picker_pieces(view: Id) -> Option<Vec<Piece>>;
    /// How a label's text looks.
    fn label_look(label: Id) -> Option<TextLook>;
    /// The color behind a table's cell.
    fn cell_fill(cell: Id) -> Option<[f64; 4]>;
    /// Makes the rows a table shows; whether there were new ones.
    fn ensure_rows(table: Id) -> bool;

    /// The phone's screen in pixels, if it is known.
    fn display() -> Option<(f64, f64)>;
    /// How an old app's window is turned on the screen.
    fn window_turn() -> Option<Transform>;
    /// Whether a list is being scrolled.
    fn scrolling() -> bool;
    /// Whether a finger is on the screen.
    fn fingers_down() -> bool;
    /// Tells the pretend taps of a test run that the screen shows everything new.
    fn screen_settled();
    /// Asks visible game and custom-draw views to redraw when a new surface has no saved frame to show.
    fn request_redraw();

    /// Whether a view shows a film.
    fn shows_video(view: Id) -> bool;
    /// Whether a layer shows a film.
    fn layer_shows_video(layer: Id) -> bool;
    /// Whether any film is shown now.
    fn video_showing() -> bool;
    /// The newest picture of a film a game reads out itself.
    fn newest_video_frame(output: Id) -> Option<Id>;
}
