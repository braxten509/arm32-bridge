//! Fits items into one group of a compositional layout.
//!
//! Used by `super::sections`. Uses `super::reading` and `graphics::geometry`.
//!
//! A group repeats its items until no more fits. The last one of a section may run out of cells: the places that
//! stay empty still count for how the others share the room.
//!
//! Main parts, in order: `Supply`, `Cell` and `Block`, solving any item, a cell, a row of items, a custom group, and
//! views beside items.

use super::reading::{Anchor, Around, Badge, Gap, Inside, Item, Long};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::helpers::Insets;
use crate::apple_objects::runtime::Id;

/// More items than this in one group are a mistake, such as items without any length.
const MOST: usize = 4096;
const SLACK: f64 = 0.01;
// `NSDirectionalRectEdge`
const TOP: usize = 1;
const LEADING: usize = 1 << 1;
const BOTTOM: usize = 1 << 2;
const TRAILING: usize = 1 << 3;

/// The items a section still has, and what their views said about their sizes.
pub(super) struct Supply<'asked> {
    pub(super) next: usize,
    pub(super) end: usize,
    /// The size the cell of an item chose.
    pub(super) cell: &'asked dyn Fn(usize) -> Option<Size>,
    /// The size the view of a kind beside an item chose.
    pub(super) badge: &'asked dyn Fn(&str, usize) -> Option<Size>,
    /// What the block of a custom group answers for a room.
    pub(super) custom: &'asked dyn Fn(Id, Size) -> Vec<(Rect, isize)>,
    /// Next supplementary index per kind for groups in this section.
    pub(super) group_badges: std::collections::HashMap<String, usize>,
}

#[derive(Clone, PartialEq, Debug)]
pub(super) struct Cell {
    pub(super) item: usize,
    pub(super) frame: Rect,
    pub(super) depth: isize,
    /// Whether its view chooses the width and the height.
    pub(super) free: (bool, bool),
}

/// A view beside item `item`, or beside the group that begins with it.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Beside {
    pub(super) item: usize,
    pub(super) kind: String,
    pub(super) frame: Rect,
    pub(super) depth: isize,
    pub(super) free: (bool, bool),
}

/// A solved item or group, measured from its own corner.
#[derive(Clone, PartialEq, Debug, Default)]
pub(super) struct Block {
    pub(super) size: Size,
    pub(super) cells: Vec<Cell>,
    pub(super) badges: Vec<Beside>,
    /// How much of its length is only there for cells that do not exist.
    pub(super) empty: f64,
    /// Whether a group's length runs downwards.
    pub(super) runs_down: bool,
}

fn shifted(rect: Rect, by: Point) -> Rect {
    Rect::new(
        rect.origin.x + by.x,
        rect.origin.y + by.y,
        rect.size.width,
        rect.size.height,
    )
}

pub(super) fn inset_by(rect: Rect, insets: Insets) -> Rect {
    Rect::new(
        rect.origin.x + insets.left,
        rect.origin.y + insets.top,
        (rect.size.width - insets.left - insets.right).max(0.0),
        (rect.size.height - insets.top - insets.bottom).max(0.0),
    )
}

fn whole(size: Size) -> Rect {
    Rect {
        origin: Point::default(),
        size,
    }
}

impl Block {
    fn take(&mut self, other: Block, at: Point) {
        let cells = other.cells.into_iter().map(|cell| Cell {
            frame: shifted(cell.frame, at),
            ..cell
        });
        self.cells.extend(cells);
        let badges = other.badges.into_iter().map(|badge| Beside {
            frame: shifted(badge.frame, at),
            ..badge
        });
        self.badges.extend(badges);
    }
}

// ----- Any item -----

/// Solves an item in the room it is given; `forced` is a size it has to have instead of its own.
pub(super) fn solve(item: &Item, room: Size, forced: (Option<f64>, Option<f64>), supply: &mut Supply) -> Block {
    let first = supply.next;
    let mut block = match &item.inside {
        Inside::Cell => solve_cell(item, room, forced, supply),
        Inside::Items { .. } => solve_items(item, room, forced, supply),
        Inside::Custom(provider) => solve_custom(item, *provider, room, forced, supply),
    };
    if supply.next > first {
        let is_group = !matches!(item.inside, Inside::Cell);
        for badge in &item.badges {
            let index = if is_group {
                let entry = supply.group_badges.entry(badge.kind.clone()).or_insert(0);
                let current = *entry;
                *entry += 1;
                current
            } else {
                first
            };
            let container = inset_by(whole(block.size), item.insets);
            block.badges.push(place_badge(badge, container, index, supply));
        }
    }
    block
}

fn own_size(item: &Item, room: Size, forced: (Option<f64>, Option<f64>)) -> Size {
    Size {
        width: forced.0.unwrap_or_else(|| item.wide.within(room)),
        height: forced.1.unwrap_or_else(|| item.high.within(room)),
    }
}

fn solve_cell(item: &Item, room: Size, forced: (Option<f64>, Option<f64>), supply: &mut Supply) -> Block {
    let mut size = own_size(item, room, forced);
    let free = (item.wide.is_free(), item.high.is_free());
    if supply.next >= supply.end {
        return Block {
            size,
            ..Block::default()
        };
    }
    let index = supply.next;
    supply.next += 1;
    if let Some(chosen) = (supply.cell)(index).filter(|_| free != (false, false)) {
        if free.0 && forced.0.is_none() {
            size.width = chosen.width + item.insets.left + item.insets.right;
        }
        if free.1 && forced.1.is_none() {
            size.height = chosen.height + item.insets.top + item.insets.bottom;
        }
    }
    let cell = Cell {
        item: index,
        frame: inset_by(whole(size), item.insets),
        depth: 0,
        free,
    };
    Block {
        size,
        cells: vec![cell],
        ..Block::default()
    }
}

// ----- A row of items -----

/// One direction of a size, and the other.
fn split(size: Size, down: bool) -> (f64, f64) {
    if down {
        (size.height, size.width)
    } else {
        (size.width, size.height)
    }
}

fn join(along: f64, across: f64, down: bool) -> Size {
    if down {
        Size {
            width: across,
            height: along,
        }
    } else {
        Size {
            width: along,
            height: across,
        }
    }
}

/// The spaces around an item: before and after it in the row, and at its other two sides.
fn gaps(around: Around, down: bool) -> [Gap; 4] {
    if down {
        [around.top, around.bottom, around.leading, around.trailing]
    } else {
        [around.leading, around.trailing, around.top, around.bottom]
    }
}

struct Piece<'item> {
    item: &'item Item,
    block: Block,
    exists: bool,
}

fn solve_items(item: &Item, room: Size, forced: (Option<f64>, Option<f64>), supply: &mut Supply) -> Block {
    let Inside::Items {
        items,
        down,
        count,
        evenly,
        gap,
    } = &item.inside
    else {
        return Block::default();
    };
    let (down, count, gap) = (*down, *count, *gap);
    let mut size = own_size(item, room, forced);
    let inner = inset_by(whole(size), item.insets).size;
    let (mut length, breadth) = split(inner, down);
    if count > 1 {
        length = (length - gap.least * (count - 1) as f64).max(0.0);
    }
    let inner = join(length, breadth, down);
    let each = (*evenly && count > 0).then(|| length / count as f64);
    let limit = if count > 0 { f64::INFINITY } else { length };
    let start = supply.next;
    let pieces = fill(items, inner, (limit, count, each), (gap, down), supply);
    let pieces = make_alike(pieces, inner, each, down, start, supply);
    let free = if down { item.high } else { item.wide }.is_free() && forced == (None, None);
    let free_across = if down { item.wide } else { item.high }.is_free() && forced == (None, None);
    let mut block = lay_row(
        &pieces,
        if free { None } else { Some(limit.min(length)) },
        breadth,
        gap,
        down,
    );
    block.0.runs_down = down;
    let (along, across) = split(size, down);
    let (before, after) = split(
        Size {
            width: item.insets.left + item.insets.right,
            height: item.insets.top + item.insets.bottom,
        },
        down,
    );
    let (used, broad) = split(block.1, down);
    let partial = pieces.iter().any(|piece| !piece.exists);
    size = join(
        if free { used + before } else { along },
        if free_across {
            broad + after
        } else if partial && after > 0.0 {
            broad
        } else {
            across
        },
        down,
    );
    let mut whole_block = Block {
        size,
        empty: block.0.empty,
        runs_down: down,
        ..Block::default()
    };
    let corner = Point {
        x: item.insets.left,
        y: item.insets.top,
    };
    whole_block.take(block.0, corner);
    whole_block
}

/// Repeats the items as often as they fit, or as often as is asked for.
fn fill<'item>(
    items: &'item [Item],
    inner: Size,
    (limit, count, each): (f64, usize, Option<f64>),
    (gap, down): (Gap, bool),
    supply: &mut Supply,
) -> Vec<Piece<'item>> {
    let mut pieces: Vec<Piece> = Vec::new();
    let mut used = 0.0;
    if items.is_empty() {
        return pieces;
    }
    loop {
        if pieces.len() == MOST || (count > 0 && pieces.len() == count) {
            break;
        }
        let item = &items[pieces.len() % items.len()];
        let before = (supply.next, supply.next < supply.end);
        let forced = if down { (None, each) } else { (each, None) };
        let block = solve(item, inner, forced, supply);
        let [first, last, ..] = gaps(item.around, down);
        let (long, _) = split(block.size, down);
        let more = first.least + long + last.least + if pieces.is_empty() { 0.0 } else { gap.least };
        if count == 0 && !pieces.is_empty() && used + more > limit + SLACK {
            supply.next = before.0;
            break;
        }
        used += more;
        // Items without a length would never fill the row.
        if long <= 0.0 && !before.1 {
            break;
        }
        pieces.push(Piece {
            item,
            block,
            exists: before.1,
        });
    }
    pieces
}

/// Gives those that shall be as large as the largest beside them that size.
fn make_alike<'item>(
    pieces: Vec<Piece<'item>>,
    inner: Size,
    each: Option<f64>,
    down: bool,
    start: usize,
    supply: &mut Supply,
) -> Vec<Piece<'item>> {
    let across = |item: &Item| if down { item.wide } else { item.high };
    if !pieces.iter().any(|piece| matches!(across(piece.item), Long::Alike(_))) {
        return pieces;
    }
    let broad = |piece: &Piece| split(piece.block.size, down).1;
    let existing = pieces.iter().filter(|piece| piece.exists);
    let most = existing.map(broad).fold(0.0, f64::max);
    supply.next = start;
    let solve_again = |piece: Piece<'item>| {
        let mut forced = if down { (None, each) } else { (each, None) };
        if matches!(across(piece.item), Long::Alike(_)) {
            *(if down { &mut forced.0 } else { &mut forced.1 }) = Some(most);
        }
        Piece {
            block: solve(piece.item, inner, forced, supply),
            ..piece
        }
    };
    pieces.into_iter().map(solve_again).collect()
}

/// Puts pieces one after another and shares what is left among the spaces that grow; also answers the size used.
fn lay_row(pieces: &[Piece], length: Option<f64>, breadth: f64, gap: Gap, down: bool) -> (Block, Size) {
    let mut used = 0.0;
    let mut growing = 0;
    for (place, piece) in pieces.iter().enumerate() {
        let [first, last, ..] = gaps(piece.item.around, down);
        used += first.least + split(piece.block.size, down).0 + last.least;
        growing += usize::from(first.grows) + usize::from(last.grows);
        if place > 0 {
            used += gap.least;
            growing += usize::from(gap.grows);
        }
    }
    let rest = length.map_or(0.0, |length| length - used);
    let extra = if growing > 0 && rest > 0.0 && rest.is_finite() {
        rest / growing as f64
    } else {
        0.0
    };
    let long = |gap: Gap| gap.least + if gap.grows { extra } else { 0.0 };
    let mut row = Block::default();
    let (mut at, mut broad, mut full) = (0.0, 0.0f64, 0.0);
    for (place, piece) in pieces.iter().enumerate() {
        let [first, last, near, far] = gaps(piece.item.around, down);
        let (piece_long, piece_broad) = split(piece.block.size, down);
        let start = at + if place > 0 { long(gap) } else { 0.0 } + long(first);
        let spare = (breadth - piece_broad - near.least - far.least).max(0.0);
        let sideways = near.least
            + match (near.grows, far.grows) {
                (true, true) => spare / 2.0,
                (true, false) => spare,
                _ => 0.0,
            };
        let corner = join(start, sideways, down);
        at = start + piece_long + long(last);
        if piece.exists {
            full = at;
            broad = broad.max(near.least + piece_broad + far.least);
            let corner = Point {
                x: corner.width,
                y: corner.height,
            };
            row.take(piece.block.clone(), corner);
        }
    }
    row.empty = at - full;
    (row, join(full, broad, down))
}

// ----- A custom group -----

fn solve_custom(
    item: &Item,
    provider: Id,
    room: Size,
    forced: (Option<f64>, Option<f64>),
    supply: &mut Supply,
) -> Block {
    let size = own_size(item, room, forced);
    let inner = inset_by(whole(size), item.insets);
    let places = (supply.custom)(provider, inner.size);
    let mut block = Block {
        size,
        runs_down: true,
        ..Block::default()
    };
    let mut bottom: f64 = 0.0;
    let all = places.len();
    for (frame, depth) in places {
        if supply.next >= supply.end {
            break;
        }
        bottom = bottom.max(inner.origin.y + frame.origin.y + frame.size.height);
        block.cells.push(Cell {
            item: supply.next,
            frame: shifted(frame, inner.origin),
            depth,
            free: (false, false),
        });
        supply.next += 1;
    }
    if block.cells.len() < all {
        block.empty = (size.height - bottom).max(0.0);
    }
    block
}

// ----- Views beside items -----

/// The point of a box that edges name: the middle where they name none.
fn spot(size: Size, edges: usize) -> Point {
    let along = |first: usize, last: usize, long: f64| match (edges & first != 0, edges & last != 0) {
        (true, false) => 0.0,
        (false, true) => long,
        _ => long / 2.0,
    };
    Point {
        x: along(LEADING, TRAILING, size.width),
        y: along(TOP, BOTTOM, size.height),
    }
}

fn moved_by(anchor: Anchor, size: Size) -> Point {
    match anchor.is_shared {
        true => Point {
            x: anchor.offset.x * size.width,
            y: anchor.offset.y * size.height,
        },
        false => anchor.offset,
    }
}

pub(super) fn badge_size(badge: &Badge, room: Size, chosen: Option<Size>) -> Size {
    let mut size = Size {
        width: badge.wide.within(room),
        height: badge.high.within(room),
    };
    if let Some(chosen) = chosen {
        if badge.wide.is_free() {
            size.width = chosen.width + badge.insets.left + badge.insets.right;
        }
        if badge.high.is_free() {
            size.height = chosen.height + badge.insets.top + badge.insets.bottom;
        }
    }
    size
}

fn place_badge(badge: &Badge, container: Rect, item: usize, supply: &Supply) -> Beside {
    let size = badge_size(badge, container.size, (supply.badge)(&badge.kind, item));
    let there = spot(container.size, badge.anchor.edges);
    let own = badge.own_anchor.unwrap_or(Anchor {
        edges: badge.anchor.edges,
        ..Anchor::default()
    });
    let here = spot(size, own.edges);
    let (first, second) = (moved_by(badge.anchor, size), moved_by(own, size));
    let frame = Rect::new(
        container.origin.x + there.x - here.x + first.x + second.x,
        container.origin.y + there.y - here.y + first.y + second.y,
        size.width,
        size.height,
    );
    Beside {
        item,
        kind: badge.kind.clone(),
        frame: inset_by(frame, badge.insets),
        depth: badge.depth,
        free: (badge.wide.is_free(), badge.high.is_free()),
    }
}
