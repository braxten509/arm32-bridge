//! Statements: declarations, loops, branches and returns.
//!
//! Used by `calls` and `entry` for a function's body. Uses `value`, `body`, `expressions` and
//! `convert`. Every variable gets room of its own; `promote` keeps most of them in values.
//!
//! Main parts, in order: `statements`, declarations, `if`, the loops, `switch` and `return`.

use std::collections::HashMap;

use std::rc::Rc;

use super::super::msl_types::{AddressSpace, MslExpression, MslStatement, MslType, MslVariable};
use super::types::{Scalar, Type, CONSTANT, THREADGROUP};
use super::value::{Jumps, Lowerer, Operand, Place, Value};

impl Lowerer<'_> {
    pub(super) fn statements(&mut self, list: &[MslStatement]) -> Result<(), String> {
        for statement in list {
            self.statement(statement)?;
        }
        Ok(())
    }

    /// A statement that has names of its own, as a branch or a loop's body does.
    fn scoped(&mut self, statement: &MslStatement) -> Result<(), String> {
        self.scopes.push(HashMap::new());
        let done = self.statement(statement);
        self.scopes.pop();
        done
    }

    pub(super) fn statement(&mut self, statement: &MslStatement) -> Result<(), String> {
        use MslStatement as S;
        if self.body.too_large() {
            return Err("the shader grows too large".to_string());
        }
        match statement {
            S::Block(list) => {
                self.scopes.push(HashMap::new());
                let done = self.statements(list);
                self.scopes.pop();
                done
            }
            S::VariableDeclaration {
                variable_type,
                declarations,
            } => declarations
                .iter()
                .try_for_each(|variable| self.declaration(variable_type, variable)),
            S::Shared {
                variable_type,
                declarations,
            } => declarations
                .iter()
                .try_for_each(|variable| self.shared(variable_type, variable)),
            S::Expression(expression) => self.discarded(expression),
            S::Return(value) => self.leave(value.as_ref()),
            S::If {
                condition,
                then_branch,
                else_branch,
            } => self.branch_on(condition, then_branch, else_branch.as_deref()),
            S::While { condition, body } => self.repeat(None, Some(condition), None, body, false),
            S::DoWhile { body, condition } => self.repeat(None, Some(condition), None, body, true),
            S::For {
                initializer,
                condition,
                step,
                body,
            } => {
                self.scopes.push(HashMap::new());
                let done = self.repeat(initializer.as_deref(), condition.as_ref(), step.as_ref(), body, false);
                self.scopes.pop();
                done
            }
            S::Switch { expression, cases } => self.switch(expression, cases),
            S::Break => {
                let jumps = self.jumps.last().ok_or("'break' outside a loop")?;
                let target = jumps.breaks;
                self.body.jump(target);
                Ok(())
            }
            S::Continue => {
                let target = self.jumps.iter().rev().find_map(|jumps| jumps.continues);
                self.body.jump(target.ok_or("'continue' outside a loop")?);
                Ok(())
            }
            S::Discard => {
                self.body.call(None, "air.discard_fragment", Vec::new());
                Ok(())
            }
            S::Sampler(sampler) => {
                let value = self.written_sampler(sampler.settings);
                self.declare(&sampler.name, Operand::Value(value));
                Ok(())
            }
            S::Empty => Ok(()),
        }
    }

    /// The type a variable's declaration says, with its own array lengths.
    fn declared_type(
        &mut self,
        written: &MslType,
        variable: &MslVariable,
        space: AddressSpace,
    ) -> Result<Type, String> {
        let mut written = written.clone();
        written.dimensions.splice(0..0, variable.dimensions.iter().cloned());
        let names = self.names.clone();
        self.types.resolve(&written, space, &names)
    }

    fn declaration(&mut self, written: &MslType, variable: &MslVariable) -> Result<(), String> {
        let name = &variable.name;
        if written.name == "auto" {
            let initializer = variable.initializer.as_ref().ok_or("'auto' without a value")?;
            let value = self.expression(initializer, None)?;
            let value = self.read(value)?;
            let value = self.kept(&value)?;
            self.declare(name, Operand::Place(value));
            return Ok(());
        }
        let is_reference = written.is_reference || variable.is_reference;
        let kind = self.declared_type(written, variable, AddressSpace::None)?;
        if is_reference {
            let initializer = variable.initializer.as_ref().ok_or("a reference to nothing")?;
            let target = self.expression(initializer, Some(&kind))?;
            // A reference is another name for the place; a value gets a place of its own.
            let place = match target {
                Operand::Place(place) if place.kind == kind && place.lanes.is_none() => place,
                other => {
                    let value = self.read(other)?;
                    let value = self.convert(value, &kind.loaded())?;
                    self.kept(&value)?
                }
            };
            self.declare(name, Operand::Place(place));
            return Ok(());
        }
        let kind = self.listed_space(kind, variable.initializer.as_ref())?;
        if let (Type::Sampler, Some(initializer)) = (&kind, &variable.initializer) {
            // A sampler keeps its settings by name, so lookups can tell them.
            let value = self.expression(initializer, Some(&kind))?;
            self.declare(name, value);
            return Ok(());
        }
        let value = match &variable.initializer {
            Some(initializer) => Some(self.initial(initializer, &kind)?),
            None => None,
        };
        // A pointer's own space is that of what it is given, whatever the declaration says.
        let kind = match (&kind, &value) {
            (Type::Pointer(..), Some(value)) if matches!(value.kind, Type::Pointer(..)) => match (&kind, &value.kind) {
                (Type::Pointer(to, _), Type::Pointer(_, space)) => Type::Pointer(to.clone(), *space),
                _ => kind.clone(),
            },
            _ => kind,
        };
        let place = self.variable(&kind);
        if let Some(value) = value {
            self.store_place(&place, &value)?;
        }
        self.declare(name, Operand::Place(place));
        Ok(())
    }

    /// A list of pointers takes the space of its first one, which the declaration does not keep.
    fn listed_space(&mut self, kind: Type, initializer: Option<&MslExpression>) -> Result<Type, String> {
        let Type::Array(element, count) = &kind else {
            return Ok(kind);
        };
        let (Type::Pointer(to, _), Some(MslExpression::InitializerList(items))) = (element.as_ref(), initializer)
        else {
            return Ok(kind);
        };
        let Some(first) = items.first() else {
            return Ok(kind);
        };
        Ok(match self.kind_of(first, None)? {
            Type::Pointer(_, space) => Type::Array(Rc::new(Type::Pointer(to.clone(), space)), *count),
            _ => kind,
        })
    }

    /// `threadgroup float shared[64];`: memory the threads of a group share.
    fn shared(&mut self, written: &MslType, variable: &MslVariable) -> Result<(), String> {
        let is_pointer = written.is_pointer;
        if is_pointer || written.is_reference || variable.is_reference {
            // A pointer into threadgroup memory is a variable of the thread's own.
            let mut space_written = written.clone();
            space_written
                .dimensions
                .splice(0..0, variable.dimensions.iter().cloned());
            if !is_pointer {
                return self.declaration(written, variable);
            }
            let names = self.names.clone();
            let kind = self.types.resolve(&space_written, AddressSpace::Threadgroup, &names)?;
            let value = match &variable.initializer {
                Some(initializer) => Some(self.initial(initializer, &kind)?),
                None => None,
            };
            let place = self.variable(&kind);
            if let Some(value) = value {
                self.store_place(&place, &value)?;
            }
            self.declare(&variable.name, Operand::Place(place));
            return Ok(());
        }
        let kind = self.declared_type(written, variable, AddressSpace::Threadgroup)?;
        let memory = self.builder.memory_type(&kind);
        let address = self.builder.global(memory, THREADGROUP, None);
        self.declare(&variable.name, Operand::Place(Place::new(address, kind, THREADGROUP)));
        Ok(())
    }

    /// The value of a sampler written in the shader, as the constant Apple's compiler makes.
    pub(super) fn written_sampler(&mut self, settings: u64) -> Value {
        let id = match self.samplers.get(&settings) {
            Some(&known) => known,
            None => {
                let long = self.builder.integer_type(64);
                let value = self.builder.number(long, settings);
                let id = self.builder.global(long, CONSTANT, Some(value));
                self.samplers.insert(settings, id);
                let word = self.builder.text("air.sampler_state");
                let said = self.builder.said_value(id);
                let node = self.builder.tuple(&[word, said]);
                self.builder.name_metadata("air.sampler_states", node);
                id
            }
        };
        Value::new(id, Type::Sampler)
    }

    /// The value of a condition.
    pub(super) fn condition(&mut self, expression: &MslExpression) -> Result<usize, String> {
        let value = self.expression(expression, None)?;
        let value = self.read(value)?;
        Ok(self.convert(value, &Type::Scalar(Scalar::Bool))?.id)
    }

    fn branch_on(
        &mut self,
        condition: &MslExpression,
        then_branch: &MslStatement,
        else_branch: Option<&MslStatement>,
    ) -> Result<(), String> {
        // A branch a constant decides is not written, as a template's or a feature's may not fit.
        let names = self.names.clone();
        if !self.shadowed(condition) {
            if let Some(known) = self.types.number(condition, &names, 0) {
                return match (known != 0, else_branch) {
                    (true, _) => self.scoped(then_branch),
                    (false, Some(other)) => self.scoped(other),
                    (false, None) => Ok(()),
                };
            }
        }
        let condition = self.condition(condition)?;
        let yes = self.body.new_block();
        let no = self.body.new_block();
        let after = match else_branch {
            Some(_) => self.body.new_block(),
            None => no,
        };
        self.body.branch(condition, yes, no);
        self.body.switch_to(yes);
        self.scoped(then_branch)?;
        self.body.jump(after);
        if let Some(other) = else_branch {
            self.body.switch_to(no);
            self.scoped(other)?;
            self.body.jump(after);
        }
        self.body.switch_to(after);
        Ok(())
    }

    /// Whether a local name hides one an expression uses, so it cannot be worked out early.
    fn shadowed(&self, expression: &MslExpression) -> bool {
        use MslExpression as E;
        match expression {
            E::Ident(name) => self.find(name).is_some(),
            E::Unary { operand, .. } => self.shadowed(operand),
            E::Binary { left, right, .. } => self.shadowed(left) || self.shadowed(right),
            E::Ternary {
                condition,
                then_expression,
                else_expression,
            } => self.shadowed(condition) || self.shadowed(then_expression) || self.shadowed(else_expression),
            E::Cast { expression, .. } => self.shadowed(expression),
            _ => false,
        }
    }

    fn repeat(
        &mut self,
        initializer: Option<&MslStatement>,
        condition: Option<&MslExpression>,
        step: Option<&MslExpression>,
        body: &MslStatement,
        body_first: bool,
    ) -> Result<(), String> {
        if let Some(initializer) = initializer {
            self.statement(initializer)?;
        }
        let head = self.body.new_block();
        let inside = self.body.new_block();
        let again = self.body.new_block();
        let after = self.body.new_block();
        self.body.jump(match body_first {
            true => inside,
            false => head,
        });
        self.body.switch_to(head);
        match condition {
            Some(condition) => {
                let condition = self.condition(condition)?;
                self.body.branch(condition, inside, after);
            }
            None => self.body.jump(inside),
        }
        self.body.switch_to(inside);
        self.jumps.push(Jumps {
            breaks: after,
            continues: Some(again),
        });
        let done = self.scoped(body);
        self.jumps.pop();
        done?;
        self.body.jump(again);
        self.body.switch_to(again);
        if let Some(step) = step {
            self.discarded(step)?;
        }
        self.body.jump(head);
        self.body.switch_to(after);
        Ok(())
    }

    fn switch(
        &mut self,
        expression: &MslExpression,
        cases: &[(Option<MslExpression>, Vec<MslStatement>)],
    ) -> Result<(), String> {
        let value = self.expression(expression, None)?;
        let value = self.read(value)?;
        let Some((scalar, 1)) = value.kind.numbers() else {
            return Err("a switch on what is no number".to_string());
        };
        let scalar = scalar.promoted();
        let value = self.convert(value, &Type::Scalar(scalar))?;
        let type_index = self.builder.scalar_type(scalar);
        let after = self.body.new_block();
        let blocks: Vec<usize> = cases.iter().map(|_| self.body.new_block()).collect();
        let mut default = after;
        let mut targets = Vec::new();
        let names = self.names.clone();
        for ((label, _), &block) in cases.iter().zip(&blocks) {
            match label {
                Some(label) => {
                    let number = self
                        .types
                        .number(label, &names, 0)
                        .ok_or("a case that is no constant")?;
                    let mask = match scalar.bits() {
                        64 => u64::MAX,
                        bits => (1u64 << bits) - 1,
                    };
                    let number = self.builder.number(type_index, number as u64 & mask);
                    targets.push((number, block));
                }
                None => default = block,
            }
        }
        self.body.push(super::super::bitcode_model::AirInstruction::Switch {
            value: value.id,
            default_block: default,
            cases: targets,
        });
        self.scopes.push(HashMap::new());
        self.jumps.push(Jumps {
            breaks: after,
            continues: None,
        });
        let mut done = Ok(());
        for (at, (_, statements)) in cases.iter().enumerate() {
            self.body.switch_to(blocks[at]);
            done = self.statements(statements);
            if done.is_err() {
                break;
            }
            // A case without a `break` runs on into the next.
            self.body.jump(blocks.get(at + 1).copied().unwrap_or(after));
        }
        self.jumps.pop();
        self.scopes.pop();
        done?;
        self.body.switch_to(after);
        Ok(())
    }

    fn leave(&mut self, value: Option<&MslExpression>) -> Result<(), String> {
        let target = self.returns.last().ok_or("'return' outside a function")?;
        let (block, place) = (target.block, target.place.clone());
        if let Some(value) = value {
            match place {
                Some(place) => {
                    let value = self.initial(value, &place.kind)?;
                    self.store_place(&place, &value)?;
                }
                None => self.discarded(value)?,
            }
        }
        self.body.jump(block);
        Ok(())
    }
}
