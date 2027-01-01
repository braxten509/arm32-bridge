//! Core picture-list data types, layer tree nodes, projective transforms, and thread-local flags.
//!
//! Used by every submodule in `pictures` and by `drawing::compose`, `loader::android`, and tests
//! to describe screen-placed pictures, rounded clips, groups, shadows, snapshots, and sampling.
//!
//! Uses `crate::apple::core_data::run_loop`, `crate::apple::graphics::{animation, drawing,
//! geometry, layers}`, `crate::apple_objects::runtime`, and `super::walk::screen_box`.
//!
//! Main parts, in order: mark constants and thread-local switches, picture/group/node/projection
//! types and methods, and public or crate-internal helper functions.

use std::cell::{Cell, RefCell};
use std::sync::{Arc, OnceLock};

use super::walk::screen_box;
use crate::apple::core_data::run_loop;
use crate::apple::graphics::animation;
use crate::apple::graphics::drawing::TextLook;
use crate::apple::graphics::geometry::{Point, Rect, Transform, Transform3D, IDENTITY, IDENTITY_3D};
use crate::apple::graphics::layers::{self, Effects, BOTTOM_LEFT, BOTTOM_RIGHT, TOP_LEFT, TOP_RIGHT};
use crate::apple::graphics::metal::HeldLayerFrame;
use crate::apple_objects::runtime::Id;

/// Starts a group of pictures drawn together (see `Group`).
pub const GROUP_MARK: &str = "\u{1}group";

/// In a masked group: the mask's pictures follow.
pub const MASK_MARK: &str = "\u{1}mask";

/// Ends the group.
pub const END_MARK: &str = "\u{1}end";

/// Marks a turned clip cut on the phone when `IOS_PHONE_ANIM=1`.
///
/// What is under a layer turned in 3D that only clips to its bounds is cut to them where the
/// phone draws it (no group picture each frame): a `CUT_MARK` with the turned bounds' four
/// corners on screen (tabs between numbers), then its pictures, then an `UNCUT_MARK`.
pub const CUT_MARK: &str = "\u{1}cut";

/// Ends a phone-side turned clip started by `CUT_MARK`.
pub const UNCUT_MARK: &str = "\u{1}uncut";

/// Starts the pictures of a layer a `CATransition` runs on (`transitions`).
///
/// First `:` and the layer id, then (once its old pictures follow) a tab and how the transition
/// runs. Its place and area map the layer's own points (from its bounds' corner) to screen points.
pub(crate) const TRANSITION_MARK: &str = "\u{1}transition";

/// Between a transition's old pictures and its new ones.
pub(super) const TRANSITION_TO_MARK: &str = "\u{1}transition-to";

/// Ends a transition's pictures.
pub(super) const TRANSITION_END_MARK: &str = "\u{1}transition-end";

thread_local! {
    /// A test's own setting of `IOS_PHONE_ANIM` (`with_phone_anim`).
    pub(super) static PHONE_ANIM: Cell<Option<bool>> = const { Cell::new(None) };
    /// The media time a live scene is drawn at (`live`): nodes with `live` are posed then.
    pub(super) static LIVE_AT: Cell<Option<f64>> = const { Cell::new(None) };
    /// Current multi-frame animation sampling schedule for snapshot builds.
    pub(super) static SAMPLING: Cell<Option<Sampling>> = const { Cell::new(None) };
    /// A GL view's last frame while a transition's old pictures are made: layer id and image path.
    pub(super) static GL_CONTENTS: RefCell<Option<(Id, String)>> = const { RefCell::new(None) };
    /// The layers `walk` marks the pictures of (see `TRANSITION_MARK`).
    pub(super) static MARKED: RefCell<Vec<Id>> = const { RefCell::new(Vec::new()) };
}

/// One picture to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub path: String,
    /// Maps the view's own area, (0, 0) to `area`, to screen points.
    pub place: Transform,
    /// The view's size in its own points.
    pub area: (f64, f64),
    pub alpha: f64,
    /// UIViewContentMode: 0 fills the area, 1 fits inside it, 2 fills it
    /// and crops; others put the picture at its own size in the middle.
    pub mode: i64,
    /// The picture's own size in points.
    pub size: (f64, f64),
    /// Text drawn into a file when shown (labels, button titles; see `resolve`).
    pub text: Option<TextLook>,
    /// The screen area it may draw in, in screen points: the bounds of the
    /// views around it that clip to their bounds, else the whole screen.
    pub clip: Rect,
    /// On a `GROUP_MARK`: how the pictures up to its `END_MARK` are drawn together.
    pub group: Option<Box<Group>>,
    /// A rounded rectangle it is also cut to: the round corners of a layer
    /// around it that clips (`masksToBounds`), cut where it is shown (the
    /// phone, `compose.rs`) as Core Animation cuts them on the GPU.
    pub corner: Option<Corner>,
    /// Inside a layer turned in 3D with perspective (`m34`): `place` holds
    /// the first two columns of a projective map whose third column this is
    /// (see `Proj`), and the phone draws it so.
    pub perspective: Option<[f64; 3]>,
}

impl Picture {
    /// Whether the screen point (points) is inside what it may draw in.
    pub fn shows_at(&self, x: f64, y: f64) -> bool {
        let clip = self.clip;
        (clip.origin.x..clip.origin.x + clip.size.width).contains(&x)
            && (clip.origin.y..clip.origin.y + clip.size.height).contains(&y)
            && self.corner.is_none_or(|corner| corner.contains(x, y))
    }
}

/// A rounded rectangle in screen points: its corners' radii across and down. Where a corner stays
/// square, the rectangle goes on past the edge the picture is clipped to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    pub rect: Rect,
    pub radius: (f64, f64),
}

impl Corner {
    /// Whether one longer rounded rectangle can leave these corners square: those along one side,
    /// or all but one.
    pub(super) fn can_leave_square(square: u8) -> bool {
        const DIAGONALS: [u8; 2] = [TOP_LEFT | BOTTOM_RIGHT, TOP_RIGHT | BOTTOM_LEFT];
        square.count_ones() != 1 && !DIAGONALS.contains(&square)
    }

    /// A layer's rounded `bounds` on screen, where `place` (without a turn) puts them. It is made
    /// longer past a side with both corners `square`, to round what the bounds don't show.
    pub(in crate::apple::graphics) fn of_layer(bounds: Rect, radius: f64, square: u8, place: Transform) -> Corner {
        let radius = radius.min(bounds.size.width / 2.0).min(bounds.size.height / 2.0);
        let mut longer = bounds;
        let past = |corners: u8| if square & corners == corners { radius } else { 0.0 };
        let (left, top) = (past(TOP_LEFT | BOTTOM_LEFT), past(TOP_LEFT | TOP_RIGHT));
        longer.origin.x -= left;
        longer.origin.y -= top;
        longer.size.width += left + past(TOP_RIGHT | BOTTOM_RIGHT);
        longer.size.height += top + past(BOTTOM_LEFT | BOTTOM_RIGHT);
        Corner {
            rect: screen_box(place, longer),
            radius: (radius * place.a.abs(), radius * place.d.abs()),
        }
    }

    /// Reports whether screen point `(x, y)` lies inside the rounded rectangle.
    pub fn contains(&self, x: f64, y: f64) -> bool {
        let rect = self.rect;
        let (radius_x, radius_y) = (
            self.radius.0.min(rect.size.width / 2.0),
            self.radius.1.min(rect.size.height / 2.0),
        );
        if !(rect.origin.x..rect.origin.x + rect.size.width).contains(&x)
            || !(rect.origin.y..rect.origin.y + rect.size.height).contains(&y)
        {
            return false;
        }
        // Inside the nearest corner's ellipse when in a corner square.
        let delta_x = (rect.origin.x + radius_x - x)
            .max(x - (rect.origin.x + rect.size.width - radius_x))
            .max(0.0);
        let delta_y = (rect.origin.y + radius_y - y)
            .max(y - (rect.origin.y + rect.size.height - radius_y))
            .max(0.0);
        radius_x <= 0.0 || radius_y <= 0.0 || (delta_x / radius_x).powi(2) + (delta_y / radius_y).powi(2) <= 1.0
    }
}

/// A layer whose pictures are drawn together (`drawing/compose.rs`).
///
/// Groups handle clipping to round or turned corners, layer masks, drop shadows, or rasterized
/// opacity compositing.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// The layer's own points to screen points.
    pub place: Transform,
    /// Turned in 3D with perspective: `place` and this are its projective
    /// place, as a picture's (`Picture::perspective`); its bounds cut so.
    pub perspective: Option<[f64; 3]>,
    /// Its bounds in its own points.
    pub bounds: Rect,
    /// What shows is cut to the bounds, their corners rounded by `radius` (`masksToBounds`).
    pub clips: bool,
    pub radius: f64,
    /// The corners left square (`layers::TOP_LEFT` and so on).
    pub square_corners: u8,
    /// Its mask layer's pictures come after a `MASK_MARK`: where they are clear, it is too.
    pub masked: bool,
    pub shadow: Option<Shadow>,
    /// The whole group's opacity (a rasterized layer's: drawn as one
    /// picture, then faded); its pictures carry only what is inside it.
    pub opacity: f64,
    /// Changes to the finished picture, to what lies behind it, and how the two mix.
    pub effects: Effects,
}

/// A layer's shadow.
#[derive(Clone, Debug, PartialEq)]
pub struct Shadow {
    /// Straight colour, its alpha times `shadowOpacity` and the layer's opacity.
    pub color: [f64; 4],
    /// Blur radius in the layer's points.
    pub radius: f64,
    /// Moved by this in the layer's points (iOS: y goes down).
    pub offset: (f64, f64),
    /// The `shadowPath`'s figures in the layer's points; None: the shadow of what the layer shows.
    pub path: Option<Vec<Vec<Point>>>,
}

/// A picture a view shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub path: String,
    /// UIViewContentMode, as in `Picture`.
    pub mode: i64,
    /// The picture's own size in points.
    pub size: (f64, f64),
    /// Where in the view, in points from its visible top-left corner.
    pub rect: Rect,
    /// A stretchable picture's caps in points (top, left, bottom, right):
    /// filling its rect, they keep their size and the middle stretches.
    pub caps: Option<[f64; 4]>,
    /// The parts between the caps are repeated at their size, not stretched
    /// (`UIImageResizingModeTile`).
    pub tile: bool,
    /// Text to show instead of a picture file (`path` is then empty).
    pub text: Option<TextLook>,
    /// How see-through it is drawn, on top of the view's own alpha.
    pub alpha: f64,
}

/// A view or layer snapshot as far as drawing pictures goes.
#[derive(Default)]
pub struct Node {
    /// The view or layer it was built from (its key in `NODE_CACHE`); 0 for a
    /// replicator's copy.
    pub id: Id,
    /// Its layer (0 for none), where a `CATransition` may run (`transitions`).
    pub layer: Id,
    pub frame: Rect,
    pub bounds_origin: Point,
    /// Its layer's transform (3D: flattened into its parent with its perspective).
    pub transform: Option<Transform3D>,
    /// Its layer isn't `doubleSided`: turned away from the viewer, it isn't drawn.
    pub one_sided: bool,
    /// Its layer is rasterized (`shouldRasterize`): drawn as one picture, its
    /// opacity applies to the whole.
    pub rasterized: bool,
    /// Its layer's anchor point (unit square), what it turns around; None: the middle.
    pub anchor: Option<Point>,
    pub hidden: bool,
    pub alpha: f64,
    /// Its pictures, back to front.
    pub pictures: Vec<Shown>,
    /// It shows a video: what is under it is covered (on iOS also before and
    /// after the video plays, while the view is there).
    pub video: bool,
    /// It changes every tick without a mark (a picker's spinning wheel, a
    /// page control, a progress bar, a text field's cursor, a table): the
    /// pictures are rebuilt every tick while one is on screen.
    pub changing: bool,
    /// It shows the GL picture, which is drawn under every UIKit picture:
    /// what is behind it is covered.
    pub gl: bool,
    /// Its `CAEAGLLayer` or `CAMetalLayer`, when `gl`.
    pub gl_layer: Id,
    /// Whether this GPU layer is opaque (`opaque` on layer or backing view).
    pub gl_opaque: bool,
    /// Latest composited frame when this GPU layer draws in true order instead of the bottom window.
    pub(crate) gl_frame: Option<HeldLayerFrame>,
    /// Its background colour (straight red, green, blue, alpha).
    pub background: Option<[f64; 4]>,
    /// It clips what it holds to its bounds (`clipsToBounds`, `masksToBounds`).
    pub clips: bool,
    /// Its layer's corner radius: the background and border are rounded, and
    /// so is the clip when it clips.
    pub radius: f64,
    /// The corners its radius leaves square (`layers::TOP_LEFT` and so on).
    pub square_corners: u8,
    /// Its layer's border (straight colour, width), drawn over everything inside.
    pub border: Option<([f64; 4], f64)>,
    /// Its layer's shadow (the colour's alpha not yet times the opacity).
    pub shadow: Option<Shadow>,
    /// Its layer's mask, in its own points.
    pub mask: Option<Arc<Node>>,
    /// What its layer does to its finished picture.
    pub effects: Effects,
    /// Its layer's `sublayerTransform`: applied to what is inside it about its
    /// anchor point, in 3D before they flatten into it (a perspective here
    /// shows its sublayers' 3D turns).
    pub sublayer_transform: Option<Transform3D>,
    pub children: Vec<Arc<Node>>,
    /// How deep in the tree it was built: what is under it stops at 64
    /// levels, so it is reused only at the same depth.
    pub depth: usize,
    /// Whether this node can be kept in the cache and reused on the next commit.
    ///
    /// False for anything that changes without a mark or whose child does, so those are rebuilt
    /// every tick.
    pub reusable: bool,
    /// Moving by Core Animation: where it is in each coming frame after the
    /// first (see `Sampling`); empty when it stays as it is.
    pub motion: Vec<Pose>,
    /// Its pictures in each coming frame after the first while a contents
    /// animation changes them (an image view's `animationImages`); empty:
    /// `pictures` throughout.
    pub picture_motion: Vec<Vec<Shown>>,
    /// `IOS_PHONE_ANIM=1`, while Core Animation moves it: its animations as
    /// plain data, for the phone to work out any frame (`live`).
    pub live: Option<Arc<LiveAnim>>,
    /// Its pictures change with the clock without a Core Animation animation
    /// (an image view's `startAnimating`, a table cell): it can't run on the phone.
    pub ticking: bool,
}

impl Node {
    /// Whether a layer straight inside mixes its colours with those behind it. They count as one picture then,
    /// and what lies behind them all is left out of the mixing.
    pub(super) fn mixes_inside(&self) -> bool {
        self.children.iter().any(|child| child.effects.blend != 0)
    }

    /// Its place in coming frame `frame_index` (0: now); while a live scene is drawn
    /// (`live`), at that moment.
    pub(super) fn pose(&self, frame_index: usize) -> Pose {
        if let (Some(live), Some(time)) = (&self.live, LIVE_AT.with(|at| at.get())) {
            return live.pose(time);
        }
        match frame_index
            .checked_sub(1)
            .and_then(|i| self.motion.get(i).or(self.motion.last()))
        {
            Some(pose) if frame_index > 0 => *pose,
            _ => Pose {
                origin: self.frame.origin,
                transform: self.transform.unwrap_or(IDENTITY_3D),
                alpha: self.alpha,
                background: self.background,
                bounds: Rect {
                    origin: self.bounds_origin,
                    size: self.frame.size,
                },
            },
        }
    }

    /// Its pictures in coming frame `frame_index` (0: now).
    pub(super) fn pictures_at(&self, frame_index: usize) -> &[Shown] {
        match frame_index
            .checked_sub(1)
            .and_then(|i| self.picture_motion.get(i).or(self.picture_motion.last()))
        {
            Some(pictures) => pictures,
            None => &self.pictures,
        }
    }
}

/// A layer's animations as the phone shows them.
///
/// Evaluated over its own values (`model`), at its own time `time.0 * time + time.1` for media
/// time, with its bounds and anchor point held constant while the animations run.
#[derive(Debug)]
pub struct LiveAnim {
    pub programs: Vec<Arc<animation::Program>>,
    pub model: animation::Shown,
    pub time: (f64, f64),
    pub bounds: Rect,
    pub anchor: Point,
}

impl LiveAnim {
    /// Where the layer shows at media `time`, as the screen shows it.
    pub(super) fn pose(&self, time: f64) -> Pose {
        let shown = animation::present(&self.programs, self.model, self.time.0 * time + self.time.1, true);
        let size = self.bounds.size;
        Pose {
            origin: Point {
                x: shown.position.x - size.width * self.anchor.x,
                y: shown.position.y - size.height * self.anchor.y,
            },
            transform: shown.transform,
            alpha: shown.opacity,
            background: shown.background,
            bounds: self.bounds,
        }
    }

    /// When its last animation stops changing what shows (media time; infinity: never).
    #[cfg(any(target_os = "android", feature = "own_tests"))]
    pub(super) fn end(&self) -> f64 {
        let local = self
            .programs
            .iter()
            .map(|program| program.timing.end())
            .fold(f64::NEG_INFINITY, f64::max);
        if self.time.0 > 0.0 {
            (local - self.time.1) / self.time.0
        } else {
            f64::INFINITY
        }
    }
}

/// A view's place in one frame: its frame's origin, transform, alpha and background colour.
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub origin: Point,
    pub transform: Transform3D,
    pub alpha: f64,
    pub background: Option<[f64; 4]>,
    /// Its bounds then (a layer's size can ease).
    pub bounds: Rect,
}

/// A projective map of the plane, as a layer turned in 3D is flattened into its parent.
///
/// A point is a row on the left: `(x, y, 1) * matrix = (X, Y, W)` maps to `(X / W, Y / W)`.
/// Rows are `(a, b, p0)`, `(c, d, p1)`, `(tx, ty, w)`; an affine map has `p0 = p1 = 0` and `w = 1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Proj(pub [f64; 9]);

impl Proj {
    /// Converts a 2D affine transform into a projective matrix.
    pub(super) fn affine(transform: Transform) -> Proj {
        Proj([
            transform.a,
            transform.b,
            0.0,
            transform.c,
            transform.d,
            0.0,
            transform.tx,
            transform.ty,
            1.0,
        ])
    }

    /// A `CATransform3D` flattened: its z row and column dropped.
    pub(super) fn of_3d(transform: Transform3D) -> Proj {
        let matrix = transform.0;
        Proj([
            matrix[0], matrix[1], matrix[3], matrix[4], matrix[5], matrix[7], matrix[12], matrix[13], matrix[15],
        ])
    }

    /// Composes `self` followed by `other`.
    pub(super) fn then(self, other: Proj) -> Proj {
        let (first, second) = (self.0, other.0);
        Proj(std::array::from_fn(|i| {
            let (row, column) = (i / 3, i % 3);
            (0..3)
                .map(|inner| first[row * 3 + inner] * second[inner * 3 + column])
                .sum()
        }))
    }

    /// Reports whether the projective map is effectively affine.
    pub(super) fn is_affine(&self) -> bool {
        let matrix = self.0;
        matrix[2].abs() < 1e-12 && matrix[5].abs() < 1e-12 && (matrix[8] - 1.0).abs() < 1e-12
    }

    /// Its nearest affine map (exact when it is affine).
    pub(super) fn flat(&self) -> Transform {
        let matrix = self.0;
        let weight = if matrix[8].abs() > 1e-12 { matrix[8] } else { 1.0 };
        Transform {
            a: matrix[0] / weight,
            b: matrix[1] / weight,
            c: matrix[3] / weight,
            d: matrix[4] / weight,
            tx: matrix[6] / weight,
            ty: matrix[7] / weight,
        }
    }

    /// As a picture carries it: the affine map, or the first two columns
    /// and the third (`Picture::perspective`).
    pub(super) fn for_picture(&self) -> (Transform, Option<[f64; 3]>) {
        let matrix = self.0;
        if self.is_affine() {
            (self.flat(), None)
        } else {
            (
                Transform {
                    a: matrix[0],
                    b: matrix[1],
                    c: matrix[3],
                    d: matrix[4],
                    tx: matrix[6],
                    ty: matrix[7],
                },
                Some([matrix[2], matrix[5], matrix[8]]),
            )
        }
    }

    /// Projects point `(x, y)` through the homography.
    pub(super) fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        let matrix = self.0;
        let weight = x * matrix[2] + y * matrix[5] + matrix[8];
        let weight = if weight.abs() > 1e-9 { weight } else { 1e-9 };
        (
            (x * matrix[0] + y * matrix[3] + matrix[6]) / weight,
            (x * matrix[1] + y * matrix[4] + matrix[7]) / weight,
        )
    }

    /// The screen area (axis-aligned) a rect in its own points covers.
    pub(super) fn screen_box(&self, rect: Rect) -> Rect {
        if self.is_affine() {
            return screen_box(self.flat(), rect);
        }
        let corners = [
            (0.0, 0.0),
            (rect.size.width, 0.0),
            (0.0, rect.size.height),
            (rect.size.width, rect.size.height),
        ]
        .map(|(x, y)| self.apply(rect.origin.x + x, rect.origin.y + y));
        let (left, right) = (
            corners.iter().map(|corner| corner.0).fold(f64::INFINITY, f64::min),
            corners.iter().map(|corner| corner.0).fold(f64::NEG_INFINITY, f64::max),
        );
        let (top, bottom) = (
            corners.iter().map(|corner| corner.1).fold(f64::INFINITY, f64::min),
            corners.iter().map(|corner| corner.1).fold(f64::NEG_INFINITY, f64::max),
        );
        Rect::new(left, top, right - left, bottom - top)
    }
}

/// When the coming frames of moving views are worked out (media times
/// `start + frame_index * step`, below `count`; frame 0 is now).
#[derive(Clone, Copy, Debug)]
pub struct Sampling {
    pub start: f64,
    pub step: f64,
    pub count: usize,
}

/// Animations run on the phone (turned clips cut there), as an iPhone's
/// render server plays them; `IOS_PHONE_ANIM=0` turns that off (tests).
pub fn phone_anim() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    PHONE_ANIM
        .with(|setting| setting.get())
        .unwrap_or_else(|| *ON.get_or_init(|| phone_anim_setting(std::env::var("IOS_PHONE_ANIM").ok().as_deref())))
}

/// A mark that draws nothing.
pub(crate) fn mark_picture(clip: Rect) -> Picture {
    Picture {
        path: String::new(),
        place: IDENTITY,
        area: (0.0, 0.0),
        alpha: 1.0,
        mode: 0,
        size: (0.0, 0.0),
        text: None,
        clip,
        group: None,
        corner: None,
        perspective: None,
    }
}

/// Whether `IOS_PHONE_ANIM`'s value (None: not set) leaves animations on the phone.
pub(super) fn phone_anim_setting(value: Option<&str>) -> bool {
    value != Some("0")
}

/// Temporarily overrides `IOS_PHONE_ANIM` on the current thread during tests.
#[cfg(feature = "own_tests")]
pub(super) fn with_phone_anim<T>(on: bool, make: impl FnOnce() -> T) -> T {
    let before = PHONE_ANIM.with(|setting| setting.replace(Some(on)));
    let made = make();
    PHONE_ANIM.with(|setting| setting.set(before));
    made
}

/// Captures `layer`'s animations for phone-side evaluation (`IOS_PHONE_ANIM=1`).
///
/// Returns `Some` when all running programs only change properties the phone can evaluate itself
/// (place, turn, and opacity).
pub(super) fn live_anim(layer: Id, model: animation::Shown, bounds: Rect, anchor: Point) -> Option<Arc<LiveAnim>> {
    if layer == 0 || !phone_anim() || !animation::animating(layer) {
        return None;
    }
    let programs = animation::programs(layer);
    if !programs.iter().all(|program| animation::runs_on_phone(program)) {
        return None;
    }
    // A layer's time is its parents' put through each one's begin, speed and offset: a line.
    let now = run_loop::animation_time();
    let (at, later) = (layers::local_time(layer, now), layers::local_time(layer, now + 1.0));
    let scale = later - at;
    Some(Arc::new(LiveAnim {
        programs,
        model,
        time: (scale, at - scale * now),
        bounds,
        anchor,
    }))
}

/// Returns a pure 2D translation transform.
pub(super) fn moved(x: f64, y: f64) -> Transform {
    Transform {
        tx: x,
        ty: y,
        ..IDENTITY
    }
}

/// Snapshots made by `make` sample animations by `sampling`.
pub(super) fn with_sampling<T>(sampling: Sampling, make: impl FnOnce() -> T) -> T {
    let before = SAMPLING.with(|slot| slot.replace(Some(sampling)));
    let made = make();
    SAMPLING.with(|slot| slot.set(before));
    made
}

/// Runs `make` with a GL view's last frame substituted as a picture.
///
/// `value` holds the `CAEAGLLayer` id and picture path so a transition's old side shows what the
/// GL view last drew where the view sits. Nothing changes when `value` is `None`.
pub(super) fn with_gl_contents<T>(value: Option<(Id, String)>, make: impl FnOnce() -> T) -> T {
    let before = GL_CONTENTS.with(|contents| std::mem::replace(&mut *contents.borrow_mut(), value));
    let made = make();
    GL_CONTENTS.with(|contents| *contents.borrow_mut() = before);
    made
}

/// Runs `make` with `layers`' pictures bracketed by transition marks.
pub(super) fn with_marked<T>(layers: Vec<Id>, make: impl FnOnce() -> T) -> T {
    let before = MARKED.with(|marked| marked.replace(layers));
    let made = make();
    MARKED.with(|marked| *marked.borrow_mut() = before);
    made
}
