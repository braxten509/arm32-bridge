//! Has the graphics chip draw a scene's pieces, for a view's frames and for pictures of single nodes.
//!
//! Used by `super::{effects, overlay, view}`. Uses `super::{pieces, render, shading, state, transition}` and
//! `crate::apple::graphics::{drawing, geometry, metal}`.
//!
//! Main parts, in order: `present_scene`, `draw_scene_over`, `node_bitmap`, `pieces_bitmap`, and the passes one frame is made of.

use std::sync::OnceLock;

use super::pieces::{box_of, mix_with_behind, node_pieces, scene_pieces, upright, Piece, Quad, Source};
use super::render::{background_of, NodeView};
use super::shading::Shade;
use super::state::ActiveTransition;
use super::transition::{moves, Actor};
use super::{
    BLEND_MODE_ADD, BLEND_MODE_MULTIPLY, BLEND_MODE_MULTIPLY_ALPHA, BLEND_MODE_MULTIPLY_X2, BLEND_MODE_REPLACE,
    BLEND_MODE_SCREEN, BLEND_MODE_SUBTRACT,
};
use crate::apple::graphics::drawing::Bitmap;
use crate::apple::graphics::geometry::{Rect, Size, Transform};
use crate::apple::graphics::metal::{self, ChipPicture, Cut, Filling, FlatPass, FlatPiece, Mixing, Targets, ViewFrame};
use crate::apple_objects::runtime::Id;

const CLEAR: [f64; 4] = [0.0; 4];
/// The longest side of what a shader draws at once.
const MOST_SHADED: f64 = 4096.0;
const BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];

/// `IOS_SPRITES_PAINTED=1` leaves all drawing to the processor, to compare the two.
fn is_allowed() -> bool {
    static ALLOWED: OnceLock<bool> = OnceLock::new();
    *ALLOWED.get_or_init(|| std::env::var_os("IOS_SPRITES_PAINTED").is_none())
}

/// Draws and shows a view's next frame; `false` when the chip cannot, with nothing changed.
pub(super) fn present_scene(frame: &ViewFrame, scene: Id, transition: Option<&ActiveTransition>) -> bool {
    is_allowed()
        && metal::present_view(frame, |target, targets| {
            let mut drawing = Drawing {
                passes: Vec::new(),
                targets,
            };
            drawing.draw_scene(frame, scene, transition, target).is_some() && metal::draw_passes(&drawing.passes)
        })
}

/// Draws a scene without its background over what `target` shows, whose whole is `size` points large.
pub(super) fn draw_scene_over(scene: Id, size: Size, target: &ChipPicture, targets: &mut Targets) -> bool {
    let mut drawing = Drawing {
        passes: Vec::new(),
        targets,
    };
    let scale = target.width() as f64 / size.width.max(1.0);
    let pieces = scene_pieces(scene, size, (target.width(), target.height()), scale);
    if drawing.draw(&pieces, target, (0.0, 0.0), None).is_none() {
        return false;
    }
    metal::draw_passes(&drawing.passes)
}

/// A picture of one node and all below it; `None` when the chip cannot draw it.
pub(super) fn node_bitmap(node: Id, view: &NodeView) -> Option<Bitmap> {
    if !is_allowed() {
        return None;
    }
    pieces_bitmap(&node_pieces(node, view.to_pixel, view.scale), (view.width, view.height))
}

/// `pieces`, counted from the top left of a picture of this size; `None` when the chip cannot draw them.
pub(super) fn pieces_bitmap(pieces: &[Piece], (width, height): (usize, usize)) -> Option<Bitmap> {
    if !is_allowed() {
        return None;
    }
    let target = ChipPicture::blank(width, height)?;
    let mut targets = Targets::default();
    targets.next_frame();
    let mut drawing = Drawing {
        passes: Vec::new(),
        targets: &mut targets,
    };
    drawing.draw(pieces, &target, (0.0, 0.0), Some(CLEAR))?;
    metal::draw_passes(&drawing.passes).then(|| target.bitmap())
}

fn multiplied([red, green, blue, alpha]: [f64; 4]) -> [f64; 4] {
    [red * alpha, green * alpha, blue * alpha, alpha]
}

// ----- Passes -----

/// The passes of one frame. Those that draw a part come before the one that uses it.
struct Drawing<'a> {
    passes: Vec<FlatPass>,
    targets: &'a mut Targets,
}

impl Drawing<'_> {
    fn draw_scene(
        &mut self,
        frame: &ViewFrame,
        scene: Id,
        transition: Option<&ActiveTransition>,
        target: &ChipPicture,
    ) -> Option<()> {
        let (width, height) = (target.width(), target.height());
        let pieces = |scene: Id| scene_pieces(scene, frame.size, (width, height), frame.scale);
        let background = |scene: Id| Some(multiplied(background_of(frame.view, scene, frame.see_through)));
        let Some(transition) = transition else {
            return self.draw(&pieces(scene), target, (0.0, 0.0), background(scene));
        };
        let outgoing = transition.outgoing_scene;
        let old = self.targets.take_whole(width, height)?;
        self.draw(&pieces(outgoing), &old, (0.0, 0.0), background(outgoing))?;
        let new = self.targets.take_whole(width, height)?;
        self.draw(&pieces(scene), &new, (0.0, 0.0), background(scene))?;
        self.mix(transition, (&old, &new), target);
        Some(())
    }

    /// Draws `pieces` into `target`, whose top left lies at `origin`; `None` if there is no room for a part.
    ///
    /// Without a `background` they are drawn over what is there.
    fn draw(
        &mut self,
        pieces: &[Piece],
        target: &ChipPicture,
        origin: (f64, f64),
        background: Option<[f64; 4]>,
    ) -> Option<()> {
        let mut pass = FlatPass::new(target, background.unwrap_or(CLEAR));
        if background.is_none() {
            pass.keep_what_is_there();
        }
        let far = (origin.0 + target.width() as f64, origin.1 + target.height() as f64);
        for piece in pieces {
            match piece {
                Piece::Quad(quad) => {
                    let (left, top, right, bottom) = quad.pixel_box();
                    // Also leaves out places that are not numbers.
                    if right > origin.0 && bottom > origin.1 && left < far.0 && top < far.1 {
                        add_quad(&mut pass, quad, target, origin)?;
                    }
                }
                Piece::Cropped { content, mask, soft } => {
                    self.draw_cropped(&mut pass, (content, mask, *soft), target, origin)?;
                }
                Piece::Shaded {
                    content,
                    shade,
                    strength,
                    blend_mode,
                } => {
                    let look = (*strength, mixing_of(*blend_mode));
                    self.draw_shaded(&mut pass, (content, shade), look, target, origin)?;
                }
            }
        }
        self.passes.push(pass);
        Some(())
    }

    /// Draws content and mask into targets just large enough for the mask, then one through the other.
    fn draw_cropped(
        &mut self,
        pass: &mut FlatPass,
        (content, mask, soft): (&[Piece], &[Piece], bool),
        target: &ChipPicture,
        origin: (f64, f64),
    ) -> Option<()> {
        let Some((left, top, right, bottom)) = box_of(mask) else {
            return Some(());
        };
        let left = left.floor().max(origin.0);
        let top = top.floor().max(origin.1);
        let wide = right.ceil().min(origin.0 + target.width() as f64) - left;
        let high = bottom.ceil().min(origin.1 + target.height() as f64) - top;
        if !(wide >= 1.0 && high >= 1.0) || content.is_empty() {
            return Some(());
        }
        let inside = self.targets.take(wide as usize, high as usize)?;
        let cut = self.targets.take(wide as usize, high as usize)?;
        let place = upright(Rect::new(left, top, wide, high));
        let way = if soft {
            Cut::Soft
        } else if mix_with_behind(content) {
            // The content is drawn over a copy of what is behind, which so far lies in the pass at hand.
            let mut rest = FlatPass::new(target, CLEAR);
            rest.keep_what_is_there();
            self.passes.push(std::mem::replace(pass, rest));
            let (across, down) = (left - origin.0, top - origin.1);
            let (width, height) = (target.width() as f64, target.height() as f64);
            let part = [
                across / width,
                (down + high) / height,
                (across + wide) / width,
                down / height,
            ];
            let mut copy = FlatPass::new(&inside, CLEAR);
            let piece = flat_piece(&place, part, &inside, (left, top));
            copy.add(&piece, Some(target), false, Mixing::Replace);
            self.passes.push(copy);
            Cut::HardReplacing
        } else {
            Cut::Hard
        };
        let background = (way != Cut::HardReplacing).then_some(CLEAR);
        self.draw(content, &inside, (left, top), background)?;
        self.draw(mask, &cut, (left, top), Some(CLEAR))?;
        let part = shared_part(&inside, wide, high, [0.0, 1.0, 1.0, 0.0]);
        pass.add_masked(&flat_piece(&place, part, target, origin), &inside, &cut, way);
        Some(())
    }

    /// Draws content into a target of its own, then that through a game's shader.
    fn draw_shaded(
        &mut self,
        pass: &mut FlatPass,
        (content, shade): (&[Piece], &Shade),
        (strength, mixing): (f32, Mixing),
        target: &ChipPicture,
        origin: (f64, f64),
    ) -> Option<()> {
        let Some((left, top, right, bottom)) = box_of(content) else {
            return Some(());
        };
        let (left, top) = (left.floor(), top.floor());
        let wide = (right.ceil() - left).min(MOST_SHADED);
        let high = (bottom.ceil() - top).min(MOST_SHADED);
        if !(wide >= 1.0 && high >= 1.0) {
            return Some(());
        }
        let inside = self.targets.take_whole(wide as usize, high as usize)?;
        self.draw(content, &inside, (left, top), Some(CLEAR))?;
        let place = upright(Rect::new(left, top, wide, high));
        let mut piece = flat_piece(&place, [0.0, 1.0, 1.0, 0.0], target, origin);
        piece.tint[3] = strength;
        add_shaded(pass, &piece, Some(&inside), (true, mixing), shade)
    }

    fn mix(&mut self, transition: &ActiveTransition, (old, new): (&ChipPicture, &ChipPicture), target: &ChipPicture) {
        let (width, height) = (target.width() as f64, target.height() as f64);
        let mut pass = FlatPass::new(target, BLACK);
        for step in moves(transition, Size { width, height }) {
            let picture = match step.actor {
                Actor::Outgoing => Some(old),
                Actor::Incoming => Some(new),
                Actor::Color(_) => None,
            };
            let part = picture.map_or([0.0; 4], |_| step.part);
            let mut piece = flat_piece(&upright(step.rect), part, target, (0.0, 0.0));
            piece.tint[3] = step.strength as f32;
            if let Actor::Color(color) = step.actor {
                let [red, green, blue] = color.map(|channel| channel as f32);
                piece.tint = [red, green, blue, step.strength as f32];
                piece.filling = Filling::Plain;
            }
            pass.add(&piece, picture, true, Mixing::Over);
        }
        self.passes.push(pass);
    }
}

/// `part` of a picture that takes up only `wide` by `high` pixels of `target`.
fn shared_part(target: &ChipPicture, wide: f64, high: f64, part: [f64; 4]) -> [f64; 4] {
    let (across, down) = (wide / target.width() as f64, high / target.height() as f64);
    [part[0] * across, part[1] * down, part[2] * across, part[3] * down]
}

fn add_quad(pass: &mut FlatPass, quad: &Quad, target: &ChipPicture, origin: (f64, f64)) -> Option<()> {
    let picture = match &quad.source {
        // One without colors to read is left out, as on the processor.
        Source::Picture(bitmap) if bitmap.layout().is_none() => return Some(()),
        Source::Picture(bitmap) => Some(metal::copy_of(bitmap)?),
        Source::Plain => None,
    };
    let mut piece = flat_piece(&quad.place, quad.part, target, origin);
    piece.tint = quad.tint;
    piece.filling = match quad.source {
        Source::Picture(_) => Filling::Picture,
        Source::Plain => Filling::Plain,
    };
    let ways = (!quad.nearest, mixing_of(quad.blend_mode));
    if let Some(shade) = &quad.shade {
        return add_shaded(pass, &piece, picture.as_ref(), ways, shade);
    }
    pass.add(&piece, picture.as_ref(), ways.0, ways.1);
    Some(())
}

/// Draws a piece with a game's shader, or plainly when the chip can't use that.
fn add_shaded(
    pass: &mut FlatPass,
    piece: &FlatPiece,
    picture: Option<&ChipPicture>,
    ways: (bool, Mixing),
    shade: &Shade,
) -> Option<()> {
    let pictures: Option<Vec<ChipPicture>> = shade.pictures.iter().map(metal::copy_of).collect();
    if !pass.add_shaded(piece, picture, ways, &shade.shader, (&shade.values, &pictures?)) {
        pass.add(piece, picture, ways.0, ways.1);
    }
    Some(())
}

/// A full-strength picture whose unit square lands at `place`, in pixels, on `target`.
fn flat_piece(place: &Transform, part: [f64; 4], target: &ChipPicture, origin: (f64, f64)) -> FlatPiece {
    let (across, down) = (2.0 / target.width() as f64, -2.0 / target.height() as f64);
    FlatPiece {
        origin: [
            ((place.tx - origin.0) * across - 1.0) as f32,
            ((place.ty - origin.1) * down + 1.0) as f32,
        ],
        across: [(place.a * across) as f32, (place.b * down) as f32],
        upward: [(place.c * across) as f32, (place.d * down) as f32],
        part: part.map(|value| value as f32),
        tint: [1.0; 4],
        filling: Filling::Picture,
    }
}

fn mixing_of(blend_mode: isize) -> Mixing {
    match blend_mode {
        BLEND_MODE_ADD => Mixing::Add,
        BLEND_MODE_SUBTRACT => Mixing::Subtract,
        BLEND_MODE_MULTIPLY => Mixing::Multiply,
        BLEND_MODE_MULTIPLY_X2 => Mixing::MultiplyTwice,
        BLEND_MODE_SCREEN => Mixing::Screen,
        BLEND_MODE_REPLACE => Mixing::Replace,
        BLEND_MODE_MULTIPLY_ALPHA => Mixing::MultiplyAlpha,
        _ => Mixing::Over,
    }
}
