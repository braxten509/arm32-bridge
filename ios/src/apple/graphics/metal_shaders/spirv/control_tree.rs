//! Turns AIR's free graph of blocks into a tree of blocks, loops and branches that SPIR-V can hold.
//!
//! Used by `control_emit`. Uses `bitcode_model`. The way is Ramsey's ("Beyond Relooper", 2022):
//! follow the dominator tree; a block with several ways in is written after a labeled construct
//! that every way in leaves, and a loop's header holds its whole loop. Irreducible graphs, which
//! have no such tree, are told apart here and written as a dispatch loop instead.
//!
//! Main parts, in order: `Node`, `successors`, `Graph` (order, dominators and loops) and `tree`.

use crate::apple::graphics::metal_shaders::bitcode_model::{AirFunction, AirInstruction};

/// Past this many nested constructs a shader is written as a dispatch loop.
const DEEPEST: usize = 400;

/// One piece of the structured code. Pieces in a list follow one another.
#[derive(Debug)]
pub(super) enum Node {
    /// The instructions of a block, without its ending.
    Code(usize),
    /// The values the phis of `to` take when control comes from `from`.
    Copies {
        from: usize,
        to: usize,
    },
    /// Goes on at the code of a block: out of a labeled construct, or around a loop again.
    Jump {
        to: usize,
        again: bool,
    },
    /// What leaving `body` by a jump to `label` leads to is what follows this piece.
    Labeled {
        label: usize,
        body: Vec<Node>,
    },
    Loop {
        header: usize,
        body: Vec<Node>,
    },
    /// The two ways of a conditional branch.
    Condition {
        value: usize,
        yes: Vec<Node>,
        no: Vec<Node>,
    },
    /// A switch: the case constants of each way, and the way of every other value.
    Choose {
        value: usize,
        cases: Vec<(Vec<usize>, Vec<Node>)>,
        other: Vec<Node>,
    },
    /// The block's `ret` or `unreachable`.
    End(usize),
}

/// The blocks a block can go to, each once.
pub(super) fn successors(function: &AirFunction, block: usize) -> Vec<usize> {
    let mut found = Vec::new();
    match function.blocks[block].instructions.last() {
        Some(AirInstruction::Branch { target_block }) => found.push(*target_block),
        Some(AirInstruction::CondBranch {
            true_block,
            false_block,
            ..
        }) => found.extend([*true_block, *false_block]),
        Some(AirInstruction::Switch {
            default_block, cases, ..
        }) => {
            found.push(*default_block);
            found.extend(cases.iter().map(|&(_, target)| target));
        }
        _ => {}
    }
    let mut once = Vec::with_capacity(found.len());
    let mut seen = std::collections::HashSet::new();
    once.extend(found.into_iter().filter(|&target| seen.insert(target)));
    once
}

/// What the tree is built from.
struct Graph<'a> {
    function: &'a AirFunction,
    /// Each reachable block's place in reverse postorder.
    order: Vec<usize>,
    header: Vec<bool>,
    /// The blocks that are written behind this one, in reverse postorder.
    after: Vec<Vec<usize>>,
    /// Of those, the ones written inside the loop this block heads.
    within: Vec<Vec<usize>>,
    /// Reached by jumps to a label rather than written where the branch is.
    labeled: Vec<bool>,
}

/// The structured tree of a function, or `None` when its graph cannot have one.
pub(super) fn tree(function: &AirFunction) -> Result<Option<Vec<Node>>, String> {
    let count = function.blocks.len();
    let mut next = Vec::with_capacity(count);
    for block in 0..count {
        let found = successors(function, block);
        if found.iter().any(|&target| target >= count) {
            return Err("a branch to a missing block".to_string());
        }
        next.push(found);
    }
    let reverse = reverse_postorder(&next);
    let mut order = vec![usize::MAX; count];
    for (place, &block) in reverse.iter().enumerate() {
        order[block] = place;
    }
    let mut before = vec![Vec::new(); count];
    for &block in &reverse {
        for &target in &next[block] {
            before[target].push(block);
        }
    }
    let dominator = dominators(&reverse, &order, &before);
    let dominates = |first: usize, mut second: usize| {
        while order[second] > order[first] {
            second = dominator[second];
        }
        second == first
    };
    // Every way back has to go to a block that every way to its start went through.
    let mut header = vec![false; count];
    for &block in &reverse {
        for &target in &next[block] {
            if order[target] <= order[block] {
                if !dominates(target, block) {
                    return Ok(None);
                }
                header[target] = true;
            }
        }
    }
    // The blocks of each loop, outer loops first.
    let mut loops: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut marks = vec![usize::MAX; count];
    for &head in reverse.iter().filter(|&&block| header[block]) {
        marks[head] = head;
        loops[head].push(head);
        let mut pending: Vec<usize> = before[head]
            .iter()
            .copied()
            .filter(|&from| order[from] >= order[head])
            .collect();
        while let Some(block) = pending.pop() {
            if marks[block] != head {
                marks[block] = head;
                loops[block].push(head);
                pending.extend(&before[block]);
            }
        }
    }
    let mut graph = Graph {
        function,
        order,
        header,
        after: vec![Vec::new(); count],
        within: vec![Vec::new(); count],
        labeled: vec![false; count],
    };
    for &block in reverse.iter().skip(1) {
        let parent = dominator[block];
        // A block behind a loop goes behind the outermost loop it is not part of.
        let left = loops[parent].iter().copied().find(|head| !loops[block].contains(head));
        let forward = before[block]
            .iter()
            .filter(|&&from| graph.order[from] < graph.order[block])
            .count();
        match left {
            Some(head) => {
                graph.labeled[block] = true;
                graph.after[head].push(block);
            }
            None if forward >= 2 => {
                graph.labeled[block] = true;
                if graph.header[parent] {
                    graph.within[parent].push(block);
                } else {
                    graph.after[parent].push(block);
                }
            }
            None => {}
        }
    }
    let mut depth = 0;
    Ok(graph.node(0, &mut depth))
}

fn reverse_postorder(next: &[Vec<usize>]) -> Vec<usize> {
    let mut seen = vec![false; next.len()];
    let mut done = Vec::new();
    if next.is_empty() {
        return done;
    }
    let mut stack = vec![(0usize, 0usize)];
    seen[0] = true;
    while let Some(top) = stack.last_mut() {
        let (block, child) = *top;
        match next[block].get(child) {
            Some(&target) => {
                top.1 += 1;
                if !seen[target] {
                    seen[target] = true;
                    stack.push((target, 0));
                }
            }
            None => {
                done.push(block);
                stack.pop();
            }
        }
    }
    done.reverse();
    done
}

/// Each block's immediate dominator (Cooper, Harvey and Kennedy).
fn dominators(reverse: &[usize], order: &[usize], before: &[Vec<usize>]) -> Vec<usize> {
    let mut dominator = vec![usize::MAX; before.len()];
    if reverse.is_empty() {
        return dominator;
    }
    dominator[reverse[0]] = reverse[0];
    let mut changed = true;
    while changed {
        changed = false;
        for &block in reverse.iter().skip(1) {
            let mut found = usize::MAX;
            for &from in &before[block] {
                if dominator[from] == usize::MAX {
                    continue;
                }
                if found == usize::MAX {
                    found = from;
                    continue;
                }
                let mut other = from;
                while other != found {
                    while order[other] > order[found] {
                        other = dominator[other];
                    }
                    while order[found] > order[other] {
                        found = dominator[found];
                    }
                }
            }
            if dominator[block] != found {
                dominator[block] = found;
                changed = true;
            }
        }
    }
    dominator
}

impl Graph<'_> {
    /// A block with everything written behind it; `None` when it nests too deeply.
    fn node(&self, block: usize, depth: &mut usize) -> Option<Vec<Node>> {
        *depth += 1;
        if *depth > DEEPEST {
            return None;
        }
        let pieces = if self.header[block] {
            let inside = self.wrapped(block, &self.within[block], depth)?;
            let whole = Node::Loop {
                header: block,
                body: inside,
            };
            self.around(vec![whole], &self.after[block], depth)?
        } else {
            let mut behind = self.within[block].clone();
            behind.extend(&self.after[block]);
            self.wrapped(block, &behind, depth)?
        };
        *depth -= 1;
        Some(pieces)
    }

    /// The block's own code, wrapped in the constructs its labeled blocks need.
    fn wrapped(&self, block: usize, behind: &[usize], depth: &mut usize) -> Option<Vec<Node>> {
        let mut own = vec![Node::Code(block)];
        self.ending(block, depth, &mut own)?;
        self.around(own, behind, depth)
    }

    /// Wraps `inside` in one labeled construct for each block of `behind`, earliest innermost.
    fn around(&self, mut inside: Vec<Node>, behind: &[usize], depth: &mut usize) -> Option<Vec<Node>> {
        for &label in behind {
            let mut pieces = vec![Node::Labeled { label, body: inside }];
            pieces.extend(self.node(label, depth)?);
            inside = pieces;
        }
        Some(inside)
    }

    /// The way from `from` to `to`: its copies, then a jump or the block itself.
    fn way(&self, from: usize, to: usize, depth: &mut usize) -> Option<Vec<Node>> {
        let mut pieces = vec![Node::Copies { from, to }];
        if self.order[to] <= self.order[from] {
            pieces.push(Node::Jump { to, again: true });
        } else if self.labeled[to] {
            pieces.push(Node::Jump { to, again: false });
        } else {
            pieces.extend(self.node(to, depth)?);
        }
        Some(pieces)
    }

    fn ending(&self, block: usize, depth: &mut usize, own: &mut Vec<Node>) -> Option<()> {
        match self.function.blocks[block].instructions.last() {
            Some(AirInstruction::Branch { target_block }) => own.extend(self.way(block, *target_block, depth)?),
            Some(AirInstruction::CondBranch {
                condition,
                true_block,
                false_block,
            }) => {
                if true_block == false_block {
                    own.extend(self.way(block, *true_block, depth)?);
                } else {
                    let yes = self.way(block, *true_block, depth)?;
                    let no = self.way(block, *false_block, depth)?;
                    own.push(Node::Condition {
                        value: *condition,
                        yes,
                        no,
                    });
                }
            }
            Some(AirInstruction::Switch {
                value,
                default_block,
                cases,
            }) => {
                let mut targets: Vec<(usize, Vec<usize>)> = Vec::new();
                let mut place = std::collections::HashMap::new();
                for &(case, target) in cases {
                    if target == *default_block {
                        continue;
                    }
                    let at = *place.entry(target).or_insert_with(|| {
                        targets.push((target, Vec::new()));
                        targets.len() - 1
                    });
                    targets[at].1.push(case);
                }
                let mut ways = Vec::with_capacity(targets.len());
                for (target, constants) in targets {
                    ways.push((constants, self.way(block, target, depth)?));
                }
                let other = self.way(block, *default_block, depth)?;
                if ways.is_empty() {
                    own.extend(other);
                } else {
                    own.push(Node::Choose {
                        value: *value,
                        cases: ways,
                        other,
                    });
                }
            }
            _ => own.push(Node::End(block)),
        }
        Some(())
    }
}
