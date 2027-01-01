//! Rewrites a program's functions so that held textures, samplers and pointers are plain arguments.
//!
//! Used by `msl_parser.rs` after reading a program. A function that is handed a holding struct gets
//! one parameter more for each thing it holds, calls hand those over, and what a member is filled
//! with is kept here instead of in the shader. Uses `msl_held_resources`, `msl_held_choices` for a
//! thing the two sides of an `if` fill differently, and `msl_types`.
//!
//! Main parts, in order: `lift_held_resources`, the parameters, the statements, filling a variable,
//! assignments, and the expressions.

use std::collections::{HashMap, HashSet};

use super::msl_held_choices::{self as choices, Scope, Slot, Variable};
use super::msl_held_resources::{Holders, Member};
use super::msl_types::{
    AddressSpace, MslExpression, MslFunction, MslParameter, MslProgram, MslStatement, MslType, MslVariable,
};

/// A place reached from such a variable: its name, the members and the indices on the way.
struct Place {
    name: String,
    members: Vec<String>,
    indices: Vec<MslExpression>,
}

struct Rewriter<'a> {
    holders: &'a Holders,
    /// The names declared in each open block.
    scopes: Vec<Scope>,
    /// Functions that only give back the address of what they are handed.
    address_of: &'a HashSet<String>,
    next_parameter: &'a mut usize,
    failure: Option<String>,
    /// Whether the two sides of an `if` are kept apart and picked between where they are used.
    chooses: bool,
    /// How many loops and switches are around, where statements don't run in the order written.
    repeats: usize,
    /// The flags that say which side of an `if` ran.
    flags: Vec<String>,
}

/// Turns what structs hold into arguments of their own.
///
/// A program whose structs hold nothing is left as it is.
pub(super) fn lift_held_resources(program: &mut MslProgram) {
    let holders = Holders::take_from(program);
    if holders.is_none() {
        return;
    }
    let address_of: HashSet<String> = program
        .functions
        .iter()
        .filter(|function| gives_back_address(function))
        .map(|function| function.name.clone())
        .collect();
    let mut next_parameter = 0;
    let mut rewrite = |function: &mut MslFunction, chooses: bool| {
        let mut rewriter = Rewriter {
            holders: &holders,
            scopes: vec![HashMap::new()],
            address_of: &address_of,
            next_parameter: &mut next_parameter,
            failure: None,
            chooses,
            repeats: 0,
            flags: Vec::new(),
        };
        rewriter.parameters(function);
        rewriter.statements(&mut function.body);
        let flags = rewriter.flags.into_iter().map(choices::flag_declaration);
        function.body.splice(0..0, flags);
        rewriter.failure
    };
    for function in &mut program.functions {
        let mut chosen = function.clone();
        if rewrite(&mut chosen, true).is_none() && !choices::is_left_in(&chosen.body) {
            *function = chosen;
            continue;
        }
        // What can't be picked between keeps the thing filled last, as written.
        if let Some(reason) = rewrite(function, false) {
            crate::log!("Metal shader source: function {}: {reason}", function.name);
        }
    }
}

/// Whether a function is only `return &its_parameter;`.
fn gives_back_address(function: &MslFunction) -> bool {
    let ([parameter], [MslStatement::Return(Some(returned))]) = (&function.parameters[..], &function.body[..]) else {
        return false;
    };
    matches!(addressed_by(returned), Some(MslExpression::Ident(name)) if *name == parameter.name)
}

/// The `x` of `&x`.
fn addressed_by(expression: &MslExpression) -> Option<&MslExpression> {
    match expression {
        MslExpression::Unary { operator, operand, .. } if operator == "&" => Some(operand),
        _ => None,
    }
}

/// Whether assigning to `target` writes where a held pointer points, as `*held = value` does.
fn goes_through_pointer(target: &MslExpression) -> bool {
    match target {
        MslExpression::Unary { operator, operand, .. } => operator == "*" && addressed_by(operand).is_none(),
        MslExpression::Index { receiver, .. } => goes_through_pointer(receiver),
        _ => false,
    }
}

/// `x` where `&x` stands, as `(&x)->member` and `*(&x)` name `x` itself.
fn through_address(expression: &mut MslExpression) {
    if let Some(inner) = addressed_by(expression) {
        *expression = inner.clone();
    }
}

/// `value[i][j]` for the indices `i` and `j`.
fn indexed(value: MslExpression, indices: Vec<MslExpression>) -> MslExpression {
    indices.into_iter().fold(value, |receiver, index| MslExpression::Index {
        receiver: Box::new(receiver),
        index: Box::new(index),
    })
}

impl Rewriter<'_> {
    fn variable(&mut self, name: &str) -> Option<&mut Variable> {
        self.scopes
            .iter_mut()
            .rev()
            .find_map(|scope| scope.get_mut(name))
            .and_then(Option::as_mut)
    }

    fn declare(&mut self, name: &str, variable: Option<Variable>) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), variable);
        }
    }

    /// A variable of this type with nothing filled in yet.
    fn new_variable(&self, declared: MslType) -> Option<Variable> {
        let held = self.holders.held_by(&declared)?;
        let held = held
            .into_iter()
            .map(|item| Slot {
                path: item.path,
                lengths: item.value_type.dimensions.len(),
                is_pointer: item.pointer.is_some(),
                value: None,
            })
            .collect();
        Some(Variable { declared, held })
    }

    fn parameters(&mut self, function: &mut MslFunction) {
        let mut parameters = Vec::with_capacity(function.parameters.len());
        for parameter in function.parameters.drain(..) {
            let found = self.holders.held_by(&parameter.parameter_type);
            let found = found.filter(|_| function.stage.is_none());
            let variable = self.new_variable(parameter.parameter_type.clone());
            let (Some(found), Some(mut variable)) = (found, variable) else {
                self.declare(&parameter.name, None);
                parameters.push(parameter);
                continue;
            };
            let name = parameter.name.clone();
            if !self.holders.is_empty_at(&variable.declared, &[]) {
                parameters.push(parameter);
            }
            for (item, slot) in found.into_iter().zip(&mut variable.held) {
                let own = format!("metal_held{}", self.next_parameter);
                *self.next_parameter += 1;
                let mut parameter_type = item.value_type;
                parameter_type.is_reference = item.pointer.is_none();
                parameters.push(MslParameter {
                    address_space: item.pointer.unwrap_or(AddressSpace::Thread),
                    parameter_type,
                    name: own.clone(),
                    attributes: Vec::new(),
                    is_const: item.pointer.is_none(),
                    default_value: None,
                });
                slot.value = Some(MslExpression::Ident(own));
            }
            self.declare(&name, Some(variable));
        }
        function.parameters = parameters;
    }

    fn block(&mut self, statements: &mut [MslStatement]) {
        self.scopes.push(HashMap::new());
        self.statements(statements);
        self.scopes.pop();
    }

    fn statements(&mut self, statements: &mut [MslStatement]) {
        for statement in statements {
            self.statement(statement);
        }
    }

    fn inner(&mut self, statement: &mut MslStatement) {
        self.scopes.push(HashMap::new());
        self.statement(statement);
        self.scopes.pop();
    }

    fn statement(&mut self, statement: &mut MslStatement) {
        match statement {
            MslStatement::Block(inner) => self.block(inner),
            MslStatement::VariableDeclaration {
                variable_type,
                declarations,
            } => {
                self.declarations(variable_type, declarations);
                if declarations.is_empty() {
                    *statement = MslStatement::Empty;
                }
            }
            MslStatement::Shared { declarations, .. } => {
                for variable in declarations {
                    self.declare(&variable.name, None);
                }
            }
            MslStatement::Expression(expression) => {
                if !self.whole_statement(expression) {
                    *statement = MslStatement::Empty;
                }
            }
            MslStatement::Return(Some(value)) => self.expression(value),
            MslStatement::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.expression(condition);
                self.branches(then_branch, else_branch);
            }
            MslStatement::While { condition, body } | MslStatement::DoWhile { body, condition } => {
                self.repeats += 1;
                self.expression(condition);
                self.inner(body);
                self.repeats -= 1;
            }
            MslStatement::For {
                initializer,
                condition,
                step,
                body,
            } => {
                self.scopes.push(HashMap::new());
                if let Some(first) = initializer {
                    self.statement(first);
                }
                self.repeats += 1;
                for expression in condition.iter_mut().chain(step.iter_mut()) {
                    self.expression(expression);
                }
                self.inner(body);
                self.repeats -= 1;
                self.scopes.pop();
            }
            MslStatement::Switch { expression, cases } => {
                self.expression(expression);
                self.repeats += 1;
                for (_, body) in cases {
                    self.block(body);
                }
                self.repeats -= 1;
            }
            MslStatement::Sampler(sampler) => {
                let name = sampler.name.clone();
                self.declare(&name, None);
            }
            MslStatement::Return(None)
            | MslStatement::Break
            | MslStatement::Continue
            | MslStatement::Discard
            | MslStatement::Empty => {}
        }
    }

    /// Both sides of an `if`, each starting with what was held before it.
    fn branches(&mut self, then_branch: &mut Box<MslStatement>, else_branch: &mut Option<Box<MslStatement>>) {
        let before = self.chooses.then(|| self.scopes.clone());
        self.inner(then_branch);
        let after_then = before.map(|before| std::mem::replace(&mut self.scopes, before));
        if let Some(branch) = else_branch {
            self.inner(branch);
        }
        let Some(after_then) = after_then else {
            return;
        };
        let flag = format!("metal_pick{}", self.next_parameter);
        if choices::join(&mut self.scopes, after_then, &flag, &mut self.failure) {
            *self.next_parameter += 1;
            choices::mark_side(then_branch, &flag, true);
            let other = else_branch.get_or_insert_with(|| Box::new(MslStatement::Empty));
            choices::mark_side(other, &flag, false);
            self.flags.push(flag);
        }
    }

    /// Declares variables; those whose struct keeps no member of its own are taken out.
    fn declarations(&mut self, variable_type: &MslType, declarations: &mut Vec<MslVariable>) {
        declarations.retain_mut(|declaration| {
            let mut declared = variable_type.clone();
            declared.dimensions.splice(0..0, declaration.dimensions.iter().cloned());
            let points = declared.is_pointer || declared.is_reference || declaration.is_reference;
            let variable = self.new_variable(declared.clone()).filter(|_| !points);
            let Some(variable) = variable else {
                if let Some(value) = &mut declaration.initializer {
                    self.expression(value);
                }
                self.declare(&declaration.name, None);
                return true;
            };
            let initializer = declaration.initializer.take();
            self.declare(&declaration.name, Some(variable));
            let whole = Place {
                name: declaration.name.clone(),
                members: Vec::new(),
                indices: Vec::new(),
            };
            declaration.initializer = initializer.and_then(|value| self.fill(&whole, &declared, value));
            !self.holders.is_empty_at(&declared, &[])
        });
    }

    /// Notes what a struct at `place` is filled with, and gives what is left for its other members.
    fn fill(&mut self, place: &Place, declared: &MslType, value: MslExpression) -> Option<MslExpression> {
        let MslExpression::InitializerList(items) = value else {
            if let Some(source) = self.place(&value) {
                self.copy(place, &source);
            } else {
                self.failure = Some("a struct of textures or pointers is set from something else".to_string());
            }
            let mut value = value;
            self.expression(&mut value);
            return (!self.holders.is_empty_at(declared, &[])).then_some(value);
        };
        let members = self.holders.members(declared);
        let mut kept = Vec::new();
        for (position, mut item) in items.into_iter().enumerate() {
            let named = match item {
                MslExpression::NamedInitializer { field, value } => {
                    item = *value;
                    members.iter().find(|(name, ..)| *name == field)
                }
                _ => members.get(position),
            };
            let Some((name, field_type, kind, stays)) = named else {
                continue;
            };
            let mut below = place.members.clone();
            below.push(name.clone());
            let inner = Place {
                name: place.name.clone(),
                members: below,
                indices: place.indices.clone(),
            };
            let left = match kind {
                Member::Resource | Member::Pointer => {
                    let value = self.addressed(item, matches!(kind, Member::Pointer));
                    self.set(&inner, value);
                    None
                }
                Member::Holder => self.fill(&inner, field_type, item),
                Member::Plain => {
                    self.expression(&mut item);
                    Some(item)
                }
            };
            if let (true, Some(left)) = (*stays, left) {
                kept.push(MslExpression::NamedInitializer {
                    field: name.clone(),
                    value: Box::new(left),
                });
            }
        }
        (!kept.is_empty()).then_some(MslExpression::InitializerList(kept))
    }

    /// Fills everything under `target` with what is under `source`.
    fn copy(&mut self, target: &Place, source: &Place) {
        let Some(variable) = self.variable(&target.name) else {
            return;
        };
        let below: Vec<Vec<String>> = variable
            .held
            .iter()
            .filter(|slot| slot.path.starts_with(&target.members))
            .map(|slot| slot.path.clone())
            .collect();
        for path in below {
            if let Some(value) = self.value_under(source, &path[target.members.len()..]) {
                let one = Place {
                    name: target.name.clone(),
                    members: path,
                    indices: target.indices.clone(),
                };
                self.set(&one, value);
            }
        }
    }

    /// The held thing found at `path` under a place.
    fn value_under(&mut self, place: &Place, path: &[String]) -> Option<MslExpression> {
        let mut members = place.members.clone();
        members.extend(path.iter().cloned());
        let variable = self.variable(&place.name)?;
        let value = variable.held.iter().find(|slot| slot.path == members)?.value.clone()?;
        Some(indexed(value, place.indices.clone()))
    }

    /// Follows an expression to the holding variable it starts at.
    fn place(&mut self, expression: &MslExpression) -> Option<Place> {
        match expression {
            MslExpression::Ident(name) => self.variable(name).is_some().then(|| Place {
                name: name.clone(),
                members: Vec::new(),
                indices: Vec::new(),
            }),
            MslExpression::Member { receiver, field } => {
                let mut place = self.place(receiver)?;
                place.members.push(field.clone());
                Some(place)
            }
            MslExpression::Index { receiver, index } => {
                let mut place = self.place(receiver)?;
                place.indices.push((**index).clone());
                Some(place)
            }
            MslExpression::Unary { operator, operand, .. } if operator == "*" || operator == "&" => self.place(operand),
            _ => None,
        }
    }

    /// Whether a place is exactly one held thing, and whether it is a struct that holds some.
    fn kind_of(&mut self, place: &Place) -> (bool, bool) {
        let Some(variable) = self.variable(&place.name) else {
            return (false, false);
        };
        let one = variable.held.iter().find(|slot| slot.path == place.members);
        let is_one = one.is_some_and(|slot| slot.lengths == place.indices.len());
        let is_above = |slot: &Slot| slot.path.starts_with(&place.members) && slot.path != place.members;
        // Fewer indices than there are arrays on the way name several of them; more index into one.
        let is_several = one.is_some_and(|slot| place.indices.len() < slot.lengths);
        let is_holder = variable.held.iter().any(is_above) || is_several;
        (is_one, is_holder)
    }

    /// Rewrites one statement's expression; false when nothing of it is left for the shader.
    fn whole_statement(&mut self, expression: &mut MslExpression) -> bool {
        // `(void)globals;` only says that a variable is used.
        if let MslExpression::Cast {
            target_type,
            expression: inner,
        } = expression
        {
            let is_holder = self.place(inner).is_some_and(|place| self.kind_of(&place).1);
            if target_type.name == "void" && is_holder {
                return false;
            }
        }
        let MslExpression::Binary { operator, left, right } = expression else {
            self.expression(expression);
            return true;
        };
        let target = (operator == "=").then(|| self.place(left)).flatten();
        let Some(target) = target else {
            self.expression(expression);
            return true;
        };
        let (is_one, is_holder) = self.kind_of(&target);
        // `*holder.output = value` stores where the pointer points; only naming the member refills it.
        if is_one && !goes_through_pointer(left) {
            let is_pointer = self.variable(&target.name).is_some_and(|variable| {
                let slot = variable.held.iter().find(|slot| slot.path == target.members);
                slot.is_some_and(|slot| slot.is_pointer)
            });
            let value = self.addressed((**right).clone(), is_pointer);
            self.set(&target, value);
            return false;
        }
        if is_holder {
            let Some(source) = self.place(right) else {
                self.failure = Some("a struct of textures or pointers is set from something else".to_string());
                return true;
            };
            self.copy(&target, &source);
            let declared = self.variable(&target.name).map(|variable| variable.declared.clone());
            if declared.is_some_and(|declared| self.holders.is_empty_at(&declared, &target.members)) {
                return false;
            }
        }
        self.expression(left);
        self.expression(right);
        true
    }

    /// What `&t`, `address_of(t)` or another held thing stands for.
    ///
    /// A texture or sampler is named itself; a pointer keeps its `&`, which the use takes off again.
    fn addressed(&mut self, value: MslExpression, is_pointer: bool) -> MslExpression {
        let value = match value {
            MslExpression::Call {
                callee, mut arguments, ..
            } if arguments.len() == 1 && self.address_of.contains(&callee) => MslExpression::Unary {
                operator: "&".to_string(),
                operand: Box::new(arguments.remove(0)),
                is_postfix: false,
            },
            other => other,
        };
        let mut value = match addressed_by(&value) {
            Some(inner) if !is_pointer => inner.clone(),
            _ => value,
        };
        self.expression(&mut value);
        value
    }

    /// Keeps what one held thing was filled with.
    ///
    /// Element by element, `x.list[2].texture = &textures[2]` says that the list stands for `textures`.
    fn set(&mut self, target: &Place, mut value: MslExpression) {
        for index in target.indices.iter().rev() {
            match value {
                MslExpression::Index { receiver, index: given } if matches!((index, &*given), (MslExpression::IntLiteral(wanted), MslExpression::IntLiteral(found)) if wanted == found) =>
                {
                    value = *receiver;
                }
                _ => {
                    self.failure = Some("an array of texture pointers does not follow one array".to_string());
                    return;
                }
            }
        }
        let Some(variable) = self.variable(&target.name) else {
            return;
        };
        let Some(slot) = variable.held.iter_mut().find(|slot| slot.path == target.members) else {
            return;
        };
        let changed = slot
            .value
            .as_ref()
            .is_some_and(|before| format!("{before:?}") != format!("{value:?}"));
        slot.value = Some(value);
        if changed && (!self.chooses || self.repeats > 0) {
            self.failure = Some("a held pointer or texture that changes is not supported".to_string());
        }
    }

    fn expression(&mut self, expression: &mut MslExpression) {
        // `*held` is the held thing with a `*`, which the last arm here takes care of.
        let is_unary = matches!(expression, MslExpression::Unary { .. });
        if let Some(mut place) = self.place(expression).filter(|_| !is_unary) {
            if self.kind_of(&place).0 {
                for index in &mut place.indices {
                    self.expression(index);
                }
                match self.value_under(&place, &[]) {
                    Some(value) => *expression = value,
                    None => self.failure = Some("a held pointer or texture is used before it is set".to_string()),
                }
                return;
            }
        }
        match expression {
            MslExpression::Unary { operator, operand, .. } => {
                self.expression(operand);
                if let (true, Some(inner)) = (operator == "*", addressed_by(operand)) {
                    *expression = inner.clone();
                }
            }
            MslExpression::Binary { left, right, .. } => {
                self.expression(left);
                self.expression(right);
            }
            MslExpression::Ternary {
                condition,
                then_expression,
                else_expression,
            } => {
                self.expression(condition);
                self.expression(then_expression);
                self.expression(else_expression);
            }
            MslExpression::Call { arguments, .. } => self.arguments(arguments),
            MslExpression::MethodCall {
                receiver, arguments, ..
            } => {
                self.expression(receiver);
                through_address(receiver);
                self.arguments(arguments);
            }
            MslExpression::Member { receiver, .. } => {
                self.expression(receiver);
                through_address(receiver);
            }
            MslExpression::Index { receiver, index } => {
                self.expression(receiver);
                self.expression(index);
            }
            MslExpression::Cast { expression, .. } | MslExpression::Bitcast { expression, .. } => {
                self.expression(expression);
            }
            MslExpression::InitializerList(items) => {
                for item in items {
                    self.expression(item);
                }
            }
            MslExpression::NamedInitializer { value, .. } => self.expression(value),
            MslExpression::IntLiteral(_)
            | MslExpression::FloatLiteral(_)
            | MslExpression::BoolLiteral(_)
            | MslExpression::Ident(_) => {}
        }
        choices::move_out_of_call(expression);
    }

    /// Rewrites a call's arguments; a holding struct is handed over with each thing it holds.
    fn arguments(&mut self, arguments: &mut Vec<MslExpression>) {
        let mut made = Vec::with_capacity(arguments.len());
        for mut argument in arguments.drain(..) {
            let place = self.place(&argument);
            let Some(place) = place.filter(|place| self.kind_of(place).1) else {
                self.expression(&mut argument);
                made.push(argument);
                continue;
            };
            let Some(variable) = self.variable(&place.name) else {
                continue;
            };
            let declared = variable.declared.clone();
            let below: Vec<Vec<String>> = variable
                .held
                .iter()
                .filter(|slot| slot.path.starts_with(&place.members))
                .map(|slot| slot.path[place.members.len()..].to_vec())
                .collect();
            if !self.holders.is_empty_at(&declared, &place.members) {
                made.push(argument);
            }
            for path in below {
                match self.value_under(&place, &path) {
                    Some(value) => made.push(value),
                    None => self.failure = Some("a held pointer or texture is used before it is set".to_string()),
                }
            }
        }
        *arguments = made;
    }
}
