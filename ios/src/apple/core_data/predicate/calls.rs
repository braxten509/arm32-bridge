//! Function calls, subqueries, and keys of a variable in predicate format strings.
//!
//! Used by `super::format`'s parser. Uses `super::functions` for the names Apple knows
//! and `super::lookups` for the calls with a grammar of their own.
//!
//! Main parts, in order: `Parser::key_of` for `$thing.name`, `Parser::call` for `sum(…)` and
//! `SUBQUERY(…)`, and `Parser::arguments`.

use super::format::Parser;
use super::functions::{for_list, known_function, sign_of, KEY_PATH_FUNCTION};
use super::{make_expression, Expression};
use crate::apple_objects::runtime::Id;

impl Parser<'_> {
    /// `left`, or what `.a.b` right after it finds in it.
    pub(super) fn key_of(&mut self, left: Id) -> Id {
        if self.peek() != Some('.') {
            return left;
        }
        let start = self.index + 1;
        let is_part = |next: &char| next.is_alphanumeric() || matches!(next, '_' | '.' | '@');
        let path: String = self.characters[start..]
            .iter()
            .take_while(|next| is_part(next))
            .collect();
        if path.is_empty() {
            return left;
        }
        self.index = start + path.chars().count();
        make_expression(Expression::Function {
            name: KEY_PATH_FUNCTION,
            arguments: vec![left, make_expression(Expression::KeyPathPart(path))],
        })
    }

    /// The call of `name`, whose `(` comes next.
    pub(super) fn call(&mut self, name: &str) -> Result<Id, String> {
        if name.eq_ignore_ascii_case("SUBQUERY") {
            return self.subquery();
        }
        match name.to_ascii_uppercase().as_str() {
            "CAST" => return self.conversion(),
            "TERNARY" => return self.choice(),
            "FUNCTION" => return self.method_call(),
            "FETCH" => return self.search(),
            _ => {}
        }
        let start = self.index;
        self.index += 1;
        let arguments = self.arguments()?;
        if let (Some(symbol), &[left, right]) = (sign_of(name), &arguments[..]) {
            return Ok(make_expression(Expression::Arithmetic { symbol, left, right }));
        }
        let Some(known) = known_function(name) else {
            self.index = start;
            return self.fail("function name expected");
        };
        // `max(1, 2)` means the largest of the list.
        let arguments = if for_list(known) && arguments.len() != 1 {
            vec![make_expression(Expression::Aggregate(arguments))]
        } else {
            arguments
        };
        if arguments.len() != known.matches(':').count() {
            return self.fail("another number of arguments expected");
        }
        Ok(make_expression(Expression::Function { name: known, arguments }))
    }

    /// What stands between the brackets of a call, up to and with the closing one.
    pub(super) fn arguments(&mut self) -> Result<Vec<Id>, String> {
        let mut list = Vec::new();
        if self.symbol(")") {
            return Ok(list);
        }
        loop {
            list.push(self.expression()?);
            if self.symbol(")") {
                return Ok(list);
            }
            if !self.symbol(",") {
                return self.fail("',' or ')' expected");
            }
        }
    }

    /// `(list, $name, predicate)`: the members of the list that pass.
    fn subquery(&mut self) -> Result<Id, String> {
        self.index += 1;
        let collection = self.expression()?;
        if !(self.symbol(",") && self.symbol("$")) {
            return self.fail("', $name' expected");
        }
        let variable = self.word_at(self.index);
        self.index += variable.chars().count();
        if !self.symbol(",") {
            return self.fail("',' expected");
        }
        let predicate = self.predicate()?;
        if !self.symbol(")") {
            return self.fail("')' expected");
        }
        let made = make_expression(Expression::Subquery {
            collection,
            variable,
            predicate,
        });
        Ok(made)
    }
}
