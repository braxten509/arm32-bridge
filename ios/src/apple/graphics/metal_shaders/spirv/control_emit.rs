//! Writes a function's body with structured control flow, from the tree `control_tree` made.
//!
//! Used by `entry` and `function_tables` for every function. Uses `control_tree`, `instructions`
//! and `stage_outputs`. SPIR-V lets a branch leave only the construct it is directly in (or the
//! closest loop or switch), so a jump further out sets a variable, leaves one construct and is
//! taken up again behind it.
//!
//! Main parts, in order: `Frame`, `emit_body`, the pieces of the tree, jumps, and the dispatch
//! loop for graphs without structure.

use super::control_tree::{successors, tree, Node};
use super::opcodes::op;
use super::translator::Translator;
use crate::apple::graphics::metal_shaders::bitcode_model::{AirFunction, AirInstruction};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Construct {
    Loop,
    Switch,
    Selection,
}

/// One construct the code being written is inside of.
struct Frame {
    construct: Construct,
    merge: u32,
    /// Where a loop goes round again.
    again: u32,
    header: Option<usize>,
    /// The block whose code follows the merge.
    label: Option<usize>,
    /// Jumps further out that pass through the merge, as (block, goes round).
    pending: Vec<(usize, bool)>,
    /// Whether something branches to the merge on its own account.
    reached: bool,
}

/// What `emit_body` keeps while it writes.
struct Writer {
    frames: Vec<Frame>,
    exit: u32,
}

impl Translator<'_> {
    /// Writes every block of the current function, ending every path.
    pub(super) fn emit_body(&mut self) -> Result<(), String> {
        let function = self.function;
        if function.blocks.is_empty() {
            return Err("a function without a body".to_string());
        }
        match tree(function)? {
            Some(nodes) => {
                let word = self.builder.type_u32();
                let zero = self.builder.constant_u32(0);
                let mut writer = Writer {
                    frames: Vec::new(),
                    exit: self.builder.local_starting_as(word, zero),
                };
                self.emit_nodes(&mut writer, &nodes)?;
                if self.builder.is_block_open() {
                    self.builder.terminate(op::UNREACHABLE, &[]);
                }
                Ok(())
            }
            None => self.emit_dispatch(),
        }
    }

    fn emit_nodes(&mut self, writer: &mut Writer, nodes: &[Node]) -> Result<(), String> {
        for node in nodes {
            self.emit_node(writer, node, None)?;
        }
        Ok(())
    }

    fn emit_node(&mut self, writer: &mut Writer, node: &Node, label: Option<usize>) -> Result<(), String> {
        match node {
            Node::Code(block) => self.emit_block(*block),
            Node::Copies { from, to } => self.phi_copies(*from, *to),
            Node::Jump { to, again } => self.jump(writer, *to, *again, false),
            Node::Labeled { label, body } => self.emit_labeled(writer, *label, body),
            Node::Loop { header, body } => self.emit_loop(writer, *header, body, label),
            Node::Condition { value, yes, no } => {
                let condition = self.value(*value)?;
                let (first, second, merge) = (self.builder.id(), self.builder.id(), self.builder.id());
                self.builder.effect(op::SELECTION_MERGE, &[merge, 0]);
                self.builder
                    .terminate(op::BRANCH_CONDITIONAL, &[condition, first, second]);
                writer.frames.push(frame(Construct::Selection, merge, 0, None, label));
                self.builder.label(first);
                self.emit_nodes(writer, yes)?;
                self.close_arm(writer);
                self.builder.label(second);
                self.emit_nodes(writer, no)?;
                self.close_arm(writer);
                self.after_merge(writer)
            }
            Node::Choose { value, cases, other } => self.emit_choose(writer, *value, cases, other, label),
            Node::End(block) => self.emit_end(*block),
        }
    }

    /// Sends an arm that is still open to its construct's merge.
    fn close_arm(&mut self, writer: &mut Writer) {
        if self.builder.is_block_open() {
            if let Some(top) = writer.frames.last_mut() {
                top.reached = true;
                self.builder.branch(top.merge);
            }
        }
    }

    fn emit_labeled(&mut self, writer: &mut Writer, label: usize, body: &[Node]) -> Result<(), String> {
        if let Some((last, start)) = body.split_last() {
            // A branch or loop at the end can use the labeled block as its own merge.
            let takes_merge = matches!(last, Node::Condition { .. } | Node::Choose { .. } | Node::Loop { .. });
            if takes_merge && !jumps_to(start, label) {
                self.emit_nodes(writer, start)?;
                return self.emit_node(writer, last, Some(label));
            }
            // The only way in being the end of the body needs no construct at all.
            if matches!(last, Node::Jump { to, again: false } if *to == label) && !jumps_to(start, label) {
                return self.emit_nodes(writer, start);
            }
        }
        let (inside, merge) = (self.builder.id(), self.builder.id());
        let zero = self.builder.constant_u32(0);
        self.builder.effect(op::SELECTION_MERGE, &[merge, 0]);
        self.builder.terminate(op::SWITCH, &[zero, inside]);
        writer
            .frames
            .push(frame(Construct::Switch, merge, 0, None, Some(label)));
        self.builder.label(inside);
        self.emit_nodes(writer, body)?;
        self.close_arm(writer);
        self.after_merge(writer)
    }

    fn emit_loop(
        &mut self,
        writer: &mut Writer,
        header: usize,
        body: &[Node],
        label: Option<usize>,
    ) -> Result<(), String> {
        let [head, inside, again, merge] = [(); 4].map(|()| self.builder.id());
        self.builder.branch(head);
        self.builder.label(head);
        self.builder.effect(op::LOOP_MERGE, &[merge, again, 0]);
        self.builder.branch(inside);
        writer
            .frames
            .push(frame(Construct::Loop, merge, again, Some(header), label));
        self.builder.label(inside);
        self.emit_nodes(writer, body)?;
        if self.builder.is_block_open() {
            self.builder.branch(again);
        }
        self.builder.label(again);
        self.builder.branch(head);
        self.after_merge(writer)
    }

    fn emit_choose(
        &mut self,
        writer: &mut Writer,
        value: usize,
        cases: &[(Vec<usize>, Vec<Node>)],
        other: &[Node],
        label: Option<usize>,
    ) -> Result<(), String> {
        let selector = self.value(value)?;
        let wide = self.builder.width_of(self.builder.type_of(selector)) == 64;
        let merge = self.builder.id();
        let fallback = self.builder.id();
        let mut operands = vec![selector, fallback];
        let mut labels = Vec::with_capacity(cases.len());
        for (constants, _) in cases {
            let way = self.builder.id();
            labels.push(way);
            for &constant in constants {
                let number = self
                    .constant_integer(constant)
                    .ok_or("a switch case that is no constant")? as u64;
                operands.push(number as u32);
                if wide {
                    operands.push((number >> 32) as u32);
                }
                operands.push(way);
            }
        }
        self.builder.effect(op::SELECTION_MERGE, &[merge, 0]);
        self.builder.terminate(op::SWITCH, &operands);
        writer.frames.push(frame(Construct::Switch, merge, 0, None, label));
        for ((_, nodes), way) in cases.iter().zip(labels) {
            self.builder.label(way);
            self.emit_nodes(writer, nodes)?;
            self.close_arm(writer);
        }
        self.builder.label(fallback);
        self.emit_nodes(writer, other)?;
        self.close_arm(writer);
        self.after_merge(writer)
    }

    /// Writes the merge block of the innermost construct and takes up the jumps passing it.
    fn after_merge(&mut self, writer: &mut Writer) -> Result<(), String> {
        let Some(done) = writer.frames.pop() else {
            return Ok(());
        };
        self.builder.label(done.merge);
        let boolean = self.builder.type_bool();
        let word = self.builder.type_u32();
        for &(to, again) in &done.pending {
            let exit = self.builder.value(op::LOAD, word, &[writer.exit]);
            let wanted = self.builder.constant_u32(code(to, again));
            let taken = self.builder.value(op::INTEGER_EQUAL, boolean, &[exit, wanted]);
            let (inside, rest) = (self.builder.id(), self.builder.id());
            self.builder.effect(op::SELECTION_MERGE, &[rest, 0]);
            self.builder.terminate(op::BRANCH_CONDITIONAL, &[taken, inside, rest]);
            writer.frames.push(frame(Construct::Selection, rest, 0, None, None));
            self.builder.label(inside);
            self.jump(writer, to, again, true)?;
            self.close_arm(writer);
            writer.frames.pop();
            self.builder.label(rest);
        }
        // Without a labeled block behind it, only jumps passing through arrive here.
        if done.label.is_none() && !done.reached {
            self.builder.terminate(op::UNREACHABLE, &[]);
        }
        Ok(())
    }

    fn jump(&mut self, writer: &mut Writer, to: usize, again: bool, taken_up: bool) -> Result<(), String> {
        let target = writer.frames.iter().rposition(|frame| match again {
            true => frame.header == Some(to),
            false => frame.label == Some(to),
        });
        let Some(target) = target else {
            // A labeled block right behind needs no branch.
            return match again {
                true => Err("a way back to no loop".to_string()),
                false => Ok(()),
            };
        };
        let above = &writer.frames[target + 1..];
        let direct = match (again, writer.frames[target].construct) {
            (true, _) => above.iter().all(|frame| frame.construct != Construct::Loop),
            (false, Construct::Selection) => above.is_empty(),
            (false, _) => above.iter().all(|frame| frame.construct == Construct::Selection),
        };
        if direct {
            if taken_up {
                let zero = self.builder.constant_u32(0);
                self.builder.effect(op::STORE, &[writer.exit, zero]);
            }
            let frame = &mut writer.frames[target];
            let label = if again {
                frame.again
            } else {
                frame.reached = true;
                frame.merge
            };
            self.builder.branch(label);
            return Ok(());
        }
        let wanted = self.builder.constant_u32(code(to, again));
        self.builder.effect(op::STORE, &[writer.exit, wanted]);
        let through = writer
            .frames
            .iter()
            .rposition(|frame| frame.construct != Construct::Selection)
            .filter(|&place| place > target)
            .unwrap_or(writer.frames.len() - 1);
        let frame = &mut writer.frames[through];
        if !frame.pending.contains(&(to, again)) {
            frame.pending.push((to, again));
        }
        // Behind the merge the exit is looked at, so the merge is one that is arrived at.
        frame.reached = true;
        let merge = frame.merge;
        self.builder.branch(merge);
        Ok(())
    }

    /// The instructions of a block, all but the one that ends it.
    fn emit_block(&mut self, block: usize) -> Result<(), String> {
        let function: &AirFunction = self.function;
        self.block = block;
        let Some((_, plain)) = function.blocks[block].instructions.split_last() else {
            return Ok(());
        };
        for instruction in plain {
            self.instruction(instruction)?;
        }
        Ok(())
    }

    fn emit_end(&mut self, block: usize) -> Result<(), String> {
        self.block = block;
        match self.function.blocks[block].instructions.last() {
            Some(AirInstruction::Return { value }) => self.emit_return(*value),
            Some(AirInstruction::Unreachable) | None => {
                self.builder.terminate(op::UNREACHABLE, &[]);
                Ok(())
            }
            Some(_) => Err("a block that does not end".to_string()),
        }
    }

    /// Gives every phi of `to` the value it takes coming from `from`, all at once.
    fn phi_copies(&mut self, from: usize, to: usize) -> Result<(), String> {
        let function: &AirFunction = self.function;
        self.block = from;
        let mut copies = Vec::new();
        for instruction in &function.blocks[to].instructions {
            if let AirInstruction::Phi { result_id, incoming } = instruction {
                if let Some(&(value, _)) = incoming.iter().find(|(_, source)| *source == from) {
                    let loaded = self.value(value)?;
                    copies.push((*result_id, loaded));
                }
            }
        }
        for (result, loaded) in copies {
            let &(variable, _) = self.variables.get(&result).ok_or("a phi without a variable")?;
            self.builder.effect(op::STORE, &[variable, loaded]);
        }
        Ok(())
    }

    /// Any graph at all: a loop around a switch over the number of the block to run next.
    fn emit_dispatch(&mut self) -> Result<(), String> {
        let function: &AirFunction = self.function;
        let word = self.builder.type_u32();
        let zero = self.builder.constant_u32(0);
        let next = self.builder.local_starting_as(word, zero);
        let [head, inside, again, merge, chosen] = [(); 5].map(|()| self.builder.id());
        let labels: Vec<u32> = function.blocks.iter().map(|_| self.builder.id()).collect();
        let nothing = self.builder.id();
        self.builder.branch(head);
        self.builder.label(head);
        self.builder.effect(op::LOOP_MERGE, &[merge, again, 0]);
        self.builder.branch(inside);
        self.builder.label(inside);
        let selector = self.builder.value(op::LOAD, word, &[next]);
        let mut operands = vec![selector, nothing];
        for (block, &label) in labels.iter().enumerate() {
            operands.extend([block as u32, label]);
        }
        self.builder.effect(op::SELECTION_MERGE, &[chosen, 0]);
        self.builder.terminate(op::SWITCH, &operands);
        for (block, &label) in labels.iter().enumerate() {
            self.builder.label(label);
            self.emit_block(block)?;
            self.dispatch_end(block, next, chosen)?;
        }
        self.builder.label(nothing);
        self.builder.terminate(op::UNREACHABLE, &[]);
        self.builder.label(chosen);
        self.builder.branch(again);
        self.builder.label(again);
        self.builder.branch(head);
        self.builder.label(merge);
        self.builder.terminate(op::UNREACHABLE, &[]);
        Ok(())
    }

    /// The ending of one case of the dispatch loop: which block runs next.
    fn dispatch_end(&mut self, block: usize, next: u32, chosen: u32) -> Result<(), String> {
        let function: &AirFunction = self.function;
        let targets = successors(function, block);
        if targets.is_empty() {
            return self.emit_end(block);
        }
        let go = |translator: &mut Self, to: usize| -> Result<(), String> {
            translator.phi_copies(block, to)?;
            let number = translator.builder.constant_u32(to as u32);
            translator.builder.effect(op::STORE, &[next, number]);
            Ok(())
        };
        let boolean = self.builder.type_bool();
        match function.blocks[block].instructions.last() {
            Some(AirInstruction::CondBranch {
                condition,
                true_block,
                false_block,
            }) if true_block != false_block => {
                let condition = self.value(*condition)?;
                let (yes, no, merge) = (self.builder.id(), self.builder.id(), self.builder.id());
                self.builder.effect(op::SELECTION_MERGE, &[merge, 0]);
                self.builder.terminate(op::BRANCH_CONDITIONAL, &[condition, yes, no]);
                self.builder.label(yes);
                go(self, *true_block)?;
                self.builder.branch(merge);
                self.builder.label(no);
                go(self, *false_block)?;
                self.builder.branch(merge);
                self.builder.label(merge);
            }
            Some(AirInstruction::Switch {
                value,
                default_block,
                cases,
            }) => {
                let value = self.value(*value)?;
                go(self, *default_block)?;
                for &(case, to) in cases {
                    let wanted = self.constant(case, 0)?;
                    let equal = self.builder.value(op::INTEGER_EQUAL, boolean, &[value, wanted]);
                    self.when(equal, |translator| go(translator, to))?;
                }
            }
            _ => go(self, targets[0])?,
        }
        self.builder.branch(chosen);
        Ok(())
    }
}

fn frame(construct: Construct, merge: u32, again: u32, header: Option<usize>, label: Option<usize>) -> Frame {
    Frame {
        construct,
        merge,
        again,
        header,
        label,
        pending: Vec::new(),
        reached: false,
    }
}

fn code(to: usize, again: bool) -> u32 {
    (to as u32) * 2 + u32::from(again) + 1
}

/// Whether anything in these pieces jumps to the labeled block `label`.
fn jumps_to(nodes: &[Node], label: usize) -> bool {
    nodes.iter().any(|node| match node {
        Node::Jump { to, again } => !again && *to == label,
        Node::Labeled { body, .. } | Node::Loop { body, .. } => jumps_to(body, label),
        Node::Condition { yes, no, .. } => jumps_to(yes, label) || jumps_to(no, label),
        Node::Choose { cases, other, .. } => {
            cases.iter().any(|(_, nodes)| jumps_to(nodes, label)) || jumps_to(other, label)
        }
        Node::Code(_) | Node::Copies { .. } | Node::End(_) => false,
    })
}
