//! Compact per-section row height storage (`SparseRows`, `DenseRows`, `SectionRows`) for `UITableView`.
//!
//! Used by `super` and `super::geometry`. Unmeasured uniform sections stay in O(1) memory via
//! `SparseRows` (`BTreeMap` + prefix-sum cache) and promote to block-summed `DenseRows` once many
//! rows are individually measured.
//!
//! Main parts, in order: constants, `SparseRows`, `DenseRows`, and `SectionRows`.

use std::collections::BTreeMap;

/// Block size for dense prefix sums.
const BLOCK_SIZE: usize = 64;
/// Promote a sparse section to dense once this many distinct rows have been measured.
const PROMOTE_THRESHOLD: usize = 512;

/// Sparse row height table: O(1) memory for unmeasured rows, O(log K) queries for K measured rows.
#[derive(Clone)]
pub(super) struct SparseRows {
    count: usize,
    default_height: f64,
    measured: BTreeMap<usize, f64>,
    prefix: Vec<(usize, f64, f64)>,
    dirty: bool,
    total_delta: f64,
}

impl SparseRows {
    fn new(count: usize, default_height: f64) -> Self {
        Self {
            count,
            default_height,
            measured: BTreeMap::new(),
            prefix: Vec::new(),
            dirty: false,
            total_delta: 0.0,
        }
    }

    fn ensure_prefix(&mut self) {
        if !self.dirty {
            return;
        }
        self.prefix.clear();
        self.prefix.reserve(self.measured.len());
        let mut cumulative = 0.0;
        for (&row, &height) in &self.measured {
            self.prefix.push((row, height, cumulative));
            cumulative += height - self.default_height;
        }
        self.total_delta = cumulative;
        self.dirty = false;
    }

    fn total_height(&self) -> f64 {
        self.count as f64 * self.default_height + self.total_delta
    }

    fn height_of(&self, row: usize) -> f64 {
        self.measured.get(&row).copied().unwrap_or(self.default_height)
    }

    fn is_measured(&self, row: usize) -> bool {
        self.measured.contains_key(&row)
    }

    fn top_and_height(&mut self, row: usize) -> Option<(f64, f64)> {
        if row >= self.count {
            return None;
        }
        self.ensure_prefix();
        let slot = self.prefix.partition_point(|entry| entry.0 < row);
        if let Some(&(found, height, delta_before)) = self.prefix.get(slot) {
            if found == row {
                return Some((row as f64 * self.default_height + delta_before, height));
            }
        }
        let delta_before = if slot == 0 {
            0.0
        } else {
            let previous = self.prefix[slot - 1];
            previous.2 + (previous.1 - self.default_height)
        };
        Some((row as f64 * self.default_height + delta_before, self.default_height))
    }

    fn set_height(&mut self, row: usize, height: f64) -> f64 {
        if row >= self.count {
            return 0.0;
        }
        let previous = self.measured.insert(row, height).unwrap_or(self.default_height);
        let delta = height - previous;
        self.total_delta += delta;
        self.dirty = true;
        delta
    }

    fn forget_row(&mut self, row: usize) -> f64 {
        let Some(previous) = self.measured.remove(&row) else {
            return 0.0;
        };
        let delta = self.default_height - previous;
        self.total_delta += delta;
        self.dirty = true;
        delta
    }

    fn row_at_offset(&mut self, offset: f64) -> Option<usize> {
        if self.count == 0 || offset < 0.0 || offset >= self.total_height() {
            return None;
        }
        self.ensure_prefix();
        let slot = self
            .prefix
            .partition_point(|&(row, _, delta)| row as f64 * self.default_height + delta <= offset);
        if slot > 0 {
            let (measured_row, height, delta) = self.prefix[slot - 1];
            let top = measured_row as f64 * self.default_height + delta;
            if offset < top + height {
                return Some(measured_row);
            }
            if self.default_height <= 0.0 {
                return (measured_row + 1 < self.count).then_some(measured_row + 1);
            }
            let step = ((offset - (top + height)) / self.default_height).floor() as usize;
            let row = measured_row + 1 + step;
            return (row < self.count).then_some(row);
        }
        if self.default_height <= 0.0 {
            return Some(0);
        }
        let row = (offset / self.default_height).floor() as usize;
        (row < self.count).then_some(row)
    }

    fn to_dense(&self) -> DenseRows {
        let mut heights = vec![self.default_height; self.count];
        let mut measured = vec![false; self.count];
        for (&row, &height) in &self.measured {
            if row < self.count {
                heights[row] = height;
                measured[row] = true;
            }
        }
        DenseRows::from_parts(heights, measured)
    }
}

/// Dense row height table with block prefix sums for O(1) updates and fast range queries.
#[derive(Clone)]
pub(super) struct DenseRows {
    heights: Vec<f64>,
    measured: Vec<bool>,
    block_sums: Vec<f64>,
    total: f64,
}

impl DenseRows {
    fn from_parts(heights: Vec<f64>, measured: Vec<bool>) -> Self {
        let mut block_sums = Vec::with_capacity(heights.len().div_ceil(BLOCK_SIZE));
        let mut total = 0.0;
        for chunk in heights.chunks(BLOCK_SIZE) {
            let sum: f64 = chunk.iter().sum();
            block_sums.push(sum);
            total += sum;
        }
        Self {
            heights,
            measured,
            block_sums,
            total,
        }
    }

    fn top_and_height(&self, row: usize) -> Option<(f64, f64)> {
        let height = *self.heights.get(row)?;
        let block = row / BLOCK_SIZE;
        let mut top: f64 = self.block_sums[..block].iter().sum();
        let start = block * BLOCK_SIZE;
        top += self.heights[start..row].iter().sum::<f64>();
        Some((top, height))
    }

    fn set_height(&mut self, row: usize, height: f64) -> f64 {
        let Some(slot) = self.heights.get_mut(row) else {
            return 0.0;
        };
        let delta = height - *slot;
        *slot = height;
        if let Some(flag) = self.measured.get_mut(row) {
            *flag = true;
        }
        self.block_sums[row / BLOCK_SIZE] += delta;
        self.total += delta;
        delta
    }

    fn row_at_offset(&self, offset: f64) -> Option<usize> {
        if self.heights.is_empty() || offset < 0.0 || offset >= self.total {
            return None;
        }
        let mut running = 0.0;
        for (block_index, &block_sum) in self.block_sums.iter().enumerate() {
            if running + block_sum > offset {
                let start = block_index * BLOCK_SIZE;
                let end = (start + BLOCK_SIZE).min(self.heights.len());
                for row in start..end {
                    let height = self.heights[row];
                    if running + height > offset {
                        return Some(row);
                    }
                    running += height;
                }
            }
            running += block_sum;
        }
        None
    }
}

/// Per-section row height storage, automatically choosing sparse or dense representation.
#[derive(Clone)]
pub(super) enum SectionRows {
    Sparse(SparseRows),
    Dense(DenseRows),
}

impl SectionRows {
    pub(super) fn uniform(count: usize, default_height: f64, all_measured: bool) -> Self {
        if all_measured && count <= PROMOTE_THRESHOLD {
            Self::Dense(DenseRows::from_parts(vec![default_height; count], vec![true; count]))
        } else {
            Self::Sparse(SparseRows::new(count, default_height))
        }
    }

    pub(super) fn from_heights(heights: Vec<f64>, measured: Vec<bool>) -> Self {
        Self::Dense(DenseRows::from_parts(heights, measured))
    }

    pub(super) fn len(&self) -> usize {
        match self {
            Self::Sparse(rows) => rows.count,
            Self::Dense(rows) => rows.heights.len(),
        }
    }

    pub(super) fn total_height(&self) -> f64 {
        match self {
            Self::Sparse(rows) => rows.total_height(),
            Self::Dense(rows) => rows.total,
        }
    }

    pub(super) fn height_of(&self, row: usize) -> f64 {
        match self {
            Self::Sparse(rows) => rows.height_of(row),
            Self::Dense(rows) => rows.heights.get(row).copied().unwrap_or(0.0),
        }
    }

    pub(super) fn is_measured(&self, row: usize) -> bool {
        match self {
            Self::Sparse(rows) => rows.is_measured(row),
            Self::Dense(rows) => rows.measured.get(row).copied().unwrap_or(false),
        }
    }

    pub(super) fn top_and_height(&mut self, row: usize) -> Option<(f64, f64)> {
        match self {
            Self::Sparse(rows) => rows.top_and_height(row),
            Self::Dense(rows) => rows.top_and_height(row),
        }
    }

    pub(super) fn set_height(&mut self, row: usize, height: f64) -> f64 {
        match self {
            Self::Sparse(rows) => {
                let delta = rows.set_height(row, height);
                if rows.measured.len() > PROMOTE_THRESHOLD && rows.count <= 200_000 {
                    *self = Self::Dense(rows.to_dense());
                }
                delta
            }
            Self::Dense(rows) => rows.set_height(row, height),
        }
    }

    pub(super) fn forget_row(&mut self, row: usize) -> f64 {
        match self {
            Self::Sparse(rows) => rows.forget_row(row),
            Self::Dense(rows) => {
                if let Some(flag) = rows.measured.get_mut(row) {
                    *flag = false;
                }
                0.0
            }
        }
    }

    pub(super) fn measured_entries(&self) -> Vec<(usize, f64)> {
        match self {
            Self::Sparse(rows) => rows.measured.iter().map(|(&row, &height)| (row, height)).collect(),
            Self::Dense(rows) => rows
                .heights
                .iter()
                .zip(rows.measured.iter())
                .enumerate()
                .filter_map(|(row, (&height, &flag))| flag.then_some((row, height)))
                .collect(),
        }
    }

    pub(super) fn clear_measured_flags(&mut self) {
        match self {
            Self::Sparse(rows) => {
                rows.measured.clear();
                rows.prefix.clear();
                rows.total_delta = 0.0;
                rows.dirty = false;
            }
            Self::Dense(rows) => {
                for flag in &mut rows.measured {
                    *flag = false;
                }
            }
        }
    }

    pub(super) fn row_at_offset(&mut self, offset: f64) -> Option<usize> {
        match self {
            Self::Sparse(rows) => rows.row_at_offset(offset),
            Self::Dense(rows) => rows.row_at_offset(offset),
        }
    }

    /// Collects `(section, row, top, height)` for all rows intersecting `[start, end)`.
    pub(super) fn rows_in_range(
        &mut self,
        base_y: f64,
        start: f64,
        end: f64,
        section: usize,
        out: &mut Vec<(usize, usize, f64, f64)>,
    ) {
        let count = self.len();
        if count == 0 || end <= base_y || start >= base_y + self.total_height() {
            return;
        }
        let local_start = (start - base_y).max(0.0);
        let first = self.row_at_offset(local_start).unwrap_or(0);
        let Some((mut local_y, _)) = self.top_and_height(first) else {
            return;
        };
        for row in first..count {
            let height = self.height_of(row);
            let row_top = base_y + local_y;
            if row_top >= end {
                break;
            }
            if row_top + height > start || (height == 0.0 && row_top >= start) {
                out.push((section, row, row_top, height));
            }
            local_y += height;
        }
    }
}
