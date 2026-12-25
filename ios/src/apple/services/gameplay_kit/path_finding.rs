//! The cheapest way through connected nodes (A*).
//!
//! Used by `super::graph_nodes`. Uses its nodes, and asks a game's own node classes for their costs.
//!
//! Main parts, in order: `Reached` for the line of nodes to look at, `Costs`, and `find_way`.

use super::ask_float;
use super::graph_nodes::{cost, distance, NODES};
use crate::apple_objects::runtime::{self, Class, Id};
use rustc_hash::FxHashMap;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

/// A node on the way, and what a way over it costs at least.
struct Reached {
    whole: f32,
    /// Later finds go first among equals: they are nearer to the goal.
    turn: usize,
    spent: f32,
    node: Id,
}

impl PartialEq for Reached {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Reached {}

impl PartialOrd for Reached {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Reached {
    fn cmp(&self, other: &Self) -> Ordering {
        other.whole.total_cmp(&self.whole).then(self.turn.cmp(&other.turn))
    }
}

/// Which classes work out their costs themselves, so that others need no message for each step.
#[derive(Default)]
struct Costs(FxHashMap<Class, [bool; 2]>);

impl Costs {
    fn of(&mut self, from: Id, to: Id, estimated: bool) -> f32 {
        const NAMES: [&str; 2] = ["costToNode:", "estimatedCostToNode:"];
        let class = runtime::lock().class_of(from);
        let own = *self
            .0
            .entry(class)
            .or_insert_with(|| NAMES.map(|name| runtime::imp_for(from, runtime::sel(name)) != Some(cost as usize)));
        let which = estimated as usize;
        if own[which] {
            ask_float(from, NAMES[which], to)
        } else if estimated && from == to {
            0.0
        } else {
            distance(from, to)
        }
    }
}

/// The nodes of the cheapest way from `start` to `goal`, both included; none when no way leads there.
pub(super) fn find_way(start: Id, goal: Id) -> Vec<Id> {
    if start == 0 || goal == 0 {
        return Vec::new();
    }
    let mut costs = Costs::default();
    let mut open = BinaryHeap::new();
    let mut best: FxHashMap<Id, (f32, Id)> = FxHashMap::default();
    best.insert(start, (0.0, 0));
    let mut turn = 0;
    open.push(Reached {
        whole: 0.0,
        turn,
        spent: 0.0,
        node: start,
    });
    while let Some(reached) = open.pop() {
        if reached.node == goal {
            return walked_back(&best, goal);
        }
        if best[&reached.node].0 < reached.spent {
            continue;
        }
        for next in NODES.with(reached.node, |node| node.to.clone()) {
            let cost = costs.of(reached.node, next, false);
            // Costs without an end close a way.
            if !cost.is_finite() {
                continue;
            }
            let spent = reached.spent + cost.max(0.0);
            if best.get(&next).is_some_and(|&(known, _)| known <= spent) {
                continue;
            }
            best.insert(next, (spent, reached.node));
            turn += 1;
            open.push(Reached {
                whole: spent
                    + Some(costs.of(next, goal, true))
                        .filter(|left| left.is_finite())
                        .unwrap_or(0.0),
                turn,
                spent,
                node: next,
            });
        }
    }
    Vec::new()
}

fn walked_back(best: &FxHashMap<Id, (f32, Id)>, goal: Id) -> Vec<Id> {
    let mut way = vec![goal];
    let mut node = best[&goal].1;
    while node != 0 {
        way.push(node);
        node = best[&node].1;
    }
    way.reverse();
    way
}
