//! Pictures kept on the graphics chip: copies of bitmaps, targets to draw into, and frames for the window.
//!
//! Used by `super::flat_pictures` and by `crate::apple::graphics::{eagl, sprite_kit}`. Uses
//! `super::{backend, constants}` and `crate::apple::graphics::{drawing, pictures}`.
//!
//! Main parts, in order: `ChipPicture`, `copy_of` and `forget_old_copies`, `Targets`, and the frames a layer
//! shows in the window: `show_in_window`, `show_waiting_frames`, `stop_showing`, `owns_window_frames` and `shown_frame`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use super::backend::{backend, BlitAction, PresentRequest, RecordedCommand, TextureSpec};
use super::constants::{
    PIXEL_FORMAT_DEPTH32_FLOAT, PIXEL_FORMAT_RGBA8_UNORM, TEXTURE_TYPE_TWO_DIMENSIONAL,
    TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE, TEXTURE_USAGE_RENDER_TARGET, TEXTURE_USAGE_SHADER_READ,
};
use super::{MetalOrigin, MetalRegion, MetalSize};
use crate::apple::core_data::changes;
use crate::apple::graphics::drawing::{Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::pictures;
use crate::apple_objects::runtime::Id;

const BYTES_PER_PIXEL: usize = 4;
/// Targets are made in steps of this many pixels, so that one fits again when a mask moves a little.
const TARGET_STEP: usize = 64;
/// Frames after which a copy or target nobody drew with goes.
const UNUSED_FRAMES: usize = 600;
const OLD_COPIES_CHECK: usize = 120;

struct Held {
    handle: u64,
    spec: TextureSpec,
    /// Whether it was filled with a picture that nothing shows through.
    solid: AtomicBool,
}

impl Drop for Held {
    fn drop(&mut self) {
        backend().destroy_texture(self.handle);
    }
}

/// A picture on the chip, colors multiplied by their alpha unless it says otherwise; it goes with its last holder.
#[derive(Clone)]
pub(crate) struct ChipPicture(Arc<Held>);

impl ChipPicture {
    /// A picture to draw into; `None` without a usable chip.
    pub(crate) fn blank(width: usize, height: usize) -> Option<Self> {
        Self::made(spec_of(width, height))
    }

    fn made(spec: TextureSpec) -> Option<Self> {
        let handle = backend().create_texture(&spec);
        (handle != 0).then(|| {
            Self(Arc::new(Held {
                handle,
                spec,
                solid: AtomicBool::new(false),
            }))
        })
    }

    pub(crate) fn of(bitmap: &Bitmap) -> Option<Self> {
        Self::blank(bitmap.width.max(1), bitmap.height.max(1))?.filled_with(bitmap)
    }

    /// Like `of`, with ever smaller copies that keep the picture calm when it is seen from afar.
    fn with_smaller(bitmap: &Bitmap) -> Option<Self> {
        Self::made(spec_with(bitmap, true))?.filled_with(bitmap)?.shrunk()
    }

    /// Fills in the smaller copies, when there is room for them.
    fn shrunk(self) -> Option<Self> {
        if self.has_smaller() {
            let texture_handle = self.handle();
            let shrink = RecordedCommand::Blit(vec![BlitAction::GenerateMipmaps { texture_handle }]);
            backend().execute_commands(&[shrink], &[]).ok()?;
        }
        Some(self)
    }

    /// A copy whose colors are kept as they are where the picture is clear, for pictures that hold numbers.
    fn unmultiplied(bitmap: &Bitmap, with_smaller: bool) -> Option<Self> {
        let made = Self::made(spec_with(bitmap, with_smaller))?;
        made.fill(&bitmap.straight_rgba()?, bitmap.width * BYTES_PER_PIXEL);
        made.shrunk()
    }

    fn filled_with(self, bitmap: &Bitmap) -> Option<Self> {
        let made = self;
        let ready = bitmap.info == PREMULTIPLIED_LAST
            && bitmap.bits_per_pixel == BYTES_PER_PIXEL * 8
            && matches!(bitmap.space, Space::Rgb);
        if ready {
            made.fill(&bitmap.data, bitmap.bytes_per_row);
        } else {
            made.fill(&multiplied(bitmap)?, bitmap.width * BYTES_PER_PIXEL);
        }
        Some(made)
    }

    /// Whether nothing shows through a copied picture.
    pub(crate) fn is_solid(&self) -> bool {
        self.0.solid.load(Ordering::Relaxed)
    }

    fn fill(&self, bytes: &[u8], row: usize) {
        if row < self.width() * BYTES_PER_PIXEL {
            return;
        }
        if bytes.len() < row * (self.height() - 1) + self.width() * BYTES_PER_PIXEL {
            return;
        }
        let is_solid = bytes.chunks(row).take(self.height()).all(|line| {
            let mut pixels = line[..self.width() * BYTES_PER_PIXEL].chunks_exact(BYTES_PER_PIXEL);
            pixels.all(|pixel| pixel[BYTES_PER_PIXEL - 1] == u8::MAX)
        });
        self.0.solid.store(is_solid, Ordering::Relaxed);
        let whole = whole_of(self.width(), self.height());
        backend().upload_texture(
            self.handle(),
            &self.spec(),
            whole,
            0,
            0,
            bytes,
            row,
            row * self.height(),
        );
    }

    /// Whether nobody else holds the picture, so that it can be drawn over.
    pub(super) fn is_free(&self) -> bool {
        Arc::strong_count(&self.0) == 1
    }

    pub(super) fn handle(&self) -> u64 {
        self.0.handle
    }

    pub(crate) fn width(&self) -> usize {
        self.0.spec.width
    }

    pub(crate) fn height(&self) -> usize {
        self.0.spec.height
    }

    pub(super) fn spec(&self) -> TextureSpec {
        self.0.spec.clone()
    }

    pub(super) fn has_smaller(&self) -> bool {
        self.0.spec.mipmap_level_count > 1
    }

    /// Reads the picture back as nothing behind it would show through.
    pub(crate) fn solid_bitmap(&self) -> Bitmap {
        let mut bitmap = self.bitmap();
        for pixel in bitmap.data.chunks_exact_mut(BYTES_PER_PIXEL) {
            pixel[BYTES_PER_PIXEL - 1] = u8::MAX;
        }
        bitmap
    }

    /// Reads the picture back.
    pub(crate) fn bitmap(&self) -> Bitmap {
        let row = self.width() * BYTES_PER_PIXEL;
        let mut data = vec![0; row * self.height()];
        let whole = whole_of(self.width(), self.height());
        backend().read_texture(
            self.handle(),
            &self.spec(),
            whole,
            0,
            0,
            &mut data,
            row,
            row * self.height(),
        );
        Bitmap {
            width: self.width(),
            height: self.height(),
            bits_per_pixel: BYTES_PER_PIXEL * 8,
            bytes_per_row: row,
            info: PREMULTIPLIED_LAST,
            space: Space::Rgb,
            data,
        }
    }
}

/// One white pixel, for shaders that always read a picture.
pub(super) fn white_picture() -> Option<ChipPicture> {
    let made = ChipPicture::blank(1, 1)?;
    made.fill(&[u8::MAX; BYTES_PER_PIXEL], BYTES_PER_PIXEL);
    Some(made)
}

fn spec_of(width: usize, height: usize) -> TextureSpec {
    TextureSpec {
        texture_type: TEXTURE_TYPE_TWO_DIMENSIONAL,
        pixel_format: PIXEL_FORMAT_RGBA8_UNORM,
        width,
        height,
        usage: TEXTURE_USAGE_RENDER_TARGET | TEXTURE_USAGE_SHADER_READ,
        ..TextureSpec::default()
    }
}

/// What a copy of `bitmap` has to be, with or without ever smaller copies.
fn spec_with(bitmap: &Bitmap, with_smaller: bool) -> TextureSpec {
    let spec = spec_of(bitmap.width.max(1), bitmap.height.max(1));
    let levels = spec.width.max(spec.height).ilog2() as usize + 1;
    TextureSpec {
        mipmap_level_count: if with_smaller { levels } else { spec.mipmap_level_count },
        ..spec
    }
}

fn sampled_spec((width, height): (usize, usize), samples: usize) -> TextureSpec {
    TextureSpec {
        texture_type: if samples > 1 {
            TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE
        } else {
            TEXTURE_TYPE_TWO_DIMENSIONAL
        },
        sample_count: samples,
        ..spec_of(width, height)
    }
}

fn whole_of(width: usize, height: usize) -> MetalRegion {
    MetalRegion {
        origin: MetalOrigin { x: 0, y: 0, z: 0 },
        size: MetalSize {
            width,
            height,
            depth: 1,
        },
    }
}

/// A bitmap of any layout as RGBA bytes, colors multiplied by their alpha.
fn multiplied(bitmap: &Bitmap) -> Option<Vec<u8>> {
    let mut bytes = bitmap.straight_rgba()?;
    for pixel in bytes.chunks_exact_mut(BYTES_PER_PIXEL) {
        let alpha = u32::from(pixel[3]);
        if alpha < 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * alpha + 127) / 255) as u8;
            }
        }
    }
    Some(bytes)
}

// ----- Copies of bitmaps -----

struct Copied {
    /// Keeps the address from being used again.
    bitmap: Weak<Bitmap>,
    picture: ChipPicture,
    used: usize,
}

/// How a bitmap is copied.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Manner {
    with_smaller: bool,
    unmultiplied: bool,
}

struct Copies {
    /// By the bitmap's address, and how it was copied.
    known: Option<HashMap<(usize, Manner), Copied>>,
    frame: usize,
}

static COPIES: Mutex<Copies> = Mutex::new(Copies { known: None, frame: 0 });

fn copies() -> MutexGuard<'static, Copies> {
    COPIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The chip's copy of `bitmap`, made the first time it is asked for.
pub(crate) fn copy_of(bitmap: &Arc<Bitmap>) -> Option<ChipPicture> {
    let manner = Manner {
        with_smaller: false,
        unmultiplied: false,
    };
    find_or_copy(bitmap, manner)
}

/// Like `copy_of`, with ever smaller copies for pictures seen from afar.
pub(crate) fn copy_with_smaller(bitmap: &Arc<Bitmap>) -> Option<ChipPicture> {
    let manner = Manner {
        with_smaller: true,
        unmultiplied: false,
    };
    find_or_copy(bitmap, manner)
}

/// A copy that keeps the colors of clear places, for pictures that hold numbers instead of colors.
pub(crate) fn copy_unmultiplied(bitmap: &Arc<Bitmap>, with_smaller: bool) -> Option<ChipPicture> {
    let manner = Manner {
        with_smaller,
        unmultiplied: true,
    };
    find_or_copy(bitmap, manner)
}

fn find_or_copy(bitmap: &Arc<Bitmap>, manner: Manner) -> Option<ChipPicture> {
    let mut copies = copies();
    let frame = copies.frame;
    let known = copies.known.get_or_insert_with(HashMap::new);
    let key = (Arc::as_ptr(bitmap) as usize, manner);
    if let Some(copy) = known.get_mut(&key) {
        copy.used = frame;
        return Some(copy.picture.clone());
    }
    let picture = if manner.unmultiplied {
        ChipPicture::unmultiplied(bitmap, manner.with_smaller)?
    } else if manner.with_smaller {
        ChipPicture::with_smaller(bitmap)?
    } else {
        ChipPicture::of(bitmap)?
    };
    let copy = Copied {
        bitmap: Arc::downgrade(bitmap),
        picture: picture.clone(),
        used: frame,
    };
    known.insert(key, copy);
    Some(picture)
}

/// To be called after every frame: now and then lets go of copies whose bitmap is gone or long unused.
pub(crate) fn forget_old_copies() {
    let mut copies = copies();
    copies.frame += 1;
    let frame = copies.frame;
    if frame.is_multiple_of(OLD_COPIES_CHECK) {
        if let Some(known) = copies.known.as_mut() {
            known.retain(|_, copy| copy.bitmap.strong_count() > 0 && frame - copy.used < UNUSED_FRAMES);
        }
    }
}

// ----- Targets for a part of a frame -----

/// Pictures drawn into within a frame and free again after it.
#[derive(Default)]
pub(crate) struct Targets {
    /// Each with the last frame it was used in.
    made: Vec<(ChipPicture, usize)>,
    frame: usize,
}

impl Targets {
    /// A target at least this large that nothing else of this frame is drawn into.
    pub(crate) fn take(&mut self, width: usize, height: usize) -> Option<ChipPicture> {
        let (width, height) = (
            width.next_multiple_of(TARGET_STEP),
            height.next_multiple_of(TARGET_STEP),
        );
        let frame = self.frame;
        let free = self
            .made
            .iter_mut()
            .find(|(target, used)| *used < frame && target.spec() == spec_of(width, height));
        if let Some((target, used)) = free {
            *used = frame;
            return Some(target.clone());
        }
        let target = ChipPicture::blank(width, height)?;
        self.made.push((target.clone(), frame));
        Some(target)
    }

    /// A target of exactly this size that nothing else of this frame is drawn into.
    pub(crate) fn take_whole(&mut self, width: usize, height: usize) -> Option<ChipPicture> {
        self.take_exact(spec_of(width, height))
    }

    /// Room for the depth of a target of exactly this size.
    pub(super) fn take_depth(&mut self, size: (usize, usize), samples: usize) -> Option<ChipPicture> {
        self.take_exact(TextureSpec {
            pixel_format: PIXEL_FORMAT_DEPTH32_FLOAT,
            usage: TEXTURE_USAGE_RENDER_TARGET,
            ..sampled_spec(size, samples)
        })
    }

    /// Room for how far away everything is from a lamp, which shaders can read.
    pub(super) fn take_lamp(&mut self, dots: usize) -> Option<ChipPicture> {
        self.take_exact(TextureSpec {
            pixel_format: PIXEL_FORMAT_DEPTH32_FLOAT,
            ..sampled_spec((dots, dots), 1)
        })
    }

    /// Room for several samples of each pixel of a target of exactly this size.
    pub(super) fn take_samples(&mut self, size: (usize, usize), samples: usize) -> Option<ChipPicture> {
        self.take_exact(TextureSpec {
            usage: TEXTURE_USAGE_RENDER_TARGET,
            ..sampled_spec(size, samples)
        })
    }

    fn take_exact(&mut self, spec: TextureSpec) -> Option<ChipPicture> {
        let frame = self.frame;
        let free = self
            .made
            .iter_mut()
            .find(|(target, used)| *used < frame && target.spec() == spec);
        if let Some((target, used)) = free {
            *used = frame;
            return Some(target.clone());
        }
        let target = ChipPicture::made(spec)?;
        self.made.push((target.clone(), frame));
        Some(target)
    }

    /// Frees all targets for the next frame, and lets go of those long unused.
    pub(crate) fn next_frame(&mut self) {
        self.frame += 1;
        let frame = self.frame;
        self.made.retain(|(_, used)| frame - used < OLD_COPIES_CHECK);
    }
}

// ----- Frames in the window -----

/// A layer drawn straight into the window.
struct WindowLayer {
    layer: Id,
    /// Its last frame.
    frame: ChipPicture,
    /// Whether the screen did not hold the layer yet when that frame came.
    waits: bool,
}

static IN_WINDOW: Mutex<Vec<WindowLayer>> = Mutex::new(Vec::new());
/// How many there are, so that asking is cheap in the many games without.
static WINDOW_LAYERS: AtomicUsize = AtomicUsize::new(0);

fn in_window() -> MutexGuard<'static, Vec<WindowLayer>> {
    IN_WINDOW.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Shows `picture` as the frame of `layer`, which fills the window.
pub(crate) fn show_in_window(layer: Id, picture: &ChipPicture) {
    let waits = pictures::gl_committed(layer) == Some(false);
    let is_new = {
        let mut layers = in_window();
        let known = layers.iter_mut().find(|known| known.layer == layer);
        let is_new = known.is_none();
        match known {
            Some(known) => (known.frame, known.waits) = (picture.clone(), waits),
            None => layers.push(WindowLayer {
                layer,
                frame: picture.clone(),
                waits,
            }),
        }
        WINDOW_LAYERS.store(layers.len(), Ordering::Release);
        is_new
    };
    if is_new {
        changes::changed(layer);
    }
    present(layer, picture);
}

fn present(layer: Id, picture: &ChipPicture) {
    backend().present_texture(&PresentRequest {
        texture_handle: picture.handle(),
        width: picture.width(),
        height: picture.height(),
        layer,
    });
}

/// Shows the frames that came before the screen held their layers. A view that stands still sends no other.
pub(crate) fn show_waiting_frames() {
    if WINDOW_LAYERS.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut ready = Vec::new();
    for known in in_window().iter_mut().filter(|known| known.waits) {
        if pictures::gl_committed(known.layer) == Some(true) {
            known.waits = false;
            ready.push((known.layer, known.frame.clone()));
        }
    }
    for (layer, frame) in ready {
        present(layer, &frame);
    }
}

/// `layer` no longer draws into the window, or is gone.
pub(crate) fn stop_showing(layer: Id) {
    if !owns_window_frames(layer) {
        return;
    }
    let gone = {
        let mut layers = in_window();
        let place = layers.iter().position(|known| known.layer == layer);
        let gone = place.map(|place| layers.swap_remove(place));
        WINDOW_LAYERS.store(layers.len(), Ordering::Release);
        gone
    };
    if gone.is_some() {
        changes::changed(layer);
    }
}

/// Reports whether `layer` shows its frames through `show_in_window`.
pub(crate) fn owns_window_frames(layer: Id) -> bool {
    WINDOW_LAYERS.load(Ordering::Acquire) != 0 && in_window().iter().any(|known| known.layer == layer)
}

/// The last frame `layer` showed in the window, read back from the chip.
pub(crate) fn shown_frame(layer: Id) -> Option<Bitmap> {
    if !owns_window_frames(layer) {
        return None;
    }
    let picture = in_window()
        .iter()
        .find(|known| known.layer == layer)
        .map(|known| known.frame.clone())?;
    Some(picture.solid_bitmap())
}
