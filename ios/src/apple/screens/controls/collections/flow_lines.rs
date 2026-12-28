//! Where a flow layout puts things: heads, lines of items side by side, and feet, section after section.
//!
//! Used by `super::flow`. Uses `graphics::geometry` and `controls::helpers::Insets`.
//!
//! Everything is worked out as if the content scrolled down; for one that scrolls sideways the axes are swapped on
//! the way in and out.
//!
//! Main parts, in order: `Wishes` and `Part`, `Flow`, one section, a line, and what lies in a rectangle.

use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::helpers::Insets;

/// How large the items of a section are.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Sizes {
    Same(Size),
    Each(Vec<Size>),
}

/// What a game wants for one section.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Wishes {
    pub(super) count: usize,
    pub(super) sizes: Sizes,
    pub(super) inset: Insets,
    pub(super) line_gap: f64,
    pub(super) item_gap: f64,
    /// How long head and foot are in the direction of scrolling.
    pub(super) head: f64,
    pub(super) foot: f64,
}

/// Items `first..end` between two places along the scroll.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Line {
    first: usize,
    end: usize,
    pub top: f64,
    bottom: f64,
}

/// One section's place; all rectangles as if the content scrolled down.
#[derive(Clone, PartialEq, Debug)]
struct Part {
    top: f64,
    bottom: f64,
    head: Rect,
    foot: Rect,
    items: Vec<Rect>,
    lines: Vec<Line>,
}

/// A whole flow layout worked out.
#[derive(Clone, PartialEq, Debug, Default)]
pub(super) struct Flow {
    sideways: bool,
    wide: f64,
    parts: Vec<Part>,
}

/// Which piece of a section a rectangle is for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Piece {
    Head,
    Item(usize),
    Foot,
}

fn swap_size(size: Size) -> Size {
    Size {
        width: size.height,
        height: size.width,
    }
}

fn swap(rect: Rect) -> Rect {
    Rect {
        origin: Point {
            x: rect.origin.y,
            y: rect.origin.x,
        },
        size: swap_size(rect.size),
    }
}

fn swap_insets(insets: Insets) -> Insets {
    Insets {
        top: insets.left,
        left: insets.top,
        bottom: insets.right,
        right: insets.bottom,
    }
}

impl Flow {
    /// `room` is the size of the view without its content insets, `scale` how many pixels a point has.
    pub(super) fn new(sideways: bool, room: Size, scale: f64, wishes: &[Wishes]) -> Self {
        let wide = if sideways { room.height } else { room.width };
        let mut flow = Flow {
            sideways,
            wide,
            parts: Vec::with_capacity(wishes.len()),
        };
        let mut top = 0.0;
        for wish in wishes {
            let part = flow.part(wish, top, scale);
            top = part.bottom;
            flow.parts.push(part);
        }
        flow
    }

    pub(super) fn size(&self) -> Size {
        let long = self.parts.last().map_or(0.0, |part| part.bottom);
        let size = Size {
            width: self.wide,
            height: long,
        };
        if self.sideways {
            swap_size(size)
        } else {
            size
        }
    }

    // ----- One section -----

    fn part(&self, wish: &Wishes, top: f64, scale: f64) -> Part {
        let turn = |size: Size| if self.sideways { swap_size(size) } else { size };
        let inset = match self.sideways {
            true => swap_insets(wish.inset),
            false => wish.inset,
        };
        let head = Rect::new(0.0, top, if wish.head > 0.0 { self.wide } else { 0.0 }, wish.head);
        let mut part = Part {
            top,
            bottom: top,
            head,
            foot: head,
            items: Vec::with_capacity(wish.count),
            lines: Vec::new(),
        };
        let mut below = top + wish.head + inset.top;
        let room = self.wide - inset.left - inset.right;
        let size_of = |item: usize| match &wish.sizes {
            Sizes::Same(size) => turn(*size),
            Sizes::Each(sizes) => turn(sizes.get(item).copied().unwrap_or_default()),
        };
        let is_same = match &wish.sizes {
            Sizes::Same(_) => true,
            Sizes::Each(all) => all.first().is_none_or(|head| all.iter().all(|other| other == head)),
        };
        let mut first = 0;
        let mut last_gap = None;
        while first < wish.count {
            if first > 0 {
                below += wish.line_gap;
            }
            let sizes = one_line(first..wish.count, room, wish.item_gap, &size_of);
            let end = first + sizes.len();
            let spread = match end == wish.count {
                false => Spread::Wide,
                true if is_same => last_gap.map_or(Spread::AsIfFull, Spread::Gap),
                true => Spread::Gap(wish.item_gap),
            };
            let line = Row {
                left: inset.left,
                top: below,
                room,
                scale,
            };
            let (gap, bottom) = line.place(&sizes, spread, wish.item_gap, &mut part.items);
            last_gap = last_gap.or(gap);
            part.lines.push(Line {
                first,
                end,
                top: below,
                bottom,
            });
            (first, below) = (end, bottom);
        }
        below += inset.bottom;
        part.foot = Rect::new(0.0, below, if wish.foot > 0.0 { self.wide } else { 0.0 }, wish.foot);
        part.bottom = below + wish.foot;
        part
    }

    // ----- What lies where -----

    fn turned(&self, rect: Rect) -> Rect {
        if self.sideways {
            swap(rect)
        } else {
            rect
        }
    }

    pub(super) fn sections(&self) -> usize {
        self.parts.len()
    }

    pub(super) fn frame(&self, section: usize, piece: Piece) -> Option<Rect> {
        let part = self.parts.get(section)?;
        let rect = match piece {
            Piece::Head => part.head,
            Piece::Foot => part.foot,
            Piece::Item(item) => *part.items.get(item)?,
        };
        Some(self.turned(rect))
    }

    /// The pieces that meet a rectangle, section by section.
    pub(super) fn pieces_in(&self, rect: Rect) -> Vec<(usize, Piece, Rect)> {
        let rect = self.turned(rect);
        let (top, bottom) = (rect.origin.y, rect.origin.y + rect.size.height);
        let from = self.parts.partition_point(|part| part.bottom <= top);
        let mut found = Vec::new();
        for (section, part) in self.parts.iter().enumerate().skip(from) {
            if part.top >= bottom {
                break;
            }
            let mut add = |piece: Piece, place: Rect| {
                if place.size.height > 0.0 && super::calls::meets(place, rect) {
                    found.push((section, piece, self.turned(place)));
                }
            };
            add(Piece::Head, part.head);
            let from = part.lines.partition_point(|line| line.bottom <= top);
            for line in part.lines[from..].iter().take_while(|line| line.top < bottom) {
                for item in line.first..line.end {
                    add(Piece::Item(item), part.items[item]);
                }
            }
            add(Piece::Foot, part.foot);
        }
        found
    }

    /// Where a head that stays in sight is while `shows` can be seen: never beyond its own section.
    pub(super) fn stuck_head(&self, section: usize, shows: Rect) -> Option<Rect> {
        let part = self.parts.get(section)?;
        let shows = self.turned(shows);
        let mut head = part.head;
        let limit = part.foot.origin.y - head.size.height;
        head.origin.y = head.origin.y.max(shows.origin.y.min(limit));
        Some(self.turned(head))
    }

    pub(super) fn stuck_foot(&self, section: usize, shows: Rect) -> Option<Rect> {
        let part = self.parts.get(section)?;
        let shows = self.turned(shows);
        let mut foot = part.foot;
        let limit = part.head.origin.y + part.head.size.height;
        let wanted = shows.origin.y + shows.size.height - foot.size.height;
        foot.origin.y = foot.origin.y.min(wanted.max(limit));
        Some(self.turned(foot))
    }
}

/// The sizes of as many items as fit beside each other, at least one.
fn one_line(items: std::ops::Range<usize>, room: f64, gap: f64, size_of: &dyn Fn(usize) -> Size) -> Vec<Size> {
    const SLACK: f64 = 0.001;
    let mut used = 0.0;
    let mut sizes = Vec::new();
    for item in items {
        let size = size_of(item);
        let more = if sizes.is_empty() { size.width } else { gap + size.width };
        if !sizes.is_empty() && used + more > room + SLACK {
            break;
        }
        used += more;
        sizes.push(size);
    }
    sizes
}

/// How the items of a line share its room.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Spread {
    /// From edge to edge.
    Wide,
    /// With this much between them, from the first edge on.
    Gap(f64),
    /// As a full line of these items would be.
    AsIfFull,
}

struct Row {
    left: f64,
    top: f64,
    room: f64,
    scale: f64,
}

impl Row {
    fn whole(&self, value: f64) -> f64 {
        (value * self.scale).round() / self.scale
    }

    /// Adds the places of a line's items; answers the gap a full line has, and where the line ends.
    fn place(&self, sizes: &[Size], spread: Spread, least: f64, items: &mut Vec<Rect>) -> (Option<f64>, f64) {
        let high = sizes.iter().fold(0.0, |high: f64, size| high.max(size.height));
        let used: f64 = sizes.iter().map(|size| size.width).sum();
        let first = sizes.first().map_or(0.0, |size| size.width);
        let full = match (((self.room + least) / (first + least)) + 0.001).floor() {
            fitting if fitting > 1.0 => (self.room - fitting * first) / (fitting - 1.0),
            _ => 0.0,
        };
        let is_alone = match spread {
            Spread::AsIfFull => first + least + first > self.room,
            Spread::Wide => sizes.len() == 1,
            Spread::Gap(gap) => gap.is_infinite() || (sizes.len() == 1 && first + least + first > self.room),
        };
        let gap = match spread {
            _ if is_alone => f64::INFINITY,
            Spread::Wide => (self.room - used) / (sizes.len() - 1) as f64,
            Spread::Gap(gap) => gap,
            Spread::AsIfFull => full,
        };
        let mut left = match is_alone {
            true => self.left + ((self.room - used) / 2.0).max(0.0),
            false => self.left,
        };
        for size in sizes {
            let top = self.top + (high - size.height) / 2.0;
            items.push(Rect::new(self.whole(left), self.whole(top), size.width, size.height));
            left += size.width + if gap.is_finite() { gap } else { 0.0 };
        }
        (Some(gap), self.top + high)
    }
}
