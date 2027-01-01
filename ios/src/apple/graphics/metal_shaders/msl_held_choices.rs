//! What variables hold, and textures and samplers that an `if` fills differently on each side.
//!
//! GLSL cannot keep a texture in a variable, so a flag keeps which side of the `if` ran. Until a
//! use is reached, the held thing stands as a made-up call naming the flag and both things; a call
//! that is handed one becomes a choice between two calls. Used by `msl_held_uses.rs`. Uses
//! `msl_types`.
//!
//! Main parts, in order: what a variable holds, joining the two sides, the made-up call, the flag's
//! statements, moving a choice out of a call, and finding one that could not be moved.

use std::collections::HashMap;

use super::msl_types::{MslExpression, MslStatement, MslType, MslVariable};

/// The made-up call that stands for a thing an `if` picks: `(flag, when_taken, when_not)`.
const CHOICE: &str = "metal_choice";

/// One thing a variable holds.
#[derive(Clone)]
pub(super) struct Slot {
    /// The members that lead to it.
    pub(super) path: Vec<String>,
    /// How many arrays lie on the way.
    pub(super) lengths: usize,
    pub(super) is_pointer: bool,
    /// What it was filled with, once it is.
    pub(super) value: Option<MslExpression>,
}

/// A variable whose struct holds something.
#[derive(Clone)]
pub(super) struct Variable {
    pub(super) declared: MslType,
    pub(super) held: Vec<Slot>,
}

/// The names declared in one block; `None` for a variable that holds nothing.
pub(super) type Scope = HashMap<String, Option<Variable>>;

/// Joins into `scopes`, as the other side of an `if` left them, what its first side filled in.
///
/// True when the sides differ, so that `flag` has to tell them apart. A pointer can't be picked
/// between, which is a `failure`.
pub(super) fn join(scopes: &mut [Scope], after_then: Vec<Scope>, flag: &str, failure: &mut Option<String>) -> bool {
    let mut differs = false;
    for (scope, then_scope) in scopes.iter_mut().zip(after_then) {
        for (name, then_variable) in then_scope {
            let (Some(Some(variable)), Some(then_variable)) = (scope.get_mut(&name), then_variable) else {
                continue;
            };
            for (slot, then_slot) in variable.held.iter_mut().zip(then_variable.held) {
                let Some(when_taken) = then_slot.value else {
                    continue;
                };
                match &slot.value {
                    None => slot.value = Some(when_taken),
                    Some(other) if format!("{other:?}") == format!("{when_taken:?}") => {}
                    Some(_) if slot.is_pointer => {
                        *failure = Some("a held pointer that changes is not supported".to_string());
                    }
                    Some(other) => {
                        slot.value = Some(either(flag, when_taken, other.clone()));
                        differs = true;
                    }
                }
            }
        }
    }
    differs
}

/// The held thing that is `when_taken` if `flag` is set and `when_not` if it is not.
fn either(flag: &str, when_taken: MslExpression, when_not: MslExpression) -> MslExpression {
    MslExpression::Call {
        callee: CHOICE.to_string(),
        template_arguments: Vec::new(),
        arguments: vec![MslExpression::Ident(flag.to_string()), when_taken, when_not],
    }
}

/// `bool flag = false;`
pub(super) fn flag_declaration(flag: String) -> MslStatement {
    MslStatement::VariableDeclaration {
        variable_type: MslType::plain("bool"),
        declarations: vec![MslVariable {
            name: flag,
            dimensions: Vec::new(),
            is_reference: false,
            initializer: Some(MslExpression::BoolLiteral(false)),
        }],
    }
}

/// Makes one side of an `if` say first which side it is.
pub(super) fn mark_side(branch: &mut MslStatement, flag: &str, taken: bool) {
    let mark = MslStatement::Expression(MslExpression::Binary {
        operator: "=".to_string(),
        left: Box::new(MslExpression::Ident(flag.to_string())),
        right: Box::new(MslExpression::BoolLiteral(taken)),
    });
    let rest = std::mem::replace(branch, MslStatement::Empty);
    *branch = MslStatement::Block(vec![mark, rest]);
}

/// Turns a call that is handed a picked thing into `flag ? call(one) : call(other)`.
///
/// Each side of that choice runs only when its flag says so, so what else the call does happens once.
pub(super) fn move_out_of_call(expression: &mut MslExpression) {
    let is_call = match expression {
        MslExpression::Call { callee, .. } => callee != CHOICE,
        MslExpression::MethodCall { .. } => true,
        _ => false,
    };
    if !is_call {
        return;
    }
    let Some(flag) = first_flag(expression) else {
        return;
    };
    let (mut when_taken, mut when_not) = (expression.clone(), expression.clone());
    take_side(&mut when_taken, &flag, true);
    take_side(&mut when_not, &flag, false);
    // Things another `if` picked are still to be moved.
    move_out_of_call(&mut when_taken);
    move_out_of_call(&mut when_not);
    *expression = MslExpression::Ternary {
        condition: Box::new(MslExpression::Ident(flag)),
        then_expression: Box::new(when_taken),
        else_expression: Box::new(when_not),
    };
}

/// Whether a picked thing is left somewhere it could not be moved out of, as in a local reference.
pub(super) fn is_left_in(body: &[MslStatement]) -> bool {
    format!("{body:?}").contains(&format!("{CHOICE:?}"))
}

/// The flag of a made-up call.
fn flag_of(expression: &MslExpression) -> Option<&str> {
    match expression {
        MslExpression::Call { callee, arguments, .. } if callee == CHOICE => match arguments.first() {
            Some(MslExpression::Ident(flag)) => Some(flag),
            _ => None,
        },
        _ => None,
    }
}

fn first_flag(expression: &mut MslExpression) -> Option<String> {
    match flag_of(expression) {
        Some(flag) => Some(flag.to_string()),
        None => parts(expression).into_iter().find_map(first_flag),
    }
}

/// Puts one side in place of everything `flag` picks.
fn take_side(expression: &mut MslExpression, flag: &str, taken: bool) {
    while flag_of(expression) == Some(flag) {
        if let MslExpression::Call { arguments, .. } = expression {
            let side = if taken { 1 } else { 2 };
            *expression = arguments.swap_remove(side);
        }
    }
    for part in parts(expression) {
        take_side(part, flag, taken);
    }
}

/// The expressions an expression is made of.
fn parts(expression: &mut MslExpression) -> Vec<&mut MslExpression> {
    match expression {
        MslExpression::Unary { operand, .. } => vec![operand],
        MslExpression::Binary { left, right, .. } => vec![left, right],
        MslExpression::Ternary {
            condition,
            then_expression,
            else_expression,
        } => vec![condition, then_expression, else_expression],
        MslExpression::Call { arguments, .. } => arguments.iter_mut().collect(),
        MslExpression::MethodCall {
            receiver, arguments, ..
        } => std::iter::once(&mut **receiver).chain(arguments).collect(),
        MslExpression::Member { receiver, .. } => vec![receiver],
        MslExpression::Index { receiver, index } => vec![receiver, index],
        MslExpression::Cast { expression, .. } | MslExpression::Bitcast { expression, .. } => vec![expression],
        MslExpression::InitializerList(items) => items.iter_mut().collect(),
        MslExpression::NamedInitializer { value, .. } => vec![value],
        MslExpression::IntLiteral(_)
        | MslExpression::FloatLiteral(_)
        | MslExpression::BoolLiteral(_)
        | MslExpression::Ident(_) => Vec::new(),
    }
}
