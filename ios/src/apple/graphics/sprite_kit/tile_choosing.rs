//! How the tiles of a map choose their pictures by what is around them, as Apple's maps do.
//!
//! Used by `super::tile_maps`. Uses `super::{bridge, tile_sets}`.
//!
//! Measured with rules for all 256 patterns: the neighbors at the sides must be just those a rule names, those at the
//! corners at least; beyond the edge everything counts as the same group. A painted tile that finds no rule paints
//! its neighbors, too. Tiles that find none afterwards go, and with them others that then find none.
//!
//! Main parts, in order: the neighbors of each kind of map, `paint`, `settle`, `settle_all` and `fill`.

use std::collections::VecDeque;

use super::tile_maps::{id_of, keep, Tile, TileMap, HEXAGONAL_FLAT, HEXAGONAL_POINTY};
use super::tile_sets::{first_definition, fitting_definition, Pattern};
use crate::apple_objects::runtime::Id;

type Step = (isize, isize);

/// The neighbors clockwise from the one above, in the order of `SKTileAdjacencyMask`'s bits.
const AROUND: [Step; 8] = [(0, 1), (1, 1), (1, 0), (1, -1), (0, -1), (-1, -1), (-1, 0), (-1, 1)];
const SIDES: isize = 0x55;
/// Those of a hexagon, for even and odd columns or rows.
const AROUND_FLAT: [[Step; 6]; 2] = [
    [(0, 1), (1, 0), (1, -1), (0, -1), (-1, -1), (-1, 0)],
    [(0, 1), (1, 1), (1, 0), (0, -1), (-1, 0), (-1, 1)],
];
const AROUND_POINTY: [[Step; 6]; 2] = [
    [(-1, 1), (0, 1), (1, 0), (0, -1), (-1, -1), (-1, 0)],
    [(0, 1), (1, 1), (1, 0), (1, -1), (0, -1), (-1, 0)],
];
const HEXAGON_SIDES: isize = 0x3F;

impl TileMap {
    /// The steps to a tile's neighbors, and the bits of those that share a side with it.
    fn neighbors(&self, column: isize, row: isize) -> (&'static [Step], isize) {
        match self.kind() {
            HEXAGONAL_FLAT => (&AROUND_FLAT[column.rem_euclid(2) as usize], HEXAGON_SIDES),
            HEXAGONAL_POINTY => (&AROUND_POINTY[row.rem_euclid(2) as usize], HEXAGON_SIDES),
            _ => (&AROUND, SIDES),
        }
    }

    fn places_around(&self, (column, row): Step) -> impl Iterator<Item = Step> + 'static {
        let steps = self.neighbors(column, row).0;
        steps.iter().map(move |(across, up)| (column + across, row + up))
    }

    /// Which neighbors of a place are of its own group.
    fn pattern(&self, (column, row): Step, group: Id) -> Pattern {
        let (steps, sides) = self.neighbors(column, row);
        let same = |&(across, up): &Step| {
            self.at(column + across, row + up)
                .is_none_or(|tile| id_of(&tile.group) == group)
        };
        let bits = steps.iter().enumerate();
        Pattern {
            same: bits.fold(0, |all, (bit, step)| all | isize::from(same(step)) << bit),
            sides,
        }
    }

    fn put_at(&mut self, (column, row): Step, tile: Tile) {
        if self.at(column, row).is_some() {
            self.put(row as usize * self.columns + column as usize, tile);
        }
    }

    /// The picture for a tile where it is, if its group has a rule for that.
    fn fitting(&self, place: Step) -> Option<Id> {
        let tile = self.at(place.0, place.1)?;
        let group = id_of(&tile.group);
        fitting_definition(group, &self.pattern(place, group), id_of(&tile.definition))
    }

    /// Lets tiles choose anew; those without a rule go (except `keep_place`, which keeps its group).
    fn settle(&mut self, places: impl IntoIterator<Item = Step>, keep_place: Option<Step>) {
        let mut waiting: VecDeque<Step> = places.into_iter().collect();
        while let Some(place) = waiting.pop_front() {
            let Some(tile) = self.at(place.0, place.1).filter(|tile| tile.group.is_some()) else {
                continue;
            };
            let (group, before) = (tile.group.clone(), id_of(&tile.definition));
            match self.fitting(place) {
                Some(definition) if definition == before => {}
                Some(definition) => {
                    let definition = keep(definition);
                    self.put_at(place, Tile { group, definition });
                }
                None if Some(place) == keep_place => {
                    self.put_at(
                        place,
                        Tile {
                            group,
                            definition: None,
                        },
                    );
                }
                None => {
                    self.put_at(place, Tile::default());
                    waiting.extend(self.places_around(place));
                }
            }
        }
    }

    pub(super) fn settle_all(&mut self) {
        self.is_raw = false;
        let (columns, rows) = (self.columns as isize, self.rows as isize);
        self.settle(
            (0..rows).flat_map(|row| (0..columns).map(move |column| (column, row))),
            None,
        );
    }

    /// Gives a place a group (0 takes it away).
    pub(super) fn paint(&mut self, group: Id, column: isize, row: isize) {
        let place = (column, row);
        if self.at(column, row).is_none() {
            return;
        }
        if !self.automapping {
            let definition = keep(first_definition(group));
            let group = keep(group);
            return self.put_at(place, Tile { group, definition });
        }
        if self.is_raw {
            self.settle_all();
        }
        let bare = || Tile {
            group: keep(group),
            definition: None,
        };
        self.put_at(place, bare());
        let around: Vec<Step> = self.places_around(place).collect();
        if group == 0 {
            return self.settle(around, None);
        }
        if let Some(definition) = self.fitting(place) {
            let tile = Tile {
                group: keep(group),
                definition: keep(definition),
            };
            self.put_at(place, tile);
            return self.settle(around, None);
        }
        around.iter().for_each(|&place| self.put_at(place, bare()));
        let mut touched = vec![place];
        touched.extend(&around);
        let further: Vec<Step> = touched.iter().flat_map(|&place| self.places_around(place)).collect();
        self.settle(touched.into_iter().chain(further), Some(place));
    }

    /// Fills the whole map: each tile shows what the group's first rule has until the next change.
    pub(super) fn fill(&mut self, group: Id) {
        self.is_raw = true;
        let kept = keep(group);
        for place in 0..self.tiles.len() {
            let tile = Tile {
                group: kept.clone(),
                definition: keep(first_definition(group)),
            };
            self.put(place, tile);
        }
    }
}
