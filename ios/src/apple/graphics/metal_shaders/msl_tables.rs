//! Calls through a function table, which become a choice among the linked functions by number.
//!
//! Used by `msl_textures::method`, which the parser hands `table[place](...)` as a method. Uses
//! `msl_helpers` (each function is translated as any helper), `msl_scope` and `linking`.
//!
//! Main parts, in order: `CALL` and `table_call`.

use super::function_number;
use super::msl_scope::{Term, Translator};
use super::msl_types::MslExpression;

/// The method name the parser gives a call through a table.
pub(super) const CALL: &str = "()";

impl Translator<'_> {
    /// `table[place](arguments)`: every visible function that takes these, picked by the table's number.
    pub(crate) fn table_call(&mut self, receiver: Term, arguments: &[MslExpression]) -> Result<Term, String> {
        let (number, _) = self.read(receiver)?;
        let program = self.program;
        let fits = |name: &&String| {
            program
                .functions
                .iter()
                .any(|function| function.name == **name && function.parameters.len() == arguments.len())
        };
        let candidates: Vec<&String> = program.visible.iter().filter(fits).collect();
        let mut chosen = Vec::new();
        let mut first_failure = None;
        for name in candidates {
            let mark = self.pending.len();
            match self.helper_call(name, &[], arguments) {
                Ok(term) => chosen.push((function_number(name), term, self.pending.split_off(mark))),
                Err(reason) => {
                    self.pending.truncate(mark);
                    first_failure.get_or_insert(reason);
                }
            }
        }
        if chosen.is_empty() {
            let reason = first_failure.unwrap_or_else(|| "no function fits the table".to_string());
            return Err(format!("a call through a function table: {reason}"));
        }
        let mut statements = Vec::new();
        let mut values: Vec<(u32, String)> = Vec::new();
        let mut result_shape = None;
        for (entry, term, pending) in chosen {
            match term {
                Term::Nothing(call) => {
                    statements.push(format!("if (({number}) == {entry}u) {{"));
                    statements.extend(pending);
                    if !call.is_empty() {
                        statements.push(format!("{call};"));
                    }
                    statements.push("}".to_string());
                }
                term => {
                    self.pending.extend(pending);
                    let (text, shape) = self.read(term)?;
                    if result_shape.get_or_insert_with(|| shape.clone()) == &shape {
                        values.push((entry, text));
                    }
                }
            }
        }
        let Some(shape) = result_shape else {
            self.pending.extend(statements);
            return Ok(Term::Nothing(String::new()));
        };
        // An empty place gives zero, as reading nothing would.
        let text = values.into_iter().rev().fold(shape.zero(), |rest, (entry, value)| {
            format!("((({number}) == {entry}u) ? ({value}) : ({rest}))")
        });
        Ok(Term::value(text, shape))
    }
}
