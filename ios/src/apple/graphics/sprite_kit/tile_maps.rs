//! `SKTileMapNode`: a grid of tiles drawn as one node.
//!
//! Used by `sprite_kit::register`, `super::pieces` (which draws it), `super::node_query` (its box),
//! `super::node_copy` and `super::state` (which forgets it). Uses `super::{bridge, node, tile_sets}`,
//! `core_data::collections`, `shared::{counted, object}` and `apple_objects::runtime`.
//!
//! Main parts, in order: `TileMap` with its layouts and rules, the kept maps, `register`, makers, settings, and
//! the methods for single tiles.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::bridge::{color_object_or_make, read_color, RetainedObject};
use super::node::ensure_node;
use super::state::{CENTER_ANCHOR, DEFAULT_WHITE};
use super::tile_sets::fitting_definition;
use super::{BLEND_MODE_ALPHA, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_get;
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `NSUIntegerMax`: no such column or row.
const NOWHERE: isize = -1;
/// `SKTileSetType`.
const ISOMETRIC: isize = 1;
const HEXAGONAL_FLAT: isize = 2;
const HEXAGONAL_POINTY: isize = 3;
/// The eight neighbors clockwise from the one above, in the order of `SKTileAdjacencyMask`'s bits.
const AROUND: [(isize, isize); 8] = [(0, 1), (1, 1), (1, 0), (1, -1), (0, -1), (-1, -1), (-1, 0), (-1, 1)];
/// More tiles than this can't be meant.
const MOST_TILES: usize = 1 << 24;

type Held = Option<Arc<RetainedObject>>;

#[derive(Clone, Default)]
struct Tile {
    group: Held,
    definition: Held,
}

#[derive(Clone)]
pub(super) struct TileMap {
    set: Held,
    columns: usize,
    rows: usize,
    tile_size: Size,
    pub(super) anchor_point: Point,
    pub(super) color: [f64; 4],
    pub(super) color_blend_factor: f64,
    pub(super) blend_mode: isize,
    automapping: bool,
    tiles: Vec<Tile>,
    /// What was replaced: let go of once the maps are no longer locked, as that may end other objects.
    gone: Vec<Held>,
}

impl Default for TileMap {
    fn default() -> Self {
        TileMap {
            set: None,
            columns: 0,
            rows: 0,
            tile_size: Size::default(),
            anchor_point: CENTER_ANCHOR,
            color: DEFAULT_WHITE,
            color_blend_factor: 0.0,
            blend_mode: BLEND_MODE_ALPHA,
            automapping: true,
            tiles: Vec::new(),
            gone: Vec::new(),
        }
    }
}

static MAPS: Mutex<Option<HashMap<Id, TileMap>>> = Mutex::new(None);

fn keep(object: Id) -> Held {
    (object != 0).then(|| RetainedObject::keep(object))
}

fn id_of(held: &Held) -> Id {
    held.as_ref().map_or(0, |object| object.object())
}

impl TileMap {
    fn kind(&self) -> isize {
        match id_of(&self.set) {
            0 => 0,
            set => property_get(set, "type").unwrap_or(0) as isize,
        }
    }

    fn size(&self) -> Size {
        let (columns, rows) = (self.columns as f64, self.rows as f64);
        let Size { width, height } = self.tile_size;
        if self.columns == 0 || self.rows == 0 {
            return Size::default();
        }
        let (wide, high) = match self.kind() {
            ISOMETRIC => ((columns + rows) / 2.0, (columns + rows) / 2.0),
            HEXAGONAL_FLAT => (columns * 0.75 + 0.25, rows + if self.columns > 1 { 0.5 } else { 0.0 }),
            HEXAGONAL_POINTY => (columns + if self.rows > 1 { 0.5 } else { 0.0 }, rows * 0.75 + 0.25),
            _ => (columns, rows),
        };
        Size {
            width: wide * width,
            height: high * height,
        }
    }

    /// The box around the map, in the node's points.
    pub(super) fn rect(&self) -> Rect {
        let Size { width, height } = self.size();
        Rect::new(
            -width * self.anchor_point.x,
            -height * self.anchor_point.y,
            width,
            height,
        )
    }

    /// The middle of a tile. Columns of an isometric map go down to the right, its rows up to the right.
    fn center(&self, column: usize, row: usize) -> Point {
        let (across, up) = (column as f64, row as f64);
        let (x, y) = match self.kind() {
            ISOMETRIC => ((across + up + 1.0) / 2.0, (up - across + self.columns as f64) / 2.0),
            HEXAGONAL_FLAT => (across * 0.75 + 0.5, up + 0.5 + (column % 2) as f64 / 2.0),
            HEXAGONAL_POINTY => (across + 0.5 + (row % 2) as f64 / 2.0, up * 0.75 + 0.5),
            _ => (across + 0.5, up + 0.5),
        };
        let start = self.rect().origin;
        Point {
            x: start.x + x * self.tile_size.width,
            y: start.y + y * self.tile_size.height,
        }
    }

    /// The column and row under a point.
    fn place_of(&self, point: Point) -> Option<(usize, usize)> {
        let Size { width, height } = self.tile_size;
        if !(width > 0.0 && height > 0.0) {
            return None;
        }
        let start = self.rect().origin;
        let (x, y) = ((point.x - start.x) / width, (point.y - start.y) / height);
        let nearest = |first: f64, second: f64, room: (usize, usize)| {
            let (column, row) = (first.floor(), second.floor());
            let inside = column >= 0.0 && row >= 0.0 && column < room.0 as f64 && row < room.1 as f64;
            inside.then_some((column as usize, row as usize))
        };
        let room = (self.columns, self.rows);
        match self.kind() {
            ISOMETRIC => {
                let up = y - self.columns as f64 / 2.0;
                nearest(x - up, x + up, room)
            }
            HEXAGONAL_FLAT | HEXAGONAL_POINTY => {
                // The hexagon the point lies in, among those near by.
                let (column, row) = (x.max(0.0) as usize, y.max(0.0) as usize);
                let (column, row) = match self.kind() {
                    HEXAGONAL_FLAT => ((x.max(0.0) / 0.75) as usize, row),
                    _ => (column, (y.max(0.0) / 0.75) as usize),
                };
                let around = |place: usize, room: usize| place.saturating_sub(2)..place.saturating_add(2).min(room);
                let within = |&(column, row): &(usize, usize)| {
                    let center = self.center(column, row);
                    let (across, up) = ((center.x - point.x).abs() / width, (center.y - point.y).abs() / height);
                    let (long, short) = match self.kind() {
                        HEXAGONAL_FLAT => (across, up),
                        _ => (up, across),
                    };
                    short <= 0.5 && long + short / 2.0 <= 0.5
                };
                let rows = around(row, self.rows);
                around(column, self.columns)
                    .flat_map(|column| rows.clone().map(move |row| (column, row)))
                    .find(within)
            }
            _ => nearest(x, y, room),
        }
    }

    fn at(&self, column: isize, row: isize) -> Option<&Tile> {
        let (column, row) = (usize::try_from(column).ok()?, usize::try_from(row).ok()?);
        (column < self.columns && row < self.rows).then(|| &self.tiles[row * self.columns + column])
    }

    fn resize(&mut self, columns: usize, rows: usize) {
        if columns.checked_mul(rows).is_none_or(|count| count > MOST_TILES) {
            crate::log!("SpriteKit: a tile map of {columns} by {rows} tiles is not made");
            return;
        }
        let mut tiles = vec![Tile::default(); columns * rows];
        for row in 0..rows.min(self.rows) {
            for column in 0..columns.min(self.columns) {
                tiles[row * columns + column] = std::mem::take(&mut self.tiles[row * self.columns + column]);
            }
        }
        let left = std::mem::replace(&mut self.tiles, tiles);
        self.gone
            .extend(left.into_iter().flat_map(|tile| [tile.group, tile.definition]));
        (self.columns, self.rows) = (columns, rows);
    }

    fn put(&mut self, place: usize, tile: Tile) {
        let old = std::mem::replace(&mut self.tiles[place], tile);
        self.gone.extend([old.group, old.definition]);
    }

    /// Which neighbors of a place are of `group`, as bits.
    fn around(&self, column: isize, row: isize, group: Id) -> isize {
        AROUND.iter().enumerate().fold(0, |bits, (bit, &(across, up))| {
            let same = self
                .at(column + across, row + up)
                .is_some_and(|tile| group != 0 && id_of(&tile.group) == group);
            bits | isize::from(same) << bit
        })
    }

    /// Lets the group of a place choose its picture by what is around it.
    fn choose(&mut self, column: isize, row: isize) {
        let Some(group) = self.at(column, row).map(|tile| id_of(&tile.group)) else {
            return;
        };
        let around = self.around(column, row, group);
        let definition = match group {
            0 => 0,
            group => fitting_definition(group, around),
        };
        let place = row as usize * self.columns + column as usize;
        if id_of(&self.tiles[place].definition) != definition {
            let group = self.tiles[place].group.clone();
            let definition = keep(definition);
            self.put(place, Tile { group, definition });
        }
    }

    fn set_group(&mut self, group: Id, column: isize, row: isize) {
        if self.at(column, row).is_none() {
            return;
        }
        let tile = Tile {
            group: keep(group),
            definition: None,
        };
        self.put(row as usize * self.columns + column as usize, tile);
        self.choose(column, row);
        if self.automapping {
            for (across, up) in AROUND {
                self.choose(column + across, row + up);
            }
        }
    }

    /// Every tile with a picture: its definition and its middle, those further up first.
    pub(super) fn shown(&self) -> impl Iterator<Item = (Id, Point)> + '_ {
        let columns = self.columns;
        (0..self.rows).rev().flat_map(move |row| {
            (0..columns).filter_map(move |column| {
                let definition = id_of(&self.tiles[row * columns + column].definition);
                (definition != 0).then(|| (definition, self.center(column, row)))
            })
        })
    }
}

// ----- The kept maps -----

/// Reads a map; `None` for a node that is none.
pub(super) fn read_map<Answer>(node: Id, ask: impl FnOnce(&TileMap) -> Answer) -> Option<Answer> {
    let maps = MAPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    maps.as_ref()?.get(&node).map(ask)
}

fn change(node: Id, work: impl FnOnce(&mut TileMap)) {
    let mut maps = MAPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let map = maps.get_or_insert_with(HashMap::new).entry(node).or_default();
    work(map);
    let gone = std::mem::take(&mut map.gone);
    drop(maps);
    drop(gone);
}

pub(super) fn copy_map(from: Id, to: Id) {
    if let Some(map) = read_map(from, Clone::clone) {
        let mut maps = MAPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let old = maps.get_or_insert_with(HashMap::new).insert(to, map);
        drop(maps);
        drop(old);
    }
}

pub(super) fn forget_map(node: Id) {
    let mut maps = MAPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let old = maps.as_mut().and_then(|maps| maps.remove(&node));
    drop(maps);
    drop(old);
}

pub(super) fn register() {
    let class = define_class("SKTileMapNode", "SKNode", OBJECT_INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("tileMapNodeWithTileSet:columns:rows:tileSize:", with_set as usize),
            (
                "tileMapNodeWithTileSet:columns:rows:tileSize:fillWithTileGroup:",
                with_set_filled as usize,
            ),
            (
                "tileMapNodeWithTileSet:columns:rows:tileSize:tileGroupLayout:",
                with_set_laid_out as usize,
            ),
        ],
    );
    methods(
        class,
        &[
            ("initWithTileSet:columns:rows:tileSize:", init_set as usize),
            (
                "initWithTileSet:columns:rows:tileSize:fillWithTileGroup:",
                init_set_filled as usize,
            ),
            (
                "initWithTileSet:columns:rows:tileSize:tileGroupLayout:",
                init_set_laid_out as usize,
            ),
            ("tileSet", tile_set as usize),
            ("setTileSet:", set_tile_set as usize),
            ("numberOfColumns", columns as usize),
            ("setNumberOfColumns:", set_columns as usize),
            ("numberOfRows", rows as usize),
            ("setNumberOfRows:", set_rows as usize),
            ("tileSize", tile_size as usize),
            ("setTileSize:", set_tile_size as usize),
            ("mapSize", map_size as usize),
            ("anchorPoint", anchor_point as usize),
            ("setAnchorPoint:", set_anchor_point as usize),
            ("color", color as usize),
            ("setColor:", set_color as usize),
            ("colorBlendFactor", blend_factor as usize),
            ("setColorBlendFactor:", set_blend_factor as usize),
            ("blendMode", blend_mode as usize),
            ("setBlendMode:", set_blend_mode as usize),
            ("enableAutomapping", automapping as usize),
            ("setEnableAutomapping:", set_automapping as usize),
            ("fillWithTileGroup:", fill as usize),
            ("tileGroupAtColumn:row:", group_at as usize),
            ("tileDefinitionAtColumn:row:", definition_at as usize),
            ("setTileGroup:forColumn:row:", set_group as usize),
            (
                "setTileGroup:andTileDefinition:forColumn:row:",
                set_group_and_definition as usize,
            ),
            ("tileColumnIndexFromPosition:", column_at_position as usize),
            ("tileRowIndexFromPosition:", row_at_position as usize),
            ("centerOfTileAtColumn:row:", center_of_tile as usize),
        ],
    );
    stored_settings(
        class,
        &[
            ("shader", Setting::Object),
            ("attributeValues", Setting::Copied),
            ("lightingBitMask", Setting::Integer(0)),
        ],
    );
}

// ----- Makers -----

extern "C" fn init_set(this: Id, _: Sel, set: Id, columns: usize, rows: usize, size: Size) -> Id {
    ensure_node(this);
    change(this, |map| {
        let old = std::mem::replace(&mut map.set, keep(set));
        map.gone.push(old);
        map.tile_size = size;
        map.resize(columns, rows);
    });
    this
}

extern "C" fn init_set_filled(this: Id, sel: Sel, set: Id, columns: usize, rows: usize, size: Size, group: Id) -> Id {
    init_set(this, sel, set, columns, rows, size);
    fill(this, sel, group);
    this
}

/// The layout names the groups row by row, from the first column of the first row on.
extern "C" fn init_set_laid_out(
    this: Id,
    sel: Sel,
    set: Id,
    columns: usize,
    rows: usize,
    size: Size,
    layout: Id,
) -> Id {
    init_set(this, sel, set, columns, rows, size);
    let groups = collections::array_items(layout);
    change(this, |map| {
        for (tile, group) in map.tiles.iter_mut().zip(groups) {
            tile.group = keep(group);
        }
        choose_all(map);
    });
    this
}

/// What a file holds of a map: its settings, and each tile's group and picture (0 for none).
pub(super) struct SavedMap {
    pub(super) set: Id,
    pub(super) columns: usize,
    pub(super) rows: usize,
    pub(super) tile_size: Size,
    pub(super) anchor_point: Option<Point>,
    pub(super) color: Option<[f64; 4]>,
    pub(super) color_blend_factor: f64,
    pub(super) blend_mode: isize,
    pub(super) automapping: bool,
    pub(super) tiles: Vec<(Id, Id)>,
}

pub(super) fn fill_from_saved(node: Id, saved: SavedMap) {
    init_set(node, 0, saved.set, saved.columns, saved.rows, saved.tile_size);
    change(node, |map| {
        map.anchor_point = saved.anchor_point.unwrap_or(map.anchor_point);
        map.color = saved.color.unwrap_or(map.color);
        map.color_blend_factor = saved.color_blend_factor;
        map.blend_mode = saved.blend_mode;
        map.automapping = saved.automapping;
        for (tile, (group, definition)) in map.tiles.iter_mut().zip(saved.tiles) {
            (tile.group, tile.definition) = (keep(group), keep(definition));
        }
    });
}

fn choose_all(map: &mut TileMap) {
    for row in 0..map.rows {
        for column in 0..map.columns {
            map.choose(column as isize, row as isize);
        }
    }
}

fn new(class: Class) -> Id {
    counted::autorelease(runtime::alloc_instance(class))
}

extern "C" fn with_set(class: Class, sel: Sel, set: Id, columns: usize, rows: usize, size: Size) -> Id {
    init_set(new(class), sel, set, columns, rows, size)
}

extern "C" fn with_set_filled(
    class: Class,
    sel: Sel,
    set: Id,
    columns: usize,
    rows: usize,
    size: Size,
    group: Id,
) -> Id {
    init_set_filled(new(class), sel, set, columns, rows, size, group)
}

extern "C" fn with_set_laid_out(
    class: Class,
    sel: Sel,
    set: Id,
    columns: usize,
    rows: usize,
    size: Size,
    layout: Id,
) -> Id {
    init_set_laid_out(new(class), sel, set, columns, rows, size, layout)
}

// ----- Settings -----

extern "C" fn tile_set(this: Id, _: Sel) -> Id {
    read_map(this, |map| id_of(&map.set)).unwrap_or(0)
}

extern "C" fn set_tile_set(this: Id, _: Sel, set: Id) {
    change(this, |map| {
        let old = std::mem::replace(&mut map.set, keep(set));
        map.gone.push(old);
    });
}

extern "C" fn columns(this: Id, _: Sel) -> usize {
    read_map(this, |map| map.columns).unwrap_or(0)
}

extern "C" fn set_columns(this: Id, _: Sel, columns: usize) {
    change(this, |map| map.resize(columns, map.rows));
}

extern "C" fn rows(this: Id, _: Sel) -> usize {
    read_map(this, |map| map.rows).unwrap_or(0)
}

extern "C" fn set_rows(this: Id, _: Sel, rows: usize) {
    change(this, |map| map.resize(map.columns, rows));
}

extern "C" fn tile_size(this: Id, _: Sel) -> Size {
    read_map(this, |map| map.tile_size).unwrap_or_default()
}

extern "C" fn set_tile_size(this: Id, _: Sel, size: Size) {
    change(this, |map| map.tile_size = size);
}

extern "C" fn map_size(this: Id, _: Sel) -> Size {
    read_map(this, TileMap::size).unwrap_or_default()
}

extern "C" fn anchor_point(this: Id, _: Sel) -> Point {
    read_map(this, |map| map.anchor_point).unwrap_or(CENTER_ANCHOR)
}

extern "C" fn set_anchor_point(this: Id, _: Sel, anchor: Point) {
    change(this, |map| map.anchor_point = anchor);
}

extern "C" fn color(this: Id, _: Sel) -> Id {
    color_object_or_make(0, read_map(this, |map| map.color).unwrap_or(DEFAULT_WHITE))
}

extern "C" fn set_color(this: Id, _: Sel, color: Id) {
    let color = read_color(color, DEFAULT_WHITE);
    change(this, |map| map.color = color);
}

extern "C" fn blend_factor(this: Id, _: Sel) -> f64 {
    read_map(this, |map| map.color_blend_factor).unwrap_or(0.0)
}

extern "C" fn set_blend_factor(this: Id, _: Sel, factor: f64) {
    change(this, |map| map.color_blend_factor = factor.clamp(0.0, 1.0));
}

extern "C" fn blend_mode(this: Id, _: Sel) -> isize {
    read_map(this, |map| map.blend_mode).unwrap_or(BLEND_MODE_ALPHA)
}

extern "C" fn set_blend_mode(this: Id, _: Sel, mode: isize) {
    change(this, |map| map.blend_mode = mode);
}

extern "C" fn automapping(this: Id, _: Sel) -> bool {
    read_map(this, |map| map.automapping).unwrap_or(true)
}

extern "C" fn set_automapping(this: Id, _: Sel, on: u8) {
    change(this, |map| map.automapping = on != 0);
}

// ----- Single tiles -----

extern "C" fn fill(this: Id, _: Sel, group: Id) {
    change(this, |map| {
        let group = keep(group);
        for place in 0..map.tiles.len() {
            let tile = Tile {
                group: group.clone(),
                definition: None,
            };
            map.put(place, tile);
        }
        choose_all(map);
    });
}

extern "C" fn group_at(this: Id, _: Sel, column: isize, row: isize) -> Id {
    read_map(this, |map| map.at(column, row).map_or(0, |tile| id_of(&tile.group))).unwrap_or(0)
}

extern "C" fn definition_at(this: Id, _: Sel, column: isize, row: isize) -> Id {
    read_map(this, |map| {
        map.at(column, row).map_or(0, |tile| id_of(&tile.definition))
    })
    .unwrap_or(0)
}

extern "C" fn set_group(this: Id, _: Sel, group: Id, column: isize, row: isize) {
    change(this, |map| map.set_group(group, column, row));
}

extern "C" fn set_group_and_definition(this: Id, _: Sel, group: Id, definition: Id, column: isize, row: isize) {
    change(this, |map| {
        if map.at(column, row).is_some() {
            let place = row as usize * map.columns + column as usize;
            let tile = Tile {
                group: keep(group),
                definition: keep(definition),
            };
            map.put(place, tile);
        }
    });
}

extern "C" fn column_at_position(this: Id, _: Sel, position: Point) -> isize {
    let place = read_map(this, |map| map.place_of(position)).flatten();
    place.map_or(NOWHERE, |(column, _)| column as isize)
}

extern "C" fn row_at_position(this: Id, _: Sel, position: Point) -> isize {
    let place = read_map(this, |map| map.place_of(position)).flatten();
    place.map_or(NOWHERE, |(_, row)| row as isize)
}

extern "C" fn center_of_tile(this: Id, _: Sel, column: usize, row: usize) -> Point {
    read_map(this, |map| map.center(column, row)).unwrap_or_default()
}
