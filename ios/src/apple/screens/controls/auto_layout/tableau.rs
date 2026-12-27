//! The arithmetic behind automatic screen layout: finds numbers that keep a list of rules.
//!
//! Used by `super::solve`. Uses nothing else; plain arithmetic.
//!
//! Main parts, in order: `Sum` (a number plus shares of unknowns), `Relation`, `Tableau` with
//! `must`, `wish`, `settle` and `value`, and its private steps.
//!
//! The method is the published simplex method for layouts (Badros and Borning's "Cassowary"). Each
//! unknown is either worked out from others (it has a row) or counts as zero. Wishes are kept in
//! order of strength: a weaker one never costs a stronger one anything.

/// Smaller than this counts as zero.
const NOTHING: f64 = 1e-9;
/// How far a rule may be off and still count as kept.
const CLOSE_ENOUGH: f64 = 1e-6;
/// The most exchanges of unknowns for one list of rules, against rounding errors that go in circles.
const MOST_STEPS: usize = 20_000;

/// A number plus shares of unknowns, kept in order of the unknowns.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Sum {
    pub(super) constant: f64,
    pub(super) shares: Vec<(usize, f64)>,
}

impl Sum {
    pub(super) fn number(constant: f64) -> Sum {
        Sum {
            constant,
            shares: Vec::new(),
        }
    }

    pub(super) fn unknown(unknown: usize) -> Sum {
        Sum {
            constant: 0.0,
            shares: vec![(unknown, 1.0)],
        }
    }

    /// How much of `unknown` is in the sum.
    fn share(&self, unknown: usize) -> f64 {
        match self.shares.binary_search_by_key(&unknown, |&(known, _)| known) {
            Ok(index) => self.shares[index].1,
            Err(_) => 0.0,
        }
    }

    /// Adds `times` the other sum.
    pub(super) fn add(&mut self, other: &Sum, times: f64) {
        self.constant += other.constant * times;
        if other.shares.is_empty() || times == 0.0 {
            return;
        }
        let mut merged = Vec::with_capacity(self.shares.len() + other.shares.len());
        let (mut left, mut right) = (self.shares.iter().peekable(), other.shares.iter().peekable());
        loop {
            let next = match (left.peek(), right.peek()) {
                (Some(&&(own, share)), Some(&&(theirs, more))) if own == theirs => {
                    left.next();
                    right.next();
                    (own, share + more * times)
                }
                (Some(&&(own, share)), Some(&&(theirs, _))) if own < theirs => {
                    left.next();
                    (own, share)
                }
                (_, Some(&&(theirs, more))) => {
                    right.next();
                    (theirs, more * times)
                }
                (Some(&&pair), None) => {
                    left.next();
                    pair
                }
                (None, None) => break,
            };
            if next.1.abs() > NOTHING {
                merged.push(next);
            }
        }
        self.shares = merged;
    }

    pub(super) fn plus(mut self, other: &Sum, times: f64) -> Sum {
        self.add(other, times);
        self
    }

    pub(super) fn times(mut self, factor: f64) -> Sum {
        self.constant *= factor;
        self.shares.iter_mut().for_each(|(_, share)| *share *= factor);
        self.shares.retain(|(_, share)| share.abs() > NOTHING);
        self
    }

    /// Adds a single `(unknown, share)` term in place without allocating a merged vector.
    fn add_term(&mut self, unknown: usize, share: f64) {
        if share.abs() <= NOTHING {
            return;
        }
        match self.shares.binary_search_by_key(&unknown, |&(known, _)| known) {
            Ok(index) => {
                let updated = self.shares[index].1 + share;
                if updated.abs() <= NOTHING {
                    self.shares.remove(index);
                } else {
                    self.shares[index].1 = updated;
                }
            }
            Err(index) => self.shares.insert(index, (unknown, share)),
        }
    }

    /// Takes `unknown` out, giving back the share it had.
    fn take(&mut self, unknown: usize) -> f64 {
        match self.shares.binary_search_by_key(&unknown, |&(known, _)| known) {
            Ok(index) => self.shares.remove(index).1,
            Err(_) => 0.0,
        }
    }

    /// Puts `sum` in the place of `unknown`.
    fn replace(&mut self, unknown: usize, sum: &Sum) {
        let share = self.take(unknown);
        if share != 0.0 {
            self.add(sum, share);
        }
    }
}

/// How a sum has to stand to zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Relation {
    AtMost,
    Equal,
    AtLeast,
}

/// A list of rules and the numbers that keep them.
pub(super) struct Tableau {
    /// What each unknown is worked out from; `None` for one that counts as zero.
    rows: Vec<Option<Sum>>,
    /// Which basic row indices mention each non-basic unknown (inverted column index).
    columns: Vec<Vec<usize>>,
    /// Whether an unknown may be less than zero.
    free: Vec<bool>,
    /// What each strength of wish costs so far, strongest first.
    costs: Vec<Sum>,
    steps: usize,
}

impl Tableau {
    /// A list without rules for `unknowns` numbers, with room for wishes of `strengths` strengths.
    pub(super) fn new(unknowns: usize, strengths: usize) -> Tableau {
        Tableau {
            rows: vec![None; unknowns],
            columns: vec![Vec::new(); unknowns],
            free: vec![true; unknowns],
            costs: vec![Sum::default(); strengths],
            steps: 0,
        }
    }

    /// Adds a rule that must hold, and says whether it can hold beside the ones before it.
    ///
    /// One that cannot is left out, as on an iPhone.
    pub(super) fn must(&mut self, sum: &Sum, relation: Relation) -> bool {
        let mut row = self.worked_out(sum);
        match relation {
            Relation::Equal => {}
            Relation::AtLeast => row.shares.push((self.helper(), -1.0)),
            Relation::AtMost => row.shares.push((self.helper(), 1.0)),
        }
        if let Some(unknown) = self.first_free(&row) {
            self.solve_for(row, unknown);
            return true;
        }
        if relation == Relation::Equal && row.shares.is_empty() {
            return row.constant.abs() <= CLOSE_ENOUGH;
        }
        // The helper can stand for the whole rule when that leaves it at zero or more.
        if relation != Relation::Equal {
            let (helper, share) = *row.shares.last().unwrap_or(&(0, 0.0));
            if row.constant * share <= 0.0 {
                self.solve_for(row, helper);
                return true;
            }
        }
        self.make_hold(row)
    }

    /// Adds a rule that is only wished for. `level` is its place among the strengths, strongest
    /// first, and `weight` decides between wishes of one strength.
    pub(super) fn wish(&mut self, sum: &Sum, relation: Relation, level: usize, weight: f64) {
        let mut row = self.worked_out(sum);
        // The rule reads: sum - over + under = 0. Only the wrong side costs something.
        let (over, under) = (self.helper(), self.helper());
        row.shares.push((over, -1.0));
        row.shares.push((under, 1.0));
        if relation != Relation::AtLeast {
            self.costs[level].add_term(over, weight);
        }
        if relation != Relation::AtMost {
            self.costs[level].add_term(under, weight);
        }
        let unknown = match self.first_free(&row) {
            Some(unknown) => unknown,
            None if row.constant >= 0.0 => over,
            None => under,
        };
        self.solve_for(row, unknown);
    }

    /// Finds the numbers that keep every rule and cost the least, strongest wishes first.
    pub(super) fn settle(&mut self) {
        for level in 0..self.costs.len() {
            while let Some(entering) = self.cheaper(level) {
                if !self.exchange(entering) {
                    break;
                }
            }
        }
    }

    pub(super) fn value(&self, unknown: usize) -> f64 {
        self.rows[unknown].as_ref().map_or(0.0, |row| row.constant)
    }

    /// A new unknown that may not be less than zero.
    fn helper(&mut self) -> usize {
        self.rows.push(None);
        self.columns.push(Vec::new());
        self.free.push(false);
        self.rows.len() - 1
    }

    fn note_row_in_columns(&mut self, row_index: usize) {
        if let Some(row) = &self.rows[row_index] {
            for &(column, _) in &row.shares {
                let list = &mut self.columns[column];
                if let Err(position) = list.binary_search(&row_index) {
                    list.insert(position, row_index);
                }
            }
        }
    }

    fn drop_row_from_columns(&mut self, row_index: usize, row: &Sum) {
        for &(column, _) in &row.shares {
            let list = &mut self.columns[column];
            if let Ok(position) = list.binary_search(&row_index) {
                list.remove(position);
            }
        }
    }

    /// `sum` with every unknown that has a row replaced by that row.
    fn worked_out(&self, sum: &Sum) -> Sum {
        let mut result = Sum::number(sum.constant);
        for &(unknown, share) in &sum.shares {
            match &self.rows[unknown] {
                Some(row) => result.add(row, share),
                None => result.add_term(unknown, share),
            }
        }
        result
    }

    fn first_free(&self, row: &Sum) -> Option<usize> {
        row.shares
            .iter()
            .map(|&(unknown, _)| unknown)
            .find(|&unknown| self.free[unknown])
    }

    /// Turns "row = 0" into a row for `unknown` and puts it in everywhere.
    fn solve_for(&mut self, mut row: Sum, unknown: usize) {
        let share = row.take(unknown);
        let row = row.times(-1.0 / share);
        let affected = std::mem::take(&mut self.columns[unknown]);
        for row_index in affected {
            let Some(mut other) = self.rows[row_index].take() else {
                continue;
            };
            self.drop_row_from_columns(row_index, &other);
            other.replace(unknown, &row);
            self.rows[row_index] = Some(other);
            self.note_row_in_columns(row_index);
        }
        for cost in &mut self.costs {
            cost.replace(unknown, &row);
        }
        self.rows[unknown] = Some(row);
        self.note_row_in_columns(unknown);
    }

    /// Makes "row = 0" hold by bringing down how far it is off, and says whether that worked.
    fn make_hold(&mut self, row: Sum) -> bool {
        let row = if row.constant < 0.0 { row.times(-1.0) } else { row };
        let off = self.helper();
        self.rows[off] = Some(row);
        self.note_row_in_columns(off);
        loop {
            let shortest = self.rows[off].as_ref().and_then(|row| {
                let down = row.shares.iter().find(|&&(_, share)| share < -NOTHING);
                down.map(|&(unknown, _)| unknown)
            });
            // Once `off` itself is exchanged it has no row, so it counts as zero.
            let Some(entering) = shortest else { break };
            if !self.exchange(entering) {
                break;
            }
        }
        if self.rows[off].as_ref().is_some_and(|row| row.constant > CLOSE_ENOUGH) {
            // It cannot hold. Allowed to be anything, `off` keeps the rule from doing any harm.
            self.free[off] = true;
            return false;
        }
        if let Some(row) = self.rows[off].take() {
            self.drop_row_from_columns(off, &row);
            if let Some(&(unknown, _)) = row.shares.first() {
                let mut left = row;
                left.constant = 0.0;
                self.solve_for(left, unknown);
            }
        }
        let mentioning = std::mem::take(&mut self.columns[off]);
        for row_index in mentioning {
            if let Some(other) = &mut self.rows[row_index] {
                other.take(off);
            }
        }
        for cost in &mut self.costs {
            cost.take(off);
        }
        true
    }

    /// An unknown that makes the wishes of `level` cheaper without a stronger one paying for it.
    fn cheaper(&self, level: usize) -> Option<usize> {
        let (stronger, rest) = self.costs.split_at(level);
        rest[0]
            .shares
            .iter()
            .filter(|&&(_, share)| share < -NOTHING)
            .map(|&(unknown, _)| unknown)
            .find(|&unknown| stronger.iter().all(|cost| cost.share(unknown).abs() <= NOTHING))
    }

    /// Lets `entering` grow until another unknown reaches zero, and swaps the two.
    fn exchange(&mut self, entering: usize) -> bool {
        self.steps += 1;
        if self.steps > MOST_STEPS {
            return false;
        }
        let mut leaving: Option<(usize, f64)> = None;
        for &unknown in &self.columns[entering] {
            if self.free[unknown] {
                continue;
            }
            let Some(row) = &self.rows[unknown] else { continue };
            let share = row.share(entering);
            if share >= -NOTHING {
                continue;
            }
            let room = -row.constant / share;
            if leaving.is_none_or(|(_, least)| room < least - NOTHING) {
                leaving = Some((unknown, room));
            }
        }
        let Some((leaving, _)) = leaving else { return false };
        let Some(mut row) = self.rows[leaving].take() else {
            return false;
        };
        self.drop_row_from_columns(leaving, &row);
        // "leaving = row" is the same as "row - leaving = 0".
        row.add_term(leaving, -1.0);
        self.solve_for(row, entering);
        true
    }
}
