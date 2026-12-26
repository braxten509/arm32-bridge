//! Recursive-descent parser and Objective-C constructors for Apple's predicate format language.
//!
//! Used by `super::mod` (which re-exports `from_format`) and registered by `super::register`.
//! Uses `super::{...}` AST constructors, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::{libc, mach}`.
//!
//! Main parts, in order: variadic `+predicateWithFormat:` trampoline, `FormatArguments` and
//! `Parser` types, public `from_format`, `register`, and Objective-C format factory methods.

use super::{
    make_expression, make_predicate, Expression, Predicate, ALL, AND, ANY, BEGINS_WITH, BETWEEN, CASE_INSENSITIVE,
    CONTAINS, DIACRITIC_INSENSITIVE, DIRECT, ENDS_WITH, EQUAL, GREATER, GREATER_OR_EQUAL, IN, LESS, LESS_OR_EQUAL,
    LIKE, LOCALE_SENSITIVE, MATCHES, NORMALIZED, NOT, NOT_EQUAL, OR,
};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::class_methods;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, BlockHeader};

crate::apple_system::libc::variadic!(ios_predicate_with_format, 3, ios_predicate_with_format_impl);

/// Source of sequential `%@`, `%K`, `%d`, and `%f` substitution arguments while parsing.
pub(super) enum FormatArguments<'a> {
    Slots(*const u64),
    List(&'a [Id]),
}

pub(super) struct Parser<'a> {
    pub(super) characters: Vec<char>,
    pub(super) index: usize,
    arguments: FormatArguments<'a>,
    next_argument: usize,
}

impl Parser<'_> {
    fn next_word(&mut self) -> u64 {
        let index = self.next_argument;
        self.next_argument += 1;
        match &self.arguments {
            FormatArguments::Slots(slots) if !slots.is_null() => unsafe { *slots.add(index) },
            FormatArguments::List(list) => list.get(index).copied().unwrap_or(0) as u64,
            _ => 0,
        }
    }

    /// Reads a numeric argument: array callers pass `NSNumber` objects, variadic callers pass scalars.
    fn number_argument(&mut self, word: u64, make: impl FnOnce(u64) -> Id) -> Id {
        match self.arguments {
            FormatArguments::List(_) => word as Id,
            FormatArguments::Slots(_) => make(word),
        }
    }

    fn skip_space(&mut self) {
        while self
            .characters
            .get(self.index)
            .is_some_and(|character| character.is_whitespace())
        {
            self.index += 1;
        }
    }

    pub(super) fn peek(&self) -> Option<char> {
        self.characters.get(self.index).copied()
    }

    pub(super) fn fail<Value>(&self, what: &str) -> Result<Value, String> {
        let text: String = self.characters.iter().collect();
        Err(format!("{what} at {} in \"{text}\"", self.index))
    }

    /// Reads an identifier word at `offset` without advancing the parser cursor.
    pub(super) fn word_at(&self, offset: usize) -> String {
        self.characters[offset.min(self.characters.len())..]
            .iter()
            .take_while(|character| character.is_alphanumeric() || **character == '_')
            .collect()
    }

    /// Consumes `word` case-insensitively if it appears as the next whole word.
    pub(super) fn keyword(&mut self, word: &str) -> bool {
        self.skip_space();
        let found = self.word_at(self.index);
        if found.eq_ignore_ascii_case(word) {
            self.index += found.chars().count();
            true
        } else {
            false
        }
    }

    pub(super) fn symbol(&mut self, text: &str) -> bool {
        self.skip_space();
        let target: Vec<char> = text.chars().collect();
        if self.characters.get(self.index..self.index + target.len()) == Some(&target[..]) {
            self.index += target.len();
            true
        } else {
            false
        }
    }

    fn peek_symbol(&mut self, text: &str) -> bool {
        self.skip_space();
        let target: Vec<char> = text.chars().collect();
        self.characters.get(self.index..self.index + target.len()) == Some(&target[..])
    }

    pub(super) fn predicate(&mut self) -> Result<Id, String> {
        let mut parts = vec![self.and_predicate()?];
        while self.keyword("OR") || self.symbol("||") {
            parts.push(self.and_predicate()?);
        }
        Ok(if parts.len() == 1 {
            parts.pop().unwrap()
        } else {
            make_predicate(Predicate::Compound {
                kind: OR,
                subpredicates: parts,
            })
        })
    }

    fn and_predicate(&mut self) -> Result<Id, String> {
        let mut parts = vec![self.not_predicate()?];
        while self.keyword("AND") || self.symbol("&&") {
            parts.push(self.not_predicate()?);
        }
        Ok(if parts.len() == 1 {
            parts.pop().unwrap()
        } else {
            make_predicate(Predicate::Compound {
                kind: AND,
                subpredicates: parts,
            })
        })
    }

    fn not_predicate(&mut self) -> Result<Id, String> {
        if self.keyword("NOT") || (self.peek_symbol("!") && !self.peek_symbol("!=") && self.symbol("!")) {
            let inner = self.not_predicate()?;
            return Ok(make_predicate(Predicate::Compound {
                kind: NOT,
                subpredicates: vec![inner],
            }));
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Id, String> {
        self.skip_space();
        if self.peek() == Some('(') {
            // Try a parenthesized predicate first; backtrack if it is an expression like `(1) == 1`.
            let saved = (self.index, self.next_argument);
            self.index += 1;
            if let Ok(inner) = self.predicate() {
                if self.symbol(")") {
                    return Ok(inner);
                }
            }
            (self.index, self.next_argument) = saved;
        }
        if self.keyword("TRUEPREDICATE") {
            return Ok(make_predicate(Predicate::Value(true)));
        }
        if self.keyword("FALSEPREDICATE") {
            return Ok(make_predicate(Predicate::Value(false)));
        }
        self.comparison()
    }

    fn comparison(&mut self) -> Result<Id, String> {
        let (mut modifier, mut negate) = (DIRECT, false);
        if self.keyword("ANY") || self.keyword("SOME") {
            modifier = ANY;
        } else if self.keyword("ALL") {
            modifier = ALL;
        } else if self.keyword("NONE") {
            (modifier, negate) = (ANY, true);
        }
        let left = self.expression()?;
        let operator = self.operator()?;
        let options = self.options();
        let right = self.expression()?;
        let made = make_predicate(Predicate::Comparison {
            left,
            right,
            operator,
            modifier,
            options,
        });
        // `NONE x == y` parses as `NOT (ANY x == y)`, matching Apple.
        Ok(if negate {
            make_predicate(Predicate::Compound {
                kind: NOT,
                subpredicates: vec![made],
            })
        } else {
            made
        })
    }

    fn operator(&mut self) -> Result<usize, String> {
        for (text, operator) in [
            ("==", EQUAL),
            ("!=", NOT_EQUAL),
            ("<>", NOT_EQUAL),
            ("<=", LESS_OR_EQUAL),
            ("=<", LESS_OR_EQUAL),
            (">=", GREATER_OR_EQUAL),
            ("=>", GREATER_OR_EQUAL),
            ("=", EQUAL),
            ("<", LESS),
            (">", GREATER),
        ] {
            if self.symbol(text) {
                return Ok(operator);
            }
        }
        for (word, operator) in [
            ("BEGINSWITH", BEGINS_WITH),
            ("ENDSWITH", ENDS_WITH),
            ("CONTAINS", CONTAINS),
            ("LIKE", LIKE),
            ("MATCHES", MATCHES),
            ("IN", IN),
            ("BETWEEN", BETWEEN),
        ] {
            if self.keyword(word) {
                return Ok(operator);
            }
        }
        self.fail("comparison operator expected")
    }

    /// Parses optional `[c]`, `[d]`, `[cd]`, or `[n]` flags immediately after an operator.
    fn options(&mut self) -> usize {
        self.skip_space();
        if self.peek() != Some('[') {
            return 0;
        }
        let start = self.index;
        self.index += 1;
        let mut options = 0;
        while let Some(character) = self.peek() {
            self.index += 1;
            match character {
                'c' | 'C' => options |= CASE_INSENSITIVE,
                'd' | 'D' => options |= DIACRITIC_INSENSITIVE,
                'n' | 'N' => options |= NORMALIZED,
                'l' | 'L' => options |= LOCALE_SENSITIVE,
                ']' => return options,
                _ => break,
            }
        }
        self.index = start;
        0
    }

    /// An expression, where the signs for bits bind loosest and `**` tightest; equals go left to right.
    pub(super) fn expression(&mut self) -> Result<Id, String> {
        self.arithmetic(&[&["&", "|", "^", "<<", ">>"], &["+", "-"], &["*", "/"], &["**"]])
    }

    fn arithmetic(&mut self, levels: &[&[&'static str]]) -> Result<Id, String> {
        let Some((symbols, tighter)) = levels.split_first() else {
            return self.operand();
        };
        let mut left = self.arithmetic(tighter)?;
        while let Some(&symbol) = symbols.iter().find(|symbol| self.sign(symbol)) {
            let right = self.arithmetic(tighter)?;
            left = make_expression(Expression::Arithmetic { symbol, left, right });
        }
        Ok(left)
    }

    /// A sign between two values; `&&` and `||` join predicates instead.
    fn sign(&mut self, symbol: &str) -> bool {
        if matches!(symbol, "&" | "|") && self.peek_symbol(&symbol.repeat(2)) {
            return false;
        }
        self.symbol(symbol)
    }

    fn operand(&mut self) -> Result<Id, String> {
        let value = self.simple_operand()?;
        self.suffixes(value)
    }

    fn simple_operand(&mut self) -> Result<Id, String> {
        self.skip_space();
        let Some(character) = self.peek() else {
            return self.fail("value expected");
        };
        if character == '%' {
            return self.format_argument();
        }
        if character == '"' || character == '\'' {
            return self.quoted_string(character);
        }
        if character == '{' {
            return self.aggregate();
        }
        if character == '$' {
            self.index += 1;
            let name = self.word_at(self.index);
            self.index += name.chars().count();
            return self.variable(name);
        }
        if character.is_ascii_digit()
            || ((character == '-' || character == '+')
                && self
                    .characters
                    .get(self.index + 1)
                    .is_some_and(|next| next.is_ascii_digit() || *next == '.'))
            || character == '.'
        {
            return self.number();
        }
        if character == '-' {
            self.index += 1;
            let right = self.simple_operand()?;
            let left = make_expression(Expression::Constant(collections::number_int(0)));
            return Ok(make_expression(Expression::Arithmetic {
                symbol: "-",
                left,
                right,
            }));
        }
        if character == '~' {
            self.index += 1;
            let value = self.simple_operand()?;
            return Ok(make_expression(Expression::Function {
                name: "onesComplement:",
                arguments: vec![value],
            }));
        }
        if character == '(' {
            self.index += 1;
            let inner = self.expression()?;
            if !self.symbol(")") {
                return self.fail("')' expected");
            }
            return Ok(inner);
        }
        // Identifiers: boolean/nil/SELF keywords or key paths (`#` escapes reserved words).
        let escaped = character == '#';
        if escaped {
            self.index += 1;
        }
        let start = self.index;
        while self
            .peek()
            .is_some_and(|next| next.is_alphanumeric() || matches!(next, '_' | '.' | '@'))
        {
            self.index += 1;
        }
        self.rest_of_function_name();
        let word: String = self.characters[start..self.index].iter().collect();
        if word.is_empty() {
            return self.fail("value expected");
        }
        if !escaped && self.peek() == Some('(') {
            return self.call(&word);
        }
        if !escaped {
            match word.to_ascii_uppercase().as_str() {
                "TRUE" | "YES" => return Ok(make_expression(Expression::Constant(collections::number_bool(true)))),
                "FALSE" | "NO" => return Ok(make_expression(Expression::Constant(collections::number_bool(false)))),
                "NIL" | "NULL" => return Ok(make_expression(Expression::Constant(0))),
                "ANYKEY" => return Ok(make_expression(Expression::AnyKey)),
                "SELF" => return Ok(make_expression(Expression::Evaluated)),
                _ => {}
            }
            if let Some(rest) = word.strip_prefix("SELF.").or_else(|| word.strip_prefix("self.")) {
                return Ok(make_expression(Expression::KeyPath(rest.to_string())));
            }
        }
        Ok(make_expression(Expression::KeyPath(word)))
    }

    /// Goes past the rest of a name written in full, like `add:to:` in `add:to:(1, 2)`.
    fn rest_of_function_name(&mut self) {
        let rest = &self.characters[self.index..];
        let length = rest
            .iter()
            .take_while(|next| next.is_alphanumeric() || **next == ':')
            .count();
        if length > 0 && rest[length - 1] == ':' && rest.get(length) == Some(&'(') {
            self.index += length;
        }
    }

    fn format_argument(&mut self) -> Result<Id, String> {
        self.index += 1;
        let mut longs = 0;
        while let Some(length_flag) = self
            .peek()
            .filter(|flag| matches!(flag, 'l' | 'q' | 'h' | 'z' | 't' | 'j'))
        {
            if matches!(length_flag, 'l' | 'q' | 'j') {
                longs += 1;
            }
            self.index += 1;
        }
        let Some(conversion) = self.peek() else {
            return self.fail("format conversion expected");
        };
        self.index += 1;
        let word = self.next_word();
        Ok(match conversion {
            '@' => match super::expression_of_kind(word as Id) {
                true => word as Id,
                false => make_expression(Expression::Constant(word as Id)),
            },
            'K' => make_expression(Expression::KeyPath(string::get(word as Id))),
            'd' | 'i' | 'c' => {
                let value = if longs > 0 { word as i64 } else { word as i32 as i64 };
                make_expression(Expression::Constant(
                    self.number_argument(word, |_| collections::number_int(value)),
                ))
            }
            'u' | 'x' | 'X' | 'o' => {
                let value = if longs > 0 { word as i64 } else { word as u32 as i64 };
                make_expression(Expression::Constant(
                    self.number_argument(word, |_| collections::number_int(value)),
                ))
            }
            'f' | 'e' | 'g' | 'F' | 'E' | 'G' => make_expression(Expression::Constant(
                self.number_argument(word, |bits| collections::number_float(f64::from_bits(bits))),
            )),
            's' => make_expression(Expression::Constant(if word == 0 {
                0
            } else {
                string::make(&unsafe { runtime::cstr(word as usize) })
            })),
            other => return self.fail(&format!("format conversion %{other} is not supported in predicates")),
        })
    }

    fn quoted_string(&mut self, quote: char) -> Result<Id, String> {
        self.index += 1;
        let mut text = String::new();
        loop {
            match self.peek() {
                None => return self.fail("unclosed string"),
                Some(next) if next == quote => {
                    self.index += 1;
                    break;
                }
                Some('\\') => {
                    self.index += 1;
                    let escaped = self.peek().unwrap_or('\\');
                    self.index += 1;
                    text.push(match escaped {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        '0' => '\0',
                        other => other,
                    });
                }
                Some(other) => {
                    self.index += 1;
                    text.push(other);
                }
            }
        }
        Ok(make_expression(Expression::Constant(string::make(&text))))
    }

    fn aggregate(&mut self) -> Result<Id, String> {
        self.index += 1;
        let mut list = Vec::new();
        if !self.symbol("}") {
            loop {
                list.push(self.expression()?);
                if self.symbol("}") {
                    break;
                }
                if !self.symbol(",") {
                    return self.fail("',' or '}' expected");
                }
            }
        }
        Ok(make_expression(Expression::Aggregate(list)))
    }

    fn number(&mut self) -> Result<Id, String> {
        let start = self.index;
        if matches!(self.peek(), Some('-' | '+')) {
            self.index += 1;
        }
        let slice_from =
            |parser: &Parser, from: usize| -> String { parser.characters[from..parser.index].iter().collect() };
        if self.peek() == Some('0') && matches!(self.characters.get(self.index + 1), Some('x' | 'X')) {
            self.index += 2;
            let digits = self.index;
            while self.peek().is_some_and(|character| character.is_ascii_hexdigit()) {
                self.index += 1;
            }
            let value = i64::from_str_radix(&slice_from(self, digits), 16).unwrap_or(0);
            let negative = self.characters[start] == '-';
            return Ok(make_expression(Expression::Constant(collections::number_int(
                if negative { -value } else { value },
            ))));
        }
        let mut float = false;
        while let Some(character) = self.peek() {
            if character.is_ascii_digit() {
                self.index += 1;
            } else if character == '.' || ((character == 'e' || character == 'E') && self.index > start) {
                float = true;
                self.index += 1;
                if matches!(self.peek(), Some('-' | '+')) && (character == 'e' || character == 'E') {
                    self.index += 1;
                }
            } else {
                break;
            }
        }
        let text = slice_from(self, start);
        if float {
            match text.parse::<f64>() {
                Ok(value) => Ok(make_expression(Expression::Constant(collections::number_float(value)))),
                Err(_) => self.fail("number expected"),
            }
        } else {
            match text.parse::<i64>() {
                Ok(value) => Ok(make_expression(Expression::Constant(collections::number_int(value)))),
                Err(_) => self.fail("number expected"),
            }
        }
    }
}

/// Parses a predicate format string with 8-byte variadic argument slots, returning `0` on error.
pub fn from_format(format: &str, variadic_arguments: *const u64) -> Id {
    match parse(format, FormatArguments::Slots(variadic_arguments)) {
        Ok(predicate_id) => predicate_id,
        Err(error) => {
            crate::log!("NSPredicate: can't read the format: {error}; nil");
            0
        }
    }
}

/// Registers `+predicateWithFormat:` and `+predicateWithValue:` class methods on `NSPredicate`.
pub(super) fn register(predicate_class: Class) {
    class_methods(
        predicate_class,
        &[
            ("predicateWithFormat:", ios_predicate_with_format as usize),
            (
                "predicateWithFormat:arguments:",
                predicate_with_format_arguments as usize,
            ),
            (
                "predicateWithFormat:argumentArray:",
                predicate_with_format_array as usize,
            ),
            ("predicateWithValue:", predicate_with_value as usize),
            ("predicateWithBlock:", predicate_with_block as usize),
        ],
    );
}

fn parse(format: &str, arguments: FormatArguments<'_>) -> Result<Id, String> {
    let mut parser = Parser {
        characters: format.chars().collect(),
        index: 0,
        arguments,
        next_argument: 0,
    };
    let result = parser.predicate()?;
    parser.skip_space();
    if parser.index != parser.characters.len() {
        return parser.fail("unexpected text");
    }
    Ok(result)
}

#[no_mangle]
extern "C" fn ios_predicate_with_format_impl(
    _class: Class,
    _selector: Sel,
    format: Id,
    variadic_arguments: *const u64,
) -> Id {
    from_format(&string::get(format), variadic_arguments)
}

fn parse_expression(format: Id, arguments: FormatArguments<'_>) -> Id {
    let mut parser = Parser {
        characters: string::get(format).chars().collect(),
        index: 0,
        arguments,
        next_argument: 0,
    };
    let made = parser.expression().and_then(|made| {
        parser.skip_space();
        match parser.index == parser.characters.len() {
            true => Ok(made),
            false => parser.fail("unexpected text"),
        }
    });
    made.unwrap_or_else(|error| {
        crate::log!("NSExpression: can't read the format: {error}; nil");
        0
    })
}

/// `+expressionWithFormat:arguments:`, whose list of arguments is one of 8-byte slots.
pub(super) extern "C" fn expression_with_arguments(_: Class, _: Sel, format: Id, arguments: *const u64) -> Id {
    parse_expression(format, FormatArguments::Slots(arguments))
}

pub(super) extern "C" fn expression_with_array(_: Class, _: Sel, format: Id, list: Id) -> Id {
    parse_expression(format, FormatArguments::List(&collections::array_items(list)))
}

/// `+predicateWithFormat:arguments:` (arm64 `va_list` points directly at the 8-byte slots).
extern "C" fn predicate_with_format_arguments(
    _class: Class,
    _selector: Sel,
    format: Id,
    variadic_arguments: *const u64,
) -> Id {
    from_format(&string::get(format), variadic_arguments)
}

extern "C" fn predicate_with_format_array(_class: Class, _selector: Sel, format: Id, list: Id) -> Id {
    let items = collections::array_items(list);
    match parse(&string::get(format), FormatArguments::List(&items)) {
        Ok(predicate_id) => predicate_id,
        Err(error) => {
            crate::log!("NSPredicate: can't read the format: {error}; nil");
            0
        }
    }
}

extern "C" fn predicate_with_value(_class: Class, _selector: Sel, value: u8) -> Id {
    make_predicate(Predicate::Value(value != 0))
}

extern "C" fn predicate_with_block(_class: Class, _selector: Sel, block: usize) -> Id {
    if block == 0 {
        collections::raise_named(
            "NSInvalidArgumentException",
            "+predicateWithBlock: needs a block".into(),
        );
        return 0;
    }
    make_predicate(Predicate::Block(block_copy(block as *mut BlockHeader) as usize))
}
