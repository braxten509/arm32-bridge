//! Core Image filters made from two pictures, or from the pixels around each pixel.
//!
//! Used by `super::more_filters`. Uses `super::{effect, raster, recipe}`. The formulas were
//! found by measuring what Apple's filters make of a small picture of our own.
//!
//! Main parts, in order: `Turning` (one picture into another), `Neighbors` (largest, middle,
//! change, weights), `Reduced` (a rectangle to one pixel or row), and `Mapped` (a color table).

use std::sync::Arc;

use super::effect::{held, luma_of, mixed, painted, Effect};
use super::raster::{Area, Raster};
use super::recipe::{area_within, covering, grown, intersection, is_empty, is_endless, union, Recipe};
use crate::apple::graphics::geometry::Rect;

/// One picture turning into another; `share(x, y)` of the second shows.
pub(super) struct Turning {
    pub(super) from: Arc<Recipe>,
    pub(super) to: Arc<Recipe>,
    pub(super) share: Share,
}

/// How much of the second picture of a transition shows where.
pub(super) enum Share {
    Everywhere(f32),
    /// Up to the line `x * across + y * up = edge`, over a soft width before it.
    Before {
        across: f64,
        up: f64,
        edge: f64,
        width: f64,
    },
    /// As bright as a picture's red, green or blue (0, 1, 2) part.
    Part(Arc<Recipe>, usize),
}

impl Effect for Turning {
    fn extent(&self) -> Rect {
        union(self.from.extent(), self.to.extent())
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        if let Share::Everywhere(share) = self.share {
            if share <= 0.0 {
                return self.from.render(area, linear);
            }
            if share >= 1.0 {
                return self.to.render(area, linear);
            }
        }
        let from = self.from.render(area, linear)?;
        let to = self.to.render(area, linear)?;
        let mask = match &self.share {
            Share::Part(picture, _) => Some(picture.render(area, linear)?),
            _ => None,
        };
        painted(area, self.extent(), |x, y| {
            let share = match &self.share {
                Share::Everywhere(share) => *share,
                Share::Before {
                    across,
                    up,
                    edge,
                    width,
                } => {
                    let place = (x as f64 + 0.5) * across + (y as f64 + 0.5) * up;
                    ((edge - place) / width.max(1.0e-6)).clamp(0.0, 1.0) as f32
                }
                Share::Part(_, part) => mask.as_ref().map_or(0.0, |mask| mask.get(x, y)[*part]),
            };
            mixed(from.get(x, y), to.get(x, y), share)
        })
    }
}

/// Every pixel worked out from the pixels around it.
pub(super) struct Neighbors {
    pub(super) input: Arc<Recipe>,
    pub(super) how: Around,
}

pub(super) enum Around {
    /// The brightest of each part within this many pixels.
    Most(i64),
    Least(i64),
    /// Half of how much brighter the brightest is than the darkest.
    Between(i64),
    /// The middle value of nine.
    Middle,
    /// How much the picture changes here, this many times.
    Change(f32),
    /// The neighbors times these weights (a square of them, lowest row last), plus a bias.
    Weighed(Vec<f32>, f32),
}

impl Around {
    fn reach(&self) -> i64 {
        match self {
            Around::Most(reach) | Around::Least(reach) | Around::Between(reach) => *reach,
            Around::Middle | Around::Change(_) => 1,
            Around::Weighed(weights, _) => (side_of(weights) / 2) as i64,
        }
    }
}

fn side_of(weights: &[f32]) -> usize {
    (weights.len() as f64).sqrt() as usize
}

/// The largest or smallest of each part along rows, then along columns.
fn extreme(source: &Raster, area: Area, reach: i64, pick: fn(f32, f32) -> f32) -> Option<Raster> {
    let reach = reach.max(0);
    let tall = Area::from_edges(area.x, area.y - reach, area.right(), area.top() + reach);
    let mut rows = Raster::new(tall)?;
    for y in tall.y..tall.top() {
        let line = (tall.x - reach..tall.right() + reach)
            .map(|x| source.get(x, y))
            .collect();
        let start = (y - tall.y) as usize * tall.width;
        rows.pixels[start..start + tall.width].copy_from_slice(&best_near(line, reach as usize, pick));
    }
    let mut out = Raster::new(area)?;
    for (column, x) in (area.x..area.right()).enumerate() {
        let line = (area.y - reach..area.top() + reach).map(|y| rows.get(x, y)).collect();
        for (row, pixel) in best_near(line, reach as usize, pick).into_iter().enumerate() {
            out.pixels[row * area.width + column] = pixel;
        }
    }
    Some(out)
}

/// The best within `reach` of each pixel of a line that is `reach` longer at both ends. It takes the same time for any
/// reach: the line is cut into stretches as long as what is looked at, and that is always the end of one stretch and
/// the beginning of the next.
fn best_near(line: Vec<[f32; 4]>, reach: usize, pick: fn(f32, f32) -> f32) -> Vec<[f32; 4]> {
    let better = |one: [f32; 4], other: [f32; 4]| std::array::from_fn(|part| pick(one[part], other[part]));
    let span = 2 * reach + 1;
    let (mut from_start, mut to_end) = (line.clone(), line);
    for at in (1..from_start.len()).filter(|at| at % span != 0) {
        from_start[at] = better(from_start[at - 1], from_start[at]);
    }
    for at in (1..to_end.len()).rev().filter(|at| at % span != 0) {
        to_end[at - 1] = better(to_end[at - 1], to_end[at]);
    }
    to_end
        .iter()
        .zip(from_start.iter().skip(2 * reach))
        .map(|(&one, &other)| better(one, other))
        .collect()
}

impl Effect for Neighbors {
    fn extent(&self) -> Rect {
        match self.how {
            Around::Most(reach) | Around::Least(reach) => grown(self.input.extent(), reach as f64),
            _ => self.input.extent(),
        }
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let inside = area_within(area, extent);
        let reach = self.how.reach();
        let source = self.input.render(inside.grown(reach), linear)?;
        match &self.how {
            Around::Most(_) => {
                let most = extreme(&source, inside, reach, f32::max)?;
                // Nothing is added outside the picture itself.
                let own = self.input.extent();
                painted(area, own, |x, y| most.get(x, y))
            }
            Around::Least(_) => {
                let least = extreme(&source, inside, reach, f32::min)?;
                painted(area, extent, |x, y| least.get(x, y))
            }
            Around::Between(_) => {
                let most = extreme(&source, inside, reach, f32::max)?;
                let least = extreme(&source, inside, reach, f32::min)?;
                painted(area, extent, |x, y| {
                    let (high, low) = (most.get(x, y), least.get(x, y));
                    let half = |part: usize| (high[part] - low[part]) / 2.0;
                    [half(0), half(1), half(2), high[3]]
                })
            }
            Around::Middle => painted(area, extent, |x, y| {
                std::array::from_fn(|i| {
                    let mut near: [f32; 9] =
                        std::array::from_fn(|place| source.get(x + place as i64 % 3 - 1, y + place as i64 / 3 - 1)[i]);
                    near.sort_by(f32::total_cmp);
                    near[4]
                })
            }),
            Around::Change(times) => painted(area, extent, |x, y| {
                let near = |right: i64, down: i64| source.get(x + right, y - down);
                let (one, other) = ((near(0, 0), near(1, 1)), (near(1, 0), near(0, 1)));
                let alpha = one.0[3];
                let color: [f32; 3] = std::array::from_fn(|i| {
                    let change = (one.0[i] - one.1[i]).powi(2) + (other.0[i] - other.1[i]).powi(2);
                    (change * times).min(alpha)
                });
                [color[0], color[1], color[2], alpha]
            }),
            Around::Weighed(weights, bias) => {
                let side = side_of(weights);
                painted(area, extent, |x, y| {
                    let mut sum = [*bias; 4];
                    for (at, weight) in weights.iter().enumerate() {
                        let (right, down) = ((at % side) as i64 - reach, (at / side) as i64 - reach);
                        let near = source.get(x + right, y - down);
                        for (total, part) in sum.iter_mut().zip(near) {
                            *total += part * weight;
                        }
                    }
                    held(sum)
                })
            }
        }
    }
}

/// A rectangle of a picture boiled down to one pixel or one row.
pub(super) struct Reduced {
    pub(super) input: Arc<Recipe>,
    pub(super) part: Rect,
    pub(super) to: Boiled,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Boiled {
    Average,
    Most,
    Least,
    /// One pixel per row, lowest row first.
    Rows,
    /// One pixel per column.
    Columns,
}

impl Reduced {
    fn whole(&self) -> Area {
        covering(intersection(self.part, self.input.extent()))
    }
}

impl Effect for Reduced {
    fn extent(&self) -> Rect {
        let part = self.whole();
        match self.to {
            Boiled::Rows => Rect::new(0.0, 0.0, part.height as f64, 1.0),
            Boiled::Columns => Rect::new(0.0, 0.0, part.width as f64, 1.0),
            _ => Rect::new(0.0, 0.0, 1.0, 1.0),
        }
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let part = self.whole();
        if part.width == 0 || part.height == 0 {
            return Raster::new(area);
        }
        let source = self.input.render(part, linear)?;
        let average = |pixels: &mut dyn Iterator<Item = [f32; 4]>| {
            let (mut sum, mut count) = ([0.0f64; 4], 0.0f64);
            for pixel in pixels {
                for (total, value) in sum.iter_mut().zip(pixel) {
                    *total += f64::from(value);
                }
                count += 1.0;
            }
            sum.map(|total| (total / count.max(1.0)) as f32)
        };
        let best = |pick: fn(f32, f32) -> f32| {
            source.pixels.iter().fold(source.pixels[0], |best, pixel| {
                std::array::from_fn(|i| pick(best[i], pixel[i]))
            })
        };
        let one = match self.to {
            Boiled::Average => average(&mut source.pixels.iter().copied()),
            Boiled::Most => best(f32::max),
            Boiled::Least => best(f32::min),
            Boiled::Rows | Boiled::Columns => [0.0; 4],
        };
        painted(area, self.extent(), |x, _| match self.to {
            Boiled::Rows => average(&mut (part.x..part.right()).map(|column| source.get(column, part.y + x))),
            Boiled::Columns => average(&mut (part.y..part.top()).map(|row| source.get(part.x + x, row))),
            _ => one,
        })
    }
}

/// Every pixel replaced by the color as far along `table` as the pixel is bright.
pub(super) struct Mapped {
    pub(super) input: Arc<Recipe>,
    pub(super) table: Arc<Recipe>,
}

impl Effect for Mapped {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let source = self.input.render(area, linear)?;
        let whole = self.table.extent();
        if is_endless(whole) || is_empty(whole) {
            return Some(source);
        }
        // The lowest row holds the colors.
        let row = covering(whole);
        let row = Area { height: 1, ..row };
        let table = self.table.render(row, linear)?;
        painted(area, self.extent(), |x, y| {
            let own = source.get(x, y);
            let place = luma_of(own).clamp(0.0, 1.0) * (row.width - 1) as f32;
            let (first, share) = (place.floor(), place.fract());
            let at = |step: i64| table.get_clamped(row.x + first as i64 + step, row.y);
            mixed(at(0), at(1), share).map(|part| part * own[3])
        })
    }
}
