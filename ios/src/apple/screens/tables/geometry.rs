//! Section-level geometry and Fenwick prefix-sum index for `UITableView`.
//!
//! Used by `super`, `super::display`, `super::sections`, `super::band_sizing`, and `super::changes`.
//! Uses `super::row_heights::SectionRows` and `crate::apple_objects::runtime::Id`.
//!
//! Section totals sit in a `Fenwick` tree so scrolling, range lookup, and single-row height edits
//! run in O(log N) even with 100,000 sections. Displayed section bands are tracked separately so
//! scrolling never scans off-screen sections.
//!
//! Main parts, in order: `BandState`, `Fenwick`, `SectionPlan`, `SectionSnapshot`, `TablePlan`,
//! and the global `PLANS` store.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

pub(super) use super::row_heights::SectionRows;
use crate::apple_objects::runtime::Id;

/// State of one section header or footer band.
#[derive(Clone, Copy, Default)]
pub(super) struct BandState {
    pub(super) height: f64,
    pub(super) measured: bool,
    pub(super) fixed: bool,
    pub(super) has_content: bool,
    pub(super) view: Id,
    pub(super) asked: bool,
    pub(super) on_show: bool,
}

/// Binary indexed tree over non-negative section heights for O(log N) prefix sums and updates.
#[derive(Clone, Default)]
struct Fenwick {
    values: Vec<f64>,
    tree: Vec<f64>,
    total: f64,
}

impl Fenwick {
    fn from_values(values: Vec<f64>) -> Self {
        let len = values.len();
        let mut tree = vec![0.0; len + 1];
        let mut total = 0.0;
        for (index, &value) in values.iter().enumerate() {
            total += value;
            let one = index + 1;
            tree[one] += value;
            let parent = one + (one & one.wrapping_neg());
            if parent <= len {
                tree[parent] += tree[one];
            }
        }
        Self { values, tree, total }
    }

    fn add(&mut self, index: usize, delta: f64) {
        if index >= self.values.len() || delta == 0.0 {
            return;
        }
        self.values[index] += delta;
        self.total += delta;
        let mut one = index + 1;
        while one < self.tree.len() {
            self.tree[one] += delta;
            one += one & one.wrapping_neg();
        }
    }

    fn prefix_sum(&self, count: usize) -> f64 {
        let mut one = count.min(self.values.len());
        let mut sum = 0.0;
        while one > 0 {
            sum += self.tree[one];
            one -= one & one.wrapping_neg();
        }
        sum
    }

    fn find_greater(&self, target: f64) -> usize {
        if target < 0.0 {
            return 0;
        }
        let len = self.values.len();
        let mut cursor = 0usize;
        let mut running = 0.0;
        let mut step = len.next_power_of_two();
        while step > 0 {
            let next = cursor + step;
            if next <= len && running + self.tree[next] <= target {
                running += self.tree[next];
                cursor = next;
            }
            step >>= 1;
        }
        while cursor > 0 && self.prefix_sum(cursor) > target {
            cursor -= 1;
        }
        while cursor < len && self.prefix_sum(cursor + 1) <= target {
            cursor += 1;
        }
        cursor
    }
}

/// Geometry and heading bands for one table section.
#[derive(Clone)]
pub(super) struct SectionPlan {
    pub(super) top_padding: f64,
    pub(super) header: BandState,
    pub(super) rows: SectionRows,
    pub(super) footer: BandState,
}

impl SectionPlan {
    pub(super) fn total_height(&self) -> f64 {
        self.top_padding + self.header.height + self.rows.total_height() + self.footer.height
    }

    pub(super) fn band_mut(&mut self, is_footer: bool) -> &mut BandState {
        if is_footer {
            &mut self.footer
        } else {
            &mut self.header
        }
    }
}

/// Lightweight copy of one section's geometry and bands without cloning its row storage.
#[derive(Clone, Copy)]
pub(super) struct SectionSnapshot {
    pub(super) index: usize,
    pub(super) section_top: f64,
    pub(super) top_padding: f64,
    pub(super) header: BandState,
    pub(super) rows_height: f64,
    pub(super) footer: BandState,
}

impl SectionSnapshot {
    pub(super) fn header_top(&self) -> f64 {
        self.section_top + self.top_padding
    }

    pub(super) fn rows_top(&self) -> f64 {
        self.header_top() + self.header.height
    }

    pub(super) fn footer_top(&self) -> f64 {
        self.rows_top() + self.rows_height
    }

    pub(super) fn end(&self) -> f64 {
        self.footer_top() + self.footer.height
    }

    pub(super) fn band(&self, is_footer: bool) -> BandState {
        if is_footer {
            self.footer
        } else {
            self.header
        }
    }
}

/// Full layout plan for one `UITableView`.
#[derive(Clone, Default)]
pub(super) struct TablePlan {
    pub(super) header_end: f64,
    pub(super) sections: Vec<SectionPlan>,
    section_tree: Fenwick,
    pub(super) shown_bands: HashSet<(usize, bool)>,
    pub(super) bottom_padding: f64,
    pub(super) width: f64,
}

impl TablePlan {
    pub(super) fn new(header_end: f64, sections: Vec<SectionPlan>, bottom_padding: f64, width: f64) -> Self {
        let totals: Vec<f64> = sections.iter().map(SectionPlan::total_height).collect();
        let mut shown_bands = HashSet::new();
        for (index, section) in sections.iter().enumerate() {
            if section.header.on_show {
                shown_bands.insert((index, false));
            }
            if section.footer.on_show {
                shown_bands.insert((index, true));
            }
        }
        Self {
            header_end,
            sections,
            section_tree: Fenwick::from_values(totals),
            shown_bands,
            bottom_padding,
            width,
        }
    }

    pub(super) fn rebuild_index(&mut self) {
        let totals: Vec<f64> = self.sections.iter().map(SectionPlan::total_height).collect();
        self.section_tree = Fenwick::from_values(totals);
    }

    pub(super) fn section_top(&self, section: usize) -> f64 {
        self.header_end + self.section_tree.prefix_sum(section)
    }

    pub(super) fn rows_end(&self) -> f64 {
        self.header_end + self.section_tree.total + self.bottom_padding
    }

    pub(super) fn snapshot(&self, section: usize) -> Option<SectionSnapshot> {
        let section_plan = self.sections.get(section)?;
        Some(SectionSnapshot {
            index: section,
            section_top: self.section_top(section),
            top_padding: section_plan.top_padding,
            header: section_plan.header,
            rows_height: section_plan.rows.total_height(),
            footer: section_plan.footer,
        })
    }

    /// Returns lightweight snapshots for all sections intersecting `[top, bottom]` plus any with displayed bands.
    pub(super) fn sections_near(&self, top: f64, bottom: f64) -> Vec<SectionSnapshot> {
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        let first = self.section_tree.find_greater(top - self.header_end);
        let mut cursor = self.section_top(first);
        for index in first..self.sections.len() {
            if cursor > bottom {
                break;
            }
            let section_plan = &self.sections[index];
            let rows_height = section_plan.rows.total_height();
            let section_height =
                section_plan.top_padding + section_plan.header.height + rows_height + section_plan.footer.height;
            if cursor + section_height >= top {
                seen.insert(index);
                found.push(SectionSnapshot {
                    index,
                    section_top: cursor,
                    top_padding: section_plan.top_padding,
                    header: section_plan.header,
                    rows_height,
                    footer: section_plan.footer,
                });
            }
            cursor += section_height;
        }
        for &(index, _) in &self.shown_bands {
            if seen.insert(index) {
                if let Some(snapshot) = self.snapshot(index) {
                    found.push(snapshot);
                }
            }
        }
        found
    }

    pub(super) fn held_views(&self) -> Vec<Id> {
        self.sections
            .iter()
            .flat_map(|section| [section.header.view, section.footer.view])
            .filter(|&view| view != 0)
            .collect()
    }

    pub(super) fn row_top_and_height(&mut self, section: usize, row: usize) -> Option<(f64, f64)> {
        let section_top = self.section_top(section);
        let section_plan = self.sections.get_mut(section)?;
        let rows_top = section_top + section_plan.top_padding + section_plan.header.height;
        let (local_top, height) = section_plan.rows.top_and_height(row)?;
        Some((rows_top + local_top, height))
    }

    pub(super) fn set_row_height(&mut self, section: usize, row: usize, height: f64) -> f64 {
        let Some(section_plan) = self.sections.get_mut(section) else {
            return 0.0;
        };
        let delta = section_plan.rows.set_height(row, height);
        if delta != 0.0 {
            self.section_tree.add(section, delta);
        }
        delta
    }

    pub(super) fn forget_row_height(&mut self, section: usize, row: usize) -> f64 {
        let Some(section_plan) = self.sections.get_mut(section) else {
            return 0.0;
        };
        let delta = section_plan.rows.forget_row(row);
        if delta != 0.0 {
            self.section_tree.add(section, delta);
        }
        delta
    }

    pub(super) fn set_band_height(&mut self, section: usize, is_footer: bool, height: f64) -> f64 {
        let Some(section_plan) = self.sections.get_mut(section) else {
            return 0.0;
        };
        let band = section_plan.band_mut(is_footer);
        let delta = height - band.height;
        band.height = height;
        band.measured = true;
        if delta != 0.0 {
            self.section_tree.add(section, delta);
        }
        delta
    }

    pub(super) fn set_band_shown(&mut self, section: usize, is_footer: bool, shown: bool) {
        if let Some(section_plan) = self.sections.get_mut(section) {
            section_plan.band_mut(is_footer).on_show = shown;
        }
        if shown {
            self.shown_bands.insert((section, is_footer));
        } else {
            self.shown_bands.remove(&(section, is_footer));
        }
    }

    pub(super) fn rows_in_range(&mut self, top: f64, bottom: f64) -> Vec<(usize, usize, f64, f64)> {
        let mut found = Vec::new();
        let first = self.section_tree.find_greater(top - self.header_end);
        let mut section_top = self.section_top(first);
        for index in first..self.sections.len() {
            if section_top >= bottom {
                break;
            }
            let section_plan = &mut self.sections[index];
            let rows_top = section_top + section_plan.top_padding + section_plan.header.height;
            section_plan
                .rows
                .rows_in_range(rows_top, top, bottom, index, &mut found);
            section_top += section_plan.total_height();
        }
        found
    }

    pub(super) fn row_at_y(&mut self, y: f64) -> Option<(usize, usize)> {
        if y < self.header_end {
            return None;
        }
        let index = self.section_tree.find_greater(y - self.header_end);
        let section_top = self.section_top(index);
        let section_plan = self.sections.get_mut(index)?;
        let rows_top = section_top + section_plan.top_padding + section_plan.header.height;
        let rows_end = rows_top + section_plan.rows.total_height();
        if y < rows_top || y >= rows_end {
            return None;
        }
        let row = section_plan.rows.row_at_offset(y - rows_top)?;
        Some((index, row))
    }
}

static PLANS: Mutex<Option<HashMap<Id, TablePlan>>> = Mutex::new(None);

/// Runs `work` on the mutable `TablePlan` of `table`, returning `None` if none is stored.
pub(super) fn with_plan<Answer>(table: Id, work: impl FnOnce(&mut TablePlan) -> Answer) -> Option<Answer> {
    let mut plans = PLANS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let plan = plans.as_mut()?.get_mut(&table)?;
    Some(work(plan))
}

/// Replaces the stored `TablePlan` for `table` and returns the previous one if any.
pub(super) fn set_plan(table: Id, plan: TablePlan) -> Option<TablePlan> {
    let mut plans = PLANS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    plans.get_or_insert_with(HashMap::new).insert(table, plan)
}

/// Removes and returns the stored `TablePlan` for `table`.
pub(super) fn take_plan(table: Id) -> Option<TablePlan> {
    let mut plans = PLANS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    plans.as_mut()?.remove(&table)
}
