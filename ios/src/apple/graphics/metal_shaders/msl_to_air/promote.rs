//! Keeps variables in values instead of memory, where only whole reads and writes reach them.
//!
//! Used by `assemble`. Uses `body`, `module`, `operands` and `split`. This is the usual way to
//! static single assignment: joins go where definitions' dominance ends and the variable is read.
//!
//! Main parts, in order: the block graph and its dominators, `promote`, renaming, and dropping
//! joins and blocks nothing needs.

use std::collections::{HashMap, HashSet};

use super::super::bitcode_model::AirInstruction;
use super::body::Body;
use super::module::ModuleBuilder;
use super::operands::{operands, targets};
use super::split::type_of;

const NONE: usize = usize::MAX;

struct Graph {
    successors: Vec<Vec<usize>>,
    predecessors: Vec<Vec<usize>>,
    /// Reachable blocks, each after those that lead to it where no loop does.
    order: Vec<usize>,
    dominator: Vec<usize>,
}

impl Graph {
    fn new(body: &mut Body) -> Self {
        let count = body.blocks.len();
        let successors: Vec<Vec<usize>> = body
            .blocks
            .iter_mut()
            .map(|block| {
                let mut found: Vec<usize> = Vec::new();
                if let Some(last) = block.last_mut() {
                    for target in targets(last) {
                        if !found.contains(target) {
                            found.push(*target);
                        }
                    }
                }
                found
            })
            .collect();
        let mut seen = vec![false; count];
        let mut order = Vec::new();
        let mut walk = vec![(0usize, 0usize)];
        seen[0] = true;
        while let Some((block, next)) = walk.pop() {
            match successors[block].get(next) {
                Some(&child) => {
                    walk.push((block, next + 1));
                    if !seen[child] {
                        seen[child] = true;
                        walk.push((child, 0));
                    }
                }
                None => order.push(block),
            }
        }
        order.reverse();
        let mut predecessors = vec![Vec::new(); count];
        for &block in &order {
            for &child in &successors[block] {
                predecessors[child].push(block);
            }
        }
        let mut graph = Self {
            successors,
            predecessors,
            order,
            dominator: vec![NONE; count],
        };
        graph.dominators();
        graph
    }

    /// Cooper, Harvey and Kennedy's simple iteration.
    fn dominators(&mut self) {
        let mut number = vec![NONE; self.successors.len()];
        for (place, &block) in self.order.iter().enumerate() {
            number[block] = place;
        }
        self.dominator[0] = 0;
        let mut changed = true;
        while changed {
            changed = false;
            for &block in self.order.iter().skip(1) {
                let mut chosen = NONE;
                for &from in &self.predecessors[block] {
                    if self.dominator[from] == NONE {
                        continue;
                    }
                    if chosen == NONE {
                        chosen = from;
                        continue;
                    }
                    let (mut one, mut two) = (from, chosen);
                    while one != two {
                        while number[one] > number[two] {
                            one = self.dominator[one];
                        }
                        while number[two] > number[one] {
                            two = self.dominator[two];
                        }
                    }
                    chosen = one;
                }
                if self.dominator[block] != chosen {
                    self.dominator[block] = chosen;
                    changed = true;
                }
            }
        }
    }

    /// Where each block's dominance ends.
    fn frontiers(&self) -> Vec<HashSet<usize>> {
        let mut frontiers = vec![HashSet::new(); self.successors.len()];
        for &block in &self.order {
            if self.predecessors[block].len() < 2 {
                continue;
            }
            for &from in &self.predecessors[block] {
                let mut runner = from;
                while runner != self.dominator[block] {
                    frontiers[runner].insert(block);
                    runner = self.dominator[runner];
                }
            }
        }
        frontiers
    }
}

/// The variables that are only ever read and written whole.
fn candidates(body: &mut Body, builder: &ModuleBuilder) -> HashMap<usize, usize> {
    let mut candidates = body.variables.clone();
    for block in 0..body.blocks.len() {
        for place in 0..body.blocks[block].len() {
            let mut instruction = body.blocks[block][place].clone();
            let spoiled: Vec<usize> = match &instruction {
                AirInstruction::Load { result_id, pointer, .. } => {
                    let whole = candidates.get(pointer);
                    match whole.is_some_and(|&kind| type_of(body, builder, *result_id) != Some(kind)) {
                        true => vec![*pointer],
                        false => Vec::new(),
                    }
                }
                AirInstruction::Store { value, pointer, .. } => {
                    let whole = candidates.get(pointer);
                    let mut spoiled = vec![*value];
                    if whole.is_some_and(|&kind| type_of(body, builder, *value) != Some(kind)) {
                        spoiled.push(*pointer);
                    }
                    spoiled
                }
                _ => operands(&mut instruction).into_iter().map(|operand| *operand).collect(),
            };
            for address in spoiled {
                candidates.remove(&address);
            }
        }
    }
    candidates
}

fn resolve(replaced: &HashMap<usize, usize>, mut value: usize) -> usize {
    while let Some(&next) = replaced.get(&value) {
        value = next;
    }
    value
}

pub(super) fn promote(body: &mut Body, builder: &mut ModuleBuilder) {
    let graph = Graph::new(body);
    let variables = candidates(body, builder);
    let mut joins: Vec<Vec<(usize, usize)>> = vec![Vec::new(); body.blocks.len()];
    place_joins(body, &graph, &variables, &mut joins);
    let mut replaced: HashMap<usize, usize> = HashMap::new();
    let mut incoming: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
    let mut children = vec![Vec::new(); body.blocks.len()];
    for &block in graph.order.iter().skip(1) {
        children[graph.dominator[block]].push(block);
    }
    let mut current: HashMap<usize, Vec<usize>> = HashMap::new();
    // Each step either enters a block or takes back what entering it defined.
    let mut walk: Vec<Result<usize, Vec<usize>>> = vec![Ok(0)];
    while let Some(step) = walk.pop() {
        let block = match step {
            Ok(block) => block,
            Err(defined) => {
                for variable in defined {
                    current.entry(variable).or_default().pop();
                }
                continue;
            }
        };
        let mut defined = Vec::new();
        for &(variable, result) in &joins[block] {
            current.entry(variable).or_default().push(result);
            defined.push(variable);
        }
        let old = std::mem::take(&mut body.blocks[block]);
        let mut new = Vec::with_capacity(old.len());
        for instruction in old {
            match instruction {
                AirInstruction::Alloca { result_id, .. } if variables.contains_key(&result_id) => {}
                AirInstruction::Load { result_id, pointer, .. } if variables.contains_key(&pointer) => {
                    let value = current.get(&pointer).and_then(|values| values.last().copied());
                    let value = value.unwrap_or_else(|| builder.zero(variables[&pointer]));
                    replaced.insert(result_id, value);
                }
                AirInstruction::Store { value, pointer, .. } if variables.contains_key(&pointer) => {
                    let value = resolve(&replaced, value);
                    current.entry(pointer).or_default().push(value);
                    defined.push(pointer);
                }
                other => new.push(other),
            }
        }
        body.blocks[block] = new;
        for &child in &graph.successors[block] {
            for &(variable, result) in &joins[child] {
                let value = current.get(&variable).and_then(|values| values.last().copied());
                let value = value.unwrap_or_else(|| builder.zero(variables[&variable]));
                incoming.entry(result).or_default().push((value, block));
            }
        }
        walk.push(Err(defined));
        walk.extend(children[block].iter().map(|&child| Ok(child)));
    }
    let needed = needed_joins(body, &joins, &mut incoming, &mut replaced);
    for (block, joins) in joins.iter().enumerate() {
        let made: Vec<AirInstruction> = joins
            .iter()
            .filter(|(_, result)| needed.contains(result))
            .map(|&(_, result_id)| AirInstruction::Phi {
                result_id,
                incoming: incoming.remove(&result_id).unwrap_or_default(),
            })
            .collect();
        body.blocks[block].splice(0..0, made);
    }
    for instruction in body.blocks.iter_mut().flatten() {
        for operand in operands(instruction) {
            *operand = resolve(&replaced, *operand);
        }
    }
    drop_unreachable(body, &graph);
}

fn place_joins(body: &mut Body, graph: &Graph, variables: &HashMap<usize, usize>, joins: &mut [Vec<(usize, usize)>]) {
    let frontiers = graph.frontiers();
    let mut written: HashMap<usize, HashSet<usize>> = HashMap::new();
    let mut read_first: HashMap<usize, HashSet<usize>> = HashMap::new();
    for &block in &graph.order {
        for instruction in &body.blocks[block] {
            match instruction {
                AirInstruction::Load { pointer, .. } if variables.contains_key(pointer) => {
                    if !written.get(pointer).is_some_and(|blocks| blocks.contains(&block)) {
                        read_first.entry(*pointer).or_default().insert(block);
                    }
                }
                AirInstruction::Store { pointer, .. } if variables.contains_key(pointer) => {
                    written.entry(*pointer).or_default().insert(block);
                }
                _ => {}
            }
        }
    }
    let mut ordered: Vec<(&usize, &usize)> = variables.iter().collect();
    ordered.sort_unstable();
    for (&variable, &kind) in ordered {
        let writes = written.remove(&variable).unwrap_or_default();
        let Some(reads) = read_first.remove(&variable) else {
            continue;
        };
        // Where the value the variable has on the way in is read later.
        let mut live: HashSet<usize> = reads.clone();
        let mut walk: Vec<usize> = reads.into_iter().collect();
        while let Some(block) = walk.pop() {
            for &from in &graph.predecessors[block] {
                if !writes.contains(&from) && live.insert(from) {
                    walk.push(from);
                }
            }
        }
        let mut joined = HashSet::new();
        let mut walk: Vec<usize> = writes.iter().copied().collect();
        walk.sort_unstable();
        while let Some(block) = walk.pop() {
            let mut edge: Vec<usize> = frontiers[block].iter().copied().collect();
            edge.sort_unstable();
            for block in edge {
                if live.contains(&block) && joined.insert(block) {
                    let result = body.id(kind);
                    joins[block].push((variable, result));
                    walk.push(block);
                }
            }
        }
    }
}

/// The joins some instruction reads, after those that only pass one value on are taken out.
fn needed_joins(
    body: &mut Body,
    joins: &[Vec<(usize, usize)>],
    incoming: &mut HashMap<usize, Vec<(usize, usize)>>,
    replaced: &mut HashMap<usize, usize>,
) -> HashSet<usize> {
    let mut results: Vec<usize> = joins.iter().flatten().map(|&(_, result)| result).collect();
    loop {
        let mut removed = false;
        results.retain(|&result| {
            let mut only = None;
            for &(value, _) in incoming.get(&result).map(Vec::as_slice).unwrap_or_default() {
                let value = resolve(replaced, value);
                if value == result || only == Some(value) {
                    continue;
                }
                if only.is_some() {
                    return true;
                }
                only = Some(value);
            }
            match only {
                Some(value) => {
                    replaced.insert(result, value);
                    removed = true;
                    false
                }
                None => true,
            }
        });
        if !removed {
            break;
        }
    }
    for values in incoming.values_mut() {
        for (value, _) in values {
            *value = resolve(replaced, *value);
        }
    }
    let joined: HashSet<usize> = results.iter().copied().collect();
    let mut walk = Vec::new();
    for instruction in body.blocks.iter_mut().flatten() {
        for operand in operands(instruction) {
            let value = resolve(replaced, *operand);
            if joined.contains(&value) {
                walk.push(value);
            }
        }
    }
    let mut needed = HashSet::new();
    while let Some(result) = walk.pop() {
        if needed.insert(result) {
            let values = incoming.get(&result).map(Vec::as_slice).unwrap_or_default();
            walk.extend(
                values
                    .iter()
                    .map(|&(value, _)| value)
                    .filter(|value| joined.contains(value)),
            );
        }
    }
    needed
}

fn drop_unreachable(body: &mut Body, graph: &Graph) {
    let mut kept: Vec<usize> = graph.order.clone();
    kept.sort_unstable();
    let numbers: HashMap<usize, usize> = kept.iter().enumerate().map(|(new, &old)| (old, new)).collect();
    let mut old = std::mem::take(&mut body.blocks);
    body.blocks = kept.iter().map(|&block| std::mem::take(&mut old[block])).collect();
    for instruction in body.blocks.iter_mut().flatten() {
        if let AirInstruction::Phi { incoming, .. } = instruction {
            for (_, from) in incoming {
                *from = numbers.get(from).copied().unwrap_or(0);
            }
            continue;
        }
        for target in targets(instruction) {
            *target = numbers.get(target).copied().unwrap_or(0);
        }
    }
}
