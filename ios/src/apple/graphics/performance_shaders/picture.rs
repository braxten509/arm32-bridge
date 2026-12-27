//! The numbers of one or more images on the processor, and where they live on the graphics chip.
//!
//! Used by every kernel of Metal Performance Shaders here: a `Surface` names a texture, a `Picture` holds
//! its numbers while the processor works on them. Uses `super::texels` and `graphics::metal`.
//!
//! Main parts, in order: `Edge`, `Picture`, `Surface` (reading and writing), and `in_rows`, which spreads
//! work over the processor's cores.

use super::texels::Layout;
use crate::apple::graphics::metal::{read_texture_region, upload_texture_region, MetalOrigin, MetalRegion, MetalSize};
use crate::apple_objects::runtime::{self, Id};

/// The channels one texture slice holds.
const CHANNELS_PER_SLICE: usize = 4;
/// Below this many numbers, one core does the work alone.
const SHARE_FROM: usize = 1 << 15;
const MOST_WORKERS: usize = 6;

/// What a kernel reads outside an image (`MPSImageEdgeMode`).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum Edge {
    #[default]
    Zero,
    Clamp,
    Mirror,
    MirrorRepeating,
    Reflect,
    Constant,
}

impl Edge {
    pub(super) fn from_mode(mode: usize) -> Edge {
        match mode {
            1 => Edge::Clamp,
            2 => Edge::Mirror,
            3 => Edge::MirrorRepeating,
            4 => Edge::Reflect,
            5 => Edge::Constant,
            _ => Edge::Zero,
        }
    }

    /// Where a place outside `0..length` reads from; `None` when it reads nothing.
    pub(super) fn place(self, at: isize, length: usize) -> Option<usize> {
        let length = length as isize;
        if (0..length).contains(&at) {
            return Some(at as usize);
        }
        if length == 0 {
            return None;
        }
        let found = match self {
            Edge::Zero | Edge::Constant => return None,
            Edge::Clamp => at.clamp(0, length - 1),
            // Turned back at the outer pixels, which are not repeated.
            Edge::Mirror | Edge::Reflect => {
                let period = (2 * length - 2).max(1);
                let within = at.rem_euclid(period);
                within.min(period - within)
            }
            // Turned back between pixels, so the outer ones are read twice.
            Edge::MirrorRepeating => {
                let within = at.rem_euclid(2 * length);
                within.min(2 * length - 1 - within)
            }
        };
        Some(found.clamp(0, length - 1) as usize)
    }
}

/// Numbers of `images` images, row by row, with each pixel's channels side by side.
#[derive(Clone, Default)]
pub(super) struct Picture {
    pub width: usize,
    pub height: usize,
    pub channels: usize,
    pub images: usize,
    pub values: Vec<f32>,
}

impl Picture {
    pub(super) fn new(width: usize, height: usize, channels: usize, images: usize) -> Picture {
        Picture {
            width,
            height,
            channels,
            images,
            values: vec![0.0; width * height * channels * images],
        }
    }

    fn start(&self, image: usize, x: usize, y: usize) -> usize {
        ((image * self.height + y) * self.width + x) * self.channels
    }

    pub(super) fn get(&self, image: usize, x: usize, y: usize, channel: usize) -> f32 {
        self.values[self.start(image, x, y) + channel]
    }

    pub(super) fn set(&mut self, image: usize, x: usize, y: usize, channel: usize, value: f32) {
        let at = self.start(image, x, y) + channel;
        self.values[at] = value;
    }

    pub(super) fn pixel(&self, image: usize, x: usize, y: usize) -> &[f32] {
        let at = self.start(image, x, y);
        &self.values[at..at + self.channels]
    }

    /// One number, reading as `edge` says outside the image; a channel the image lacks reads 0.
    pub(super) fn sample(&self, image: usize, x: isize, y: isize, channel: usize, edge: Edge) -> f32 {
        if channel >= self.channels {
            return 0.0;
        }
        match (edge.place(x, self.width), edge.place(y, self.height)) {
            (Some(x), Some(y)) => self.get(image.min(self.images.saturating_sub(1)), x, y, channel),
            _ => 0.0,
        }
    }

    /// The number between pixels, weighing the four around it; whole places are pixels.
    pub(super) fn between(&self, image: usize, x: f32, y: f32, channel: usize, edge: Edge) -> f32 {
        let (left, top) = (x.floor(), y.floor());
        let (across, down) = (x - left, y - top);
        let (left, top) = (left as isize, top as isize);
        let row = |y: isize| {
            let first = self.sample(image, left, y, channel, edge);
            let second = self.sample(image, left + 1, y, channel, edge);
            first + (second - first) * across
        };
        let (above, below) = (row(top), row(top + 1));
        above + (below - above) * down
    }

    /// Fills every pixel: `work` gets the image, the place and the pixel's channels.
    pub(super) fn fill(&mut self, work: impl Fn(usize, usize, usize, &mut [f32]) + Sync) {
        let (width, height, channels) = (self.width, self.height, self.channels);
        if width == 0 || height == 0 || channels == 0 {
            return;
        }
        in_rows(&mut self.values, width * channels, |row_index, row| {
            let (image, y) = (row_index / height, row_index % height);
            for (x, pixel) in row.chunks_exact_mut(channels).enumerate() {
                work(image, x, y, pixel);
            }
        });
    }
}

/// A texture as a kernel sees it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Surface {
    pub texture: Id,
    pub width: usize,
    pub height: usize,
    /// The channels of one image; more than four take several slices.
    pub channels: usize,
    pub images: usize,
    pub first_slice: usize,
    pub level: usize,
    pub format: usize,
}

impl Surface {
    /// All of a texture, as red, green, blue and alpha.
    pub(super) fn of_texture(texture: Id) -> Option<Surface> {
        if texture == 0 {
            return None;
        }
        Some(Surface {
            texture,
            width: runtime::send(texture, "width", &[]),
            height: runtime::send(texture, "height", &[]).max(1),
            channels: CHANNELS_PER_SLICE,
            images: 1,
            first_slice: 0,
            level: 0,
            format: runtime::send(texture, "pixelFormat", &[]),
        })
    }

    pub(super) fn slices_per_image(&self) -> usize {
        self.channels.div_ceil(CHANNELS_PER_SLICE).max(1)
    }

    /// All the images' numbers.
    pub(super) fn read(&self) -> Picture {
        self.read_part(0, 0, self.width, self.height)
    }

    /// The numbers of a rectangle of every image.
    pub(super) fn read_part(&self, left: usize, top: usize, width: usize, height: usize) -> Picture {
        let mut picture = Picture::new(width, height, self.channels, self.images);
        let Some(layout) = Layout::of(self.format) else {
            return picture;
        };
        if width == 0 || height == 0 {
            return picture;
        }
        let size = layout.bytes();
        let mut bytes = vec![0u8; width * height * size];
        for image in 0..self.images {
            for slice in 0..self.slices_per_image() {
                read_texture_region(
                    self.texture,
                    region(left, top, width, height),
                    self.level,
                    self.first_slice + image * self.slices_per_image() + slice,
                    &mut bytes,
                    width * size,
                    width * height * size,
                );
                let first = slice * CHANNELS_PER_SLICE;
                let count = CHANNELS_PER_SLICE.min(self.channels - first);
                for (index, pixel) in bytes.chunks_exact(size).enumerate() {
                    let start = (image * width * height + index) * self.channels + first;
                    picture.values[start..start + count].copy_from_slice(&layout.read(pixel)[..count]);
                }
            }
        }
        picture
    }

    /// Writes `picture` with its upper left corner at this place; what falls outside is left out.
    pub(super) fn write(&self, picture: &Picture, left: usize, top: usize) {
        let Some(layout) = Layout::of(self.format) else {
            return;
        };
        let width = picture.width.min(self.width.saturating_sub(left));
        let height = picture.height.min(self.height.saturating_sub(top));
        if width == 0 || height == 0 {
            return;
        }
        let size = layout.bytes();
        let mut bytes = vec![0u8; width * height * size];
        for image in 0..self.images.min(picture.images) {
            for slice in 0..self.slices_per_image() {
                let first = slice * CHANNELS_PER_SLICE;
                for (index, pixel) in bytes.chunks_exact_mut(size).enumerate() {
                    let (x, y) = (index % width, index / width);
                    let mut values = [0.0, 0.0, 0.0, 1.0];
                    for (channel, value) in picture.pixel(image, x, y).iter().skip(first).take(4).enumerate() {
                        *value_at(&mut values, channel) = *value;
                    }
                    layout.write(values, pixel);
                }
                upload_texture_region(
                    self.texture,
                    region(left, top, width, height),
                    self.level,
                    self.first_slice + image * self.slices_per_image() + slice,
                    &bytes,
                    width * size,
                    width * height * size,
                );
            }
        }
    }
}

fn value_at(values: &mut [f32; 4], channel: usize) -> &mut f32 {
    &mut values[channel]
}

fn region(left: usize, top: usize, width: usize, height: usize) -> MetalRegion {
    MetalRegion {
        origin: MetalOrigin { x: left, y: top, z: 0 },
        size: MetalSize {
            width,
            height,
            depth: 1,
        },
    }
}

/// Runs `work` on each row of `values`, on several cores when there is much to do.
pub(super) fn in_rows(values: &mut [f32], row_length: usize, work: impl Fn(usize, &mut [f32]) + Sync) {
    if row_length == 0 {
        return;
    }
    let cores = std::thread::available_parallelism().map_or(1, |count| count.get());
    let workers = cores.min(MOST_WORKERS);
    let rows = values.len() / row_length;
    if workers < 2 || values.len() < SHARE_FROM || rows < 2 {
        for (index, row) in values.chunks_exact_mut(row_length).enumerate() {
            work(index, row);
        }
        return;
    }
    let share = rows.div_ceil(workers);
    std::thread::scope(|scope| {
        for (part, chunk) in values.chunks_mut(share * row_length).enumerate() {
            let work = &work;
            scope.spawn(move || {
                for (index, row) in chunk.chunks_exact_mut(row_length).enumerate() {
                    work(part * share + index, row);
                }
            });
        }
    });
}
