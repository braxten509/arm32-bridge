//! Evaluation of `#if` and `#elif` constant expressions.
//!
//! Used by `msl_preprocess.rs` after `defined` and macros have been replaced. Unknown names count
//! as zero, as in C. Uses only the standard library.
//!
//! Main parts, in order: `evaluate`, the tokenizer, and a precedence-climbing evaluator with a
//! nesting limit.

/// Deepest nesting of parentheses and unary operators that is followed.
const MAX_DEPTH: usize = 64;

/// Binary operators, loosest first.
const LEVELS: &[&[&str]] = &[
    &["||"],
    &["&&"],
    &["|"],
    &["^"],
    &["&"],
    &["==", "!="],
    &["<", "<=", ">", ">="],
    &["<<", ">>"],
    &["+", "-"],
    &["*", "/", "%"],
];

/// Returns whether the condition is non-zero.
pub(crate) fn evaluate(expression: &str) -> Result<bool, String> {
    let tokens = tokenize(expression);
    let mut evaluator = Evaluator {
        tokens: &tokens,
        cursor: 0,
        depth: 0,
    };
    Ok(evaluator.ternary()? != 0)
}

struct Evaluator<'a> {
    tokens: &'a [String],
    cursor: usize,
    depth: usize,
}

impl Evaluator<'_> {
    fn peek(&self) -> &str {
        self.tokens.get(self.cursor).map(String::as_str).unwrap_or_default()
    }

    fn eat(&mut self, expected: &str) -> bool {
        let found = self.peek() == expected;
        if found {
            self.cursor += 1;
        }
        found
    }

    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("#if expression nests too deeply".to_string());
        }
        Ok(())
    }

    fn ternary(&mut self) -> Result<i64, String> {
        let condition = self.binary(0)?;
        if !self.eat("?") {
            return Ok(condition);
        }
        self.enter()?;
        let when_true = self.ternary()?;
        self.eat(":");
        let when_false = self.ternary()?;
        self.depth -= 1;
        Ok(if condition != 0 { when_true } else { when_false })
    }

    fn binary(&mut self, level: usize) -> Result<i64, String> {
        let Some(operators) = LEVELS.get(level) else {
            return self.unary();
        };
        let mut value = self.binary(level + 1)?;
        while let Some(&operator) = operators.iter().find(|&&operator| operator == self.peek()) {
            self.cursor += 1;
            let right = self.binary(level + 1)?;
            value = apply(operator, value, right);
        }
        Ok(value)
    }

    fn unary(&mut self) -> Result<i64, String> {
        self.enter()?;
        let token = self.peek().to_string();
        self.cursor += 1;
        let value = match token.as_str() {
            "!" => i64::from(self.unary()? == 0),
            "~" => !self.unary()?,
            "-" => self.unary()?.wrapping_neg(),
            "+" => self.unary()?,
            "(" => {
                let inner = self.ternary()?;
                self.eat(")");
                inner
            }
            number => parse_integer(number),
        };
        self.depth -= 1;
        Ok(value)
    }
}

fn apply(operator: &str, left: i64, right: i64) -> i64 {
    match operator {
        "||" => i64::from(left != 0 || right != 0),
        "&&" => i64::from(left != 0 && right != 0),
        "|" => left | right,
        "^" => left ^ right,
        "&" => left & right,
        "==" => i64::from(left == right),
        "!=" => i64::from(left != right),
        "<" => i64::from(left < right),
        "<=" => i64::from(left <= right),
        ">" => i64::from(left > right),
        ">=" => i64::from(left >= right),
        "<<" => left.wrapping_shl(right as u32),
        ">>" => left.wrapping_shr(right as u32),
        "+" => left.wrapping_add(right),
        "-" => left.wrapping_sub(right),
        "*" => left.wrapping_mul(right),
        "/" => left.checked_div(right).unwrap_or(0),
        _ => left.checked_rem(right).unwrap_or(0),
    }
}

fn tokenize(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut characters = input.chars().peekable();
    while let Some(character) = characters.next() {
        if character.is_whitespace() {
            continue;
        }
        let mut token = character.to_string();
        if character.is_ascii_alphanumeric() || character == '_' {
            while let Some(next) = characters.next_if(|next| next.is_ascii_alphanumeric() || *next == '_') {
                token.push(next);
            }
        } else if let Some(&next) = characters.peek() {
            let pair = format!("{character}{next}");
            if ["||", "&&", "==", "!=", "<=", ">=", "<<", ">>"].contains(&pair.as_str()) {
                characters.next();
                token = pair;
            }
        }
        tokens.push(token);
    }
    tokens
}

/// Reads a C integer literal; a name that was never defined reads as zero.
fn parse_integer(text: &str) -> i64 {
    let digits = text.trim_end_matches(['u', 'U', 'l', 'L']);
    let parsed = match digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")) {
        Some(hex) => i64::from_str_radix(hex, 16),
        None => digits.parse::<i64>(),
    };
    parsed.unwrap_or(0)
}
