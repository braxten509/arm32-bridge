//! List lookups, conversions, choices, plain method calls and variable setting in predicate formats.
//!
//! Used by `super::format`'s parser and by `super::functions` when it works an expression out. Uses
//! `super::evaluate` for values and predicates and `crate::apple::core_data::{collections, string}`.
//!
//! Main parts, in order: `Parser` parts for `list[FIRST]`, `CAST(…)`, `TERNARY(…)`, `FUNCTION(…)`,
//! `FETCH(…)` and `$name := value`, then `item_of`, `converted` and `call_method` that work them out.

use super::evaluate::members;
use super::format::Parser;
use super::functions::{CONVERSION_FUNCTION, ITEM_FUNCTION};
use super::{expression_of, make_expression, Expression};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// The words that may stand between the brackets of a lookup.
const PLACES: [&str; 3] = ["FIRST", "LAST", "SIZE"];
/// `NSNotFound`, the count of a search that went wrong.
const NOT_FOUND: usize = isize::MAX as usize;

impl Parser<'_> {
    /// `left` with every `[…]` and `.key` that comes right after it.
    pub(super) fn suffixes(&mut self, mut left: Id) -> Result<Id, String> {
        loop {
            if self.symbol("[") {
                left = self.lookup(left)?;
            } else if self.peek() == Some('.') {
                let longer = self.key_of(left);
                if longer == left {
                    return Ok(left);
                }
                left = longer;
            } else {
                return Ok(left);
            }
        }
    }

    /// The rest of `list[…]`, after its opening bracket.
    fn lookup(&mut self, list: Id) -> Result<Id, String> {
        let start = self.index;
        let place = PLACES.iter().find(|place| self.keyword(place));
        let index = match place {
            Some(place) if self.symbol("]") => make_expression(Expression::Place(place)),
            _ => {
                self.index = start;
                let index = self.expression()?;
                if !self.symbol("]") {
                    return self.fail("']' expected");
                }
                index
            }
        };
        Ok(make_expression(Expression::Function {
            name: ITEM_FUNCTION,
            arguments: vec![list, index],
        }))
    }

    /// `CAST(value, 'NSDate')`; a value that never changes is converted right away.
    pub(super) fn conversion(&mut self) -> Result<Id, String> {
        self.index += 1;
        let arguments = self.arguments()?;
        let &[value, kind] = &arguments[..] else {
            return self.fail("two arguments expected");
        };
        if let (Some(Expression::Constant(value)), Some(Expression::Constant(kind))) =
            (expression_of(value), expression_of(kind))
        {
            if string::get(*kind) != "Class" {
                return Ok(make_expression(Expression::Constant(converted(*value, *kind))));
            }
        }
        Ok(make_expression(Expression::Function {
            name: CONVERSION_FUNCTION,
            arguments,
        }))
    }

    /// `TERNARY(predicate, value, other value)`.
    pub(super) fn choice(&mut self) -> Result<Id, String> {
        self.index += 1;
        let predicate = self.predicate()?;
        if !self.symbol(",") {
            return self.fail("',' expected");
        }
        match self.arguments()?[..] {
            [when_true, when_false] => Ok(make_expression(Expression::Choice {
                predicate,
                when_true,
                when_false,
            })),
            _ => self.fail("two values expected"),
        }
    }

    /// `FUNCTION(target, 'method:', …)`.
    pub(super) fn method_call(&mut self) -> Result<Id, String> {
        self.index += 1;
        let arguments = self.arguments()?;
        let method = arguments.get(1).and_then(|&method| match expression_of(method) {
            Some(Expression::Constant(name)) if string::is_string(*name) => Some(string::get(*name)),
            _ => None,
        });
        match method {
            Some(method) => Ok(make_expression(Expression::Call {
                target: arguments[0],
                method,
                arguments: arguments[2..].to_vec(),
            })),
            None => self.fail("the name of a method expected"),
        }
    }

    /// `FETCH(request, context, whether only to count)`.
    pub(super) fn search(&mut self) -> Result<Id, String> {
        self.index += 1;
        let arguments = self.arguments()?;
        let &[request, context, count_only] = &arguments[..] else {
            return self.fail("three values expected");
        };
        let count_only = match expression_of(count_only) {
            Some(Expression::Constant(value)) if collections::is_number(*value) => {
                collections::number_as_i64(*value) != 0
            }
            _ => return self.fail("YES or NO expected"),
        };
        Ok(make_expression(Expression::Fetch {
            request,
            context,
            count_only,
        }))
    }

    /// The variable called `name`, or its setting when `:=` comes next.
    pub(super) fn variable(&mut self, name: String) -> Result<Id, String> {
        if !self.symbol(":=") {
            return Ok(make_expression(Expression::Variable(name)));
        }
        let value = self.expression()?;
        Ok(make_expression(Expression::Setting { name, value }))
    }
}

/// What `list[index]` finds, where `place` is `FIRST`, `LAST` or `SIZE`, or else `index` counts or is a key.
pub(super) fn item_of(list: Id, place: Option<&str>, index: Id) -> Id {
    if list == 0 {
        return 0;
    }
    if collections::is_dictionary(list) && place != Some("SIZE") {
        let key = place.map_or(index, string::hand_out);
        return runtime::send(list, "objectForKey:", &[key]);
    }
    let Some(all) = members(list) else {
        let index = place.map_or_else(|| string::describe(index), String::from);
        let reason = format!(
            "The object {} is NOT a collection.  Cannot retrieve item at index: {index}",
            string::describe(list)
        );
        collections::raise_named("NSInternalInconsistencyException", reason);
        return 0;
    };
    match place {
        Some("FIRST") => all.first().copied().unwrap_or(0),
        Some("LAST") => all.last().copied().unwrap_or(0),
        Some(_) => counted::autorelease(collections::number_int(all.len() as i64)),
        None if collections::is_number(index) => {
            let place = collections::number_as_i64(index) as usize;
            runtime::send(list, "objectAtIndex:", &[place])
        }
        None => 0,
    }
}

/// `value` as an object of the class called `kind`.
pub(super) fn converted(value: Id, kind: Id) -> Id {
    if value == 0 {
        return 0;
    }
    let kind = string::get(kind);
    let is_date = runtime::is_kind_of(value, runtime::class_named("NSDate"));
    let number = |text: Id| string::get(text).trim().parse::<f64>().ok();
    let made = match kind.as_str() {
        "NSString" if collections::is_number(value) => runtime::send(value, "stringValue", &[]),
        "NSString" => runtime::send(value, "description", &[]),
        "NSNumber" if is_date => counted::autorelease(collections::number_float(extras::date_value(value))),
        "NSNumber" if string::is_string(value) => number(value).map_or(0, |number| match number {
            whole if whole.fract() == 0.0 && whole.abs() < 9.0e15 => {
                counted::autorelease(collections::number_int(whole as i64))
            }
            part => counted::autorelease(collections::number_float(part)),
        }),
        "NSDecimalNumber" if collections::is_number(value) || string::is_string(value) => {
            let text = runtime::send(value, "description", &[]);
            let class = runtime::class_named("NSDecimalNumber");
            runtime::send(class, "decimalNumberWithString:", &[text])
        }
        "NSDate" if collections::is_number(value) => {
            counted::autorelease(extras::date(collections::number_as_f64(value)))
        }
        "Class" if string::is_string(value) => runtime::class_named(&string::get(value)),
        _ => 0,
    };
    if made != 0 {
        return made;
    }
    if runtime::is_kind_of(value, runtime::class_named(&kind)) {
        return value;
    }
    let reason = format!(
        "Don't know how to cast ({}) into type \"{kind}\"",
        string::describe(value)
    );
    collections::raise_named("NSInvalidArgumentException", reason);
    0
}

/// What `request` finds in `context`, or how many when `count_only`; nil when the search can't be done.
pub(super) fn found(request: Id, context: Id, count_only: bool) -> Id {
    if request == 0 || context == 0 {
        return 0;
    }
    if !count_only {
        return runtime::send(context, "executeFetchRequest:error:", &[request, 0]);
    }
    match runtime::send(context, "countForFetchRequest:error:", &[request, 0]) {
        NOT_FOUND => 0,
        count => collections::number_int(count as i64),
    }
}

/// What the method answers. One without arguments may also answer with a plain number.
pub(super) fn call_method(target: Id, method: &str, values: &[Id]) -> Id {
    if values.is_empty() && runtime::responds(target, method) {
        return runtime::send(target, "valueForKey:", &[string::hand_out(method)]);
    }
    runtime::send(target, method, values)
}
