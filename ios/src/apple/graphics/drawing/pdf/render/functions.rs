//! PDF functions: sampled tables, powers, stitched pieces and the small PostScript calculator.
//!
//! Used by `colors` (tint transforms), `shadings` and soft masks. Uses `values`.
//!
//! Main parts, in order: `Function` and its reading, the four kinds evaluated, and the
//! calculator's program.

use super::values::{Book, Dictionary};
use crate::apple::graphics::drawing::pdf::parser::{read_token, skip_pdf_whitespace, PdfValue};

/// Deeper stitching or blocks than any real file has.
const MOST_NESTING: usize = 16;
/// The most steps one evaluation of a calculator takes.
const MOST_STEPS: usize = 100_000;

pub(super) enum Kind {
    Sampled {
        size: Vec<usize>,
        bits: u32,
        encode: Vec<f64>,
        decode: Vec<f64>,
        samples: Vec<u8>,
    },
    Power {
        start: Vec<f64>,
        end: Vec<f64>,
        exponent: f64,
    },
    Stitched {
        parts: Vec<Function>,
        bounds: Vec<f64>,
        encode: Vec<f64>,
    },
    Calculator(Vec<Step>),
    /// One function for each output.
    Side(Vec<Function>),
}

pub(super) struct Function {
    domain: Vec<f64>,
    range: Vec<f64>,
    kind: Kind,
}

#[derive(Clone)]
pub(super) enum Step {
    Value(Item),
    Word(String),
}

#[derive(Clone)]
pub(super) enum Item {
    Number(f64),
    Flag(bool),
    Block(Vec<Step>),
}

/// `value` held between the two ends at `place` of `limits`, when there are such.
fn held(value: f64, limits: &[f64], place: usize) -> f64 {
    match limits.get(2 * place..2 * place + 2) {
        Some(&[low, high]) => value.max(low).min(high),
        _ => value,
    }
}

/// `value` carried from one span to another.
fn carried(value: f64, from: (f64, f64), to: (f64, f64)) -> f64 {
    if from.1 == from.0 {
        return to.0;
    }
    to.0 + (value - from.0) * (to.1 - to.0) / (from.1 - from.0)
}

impl Function {
    /// The function `value` describes: a dictionary, a stream, or an array of one-output ones.
    pub(super) fn read<'a>(book: Book<'a>, value: &'a PdfValue) -> Option<Self> {
        Self::read_nested(book, value, 0)
    }

    fn read_nested<'a>(book: Book<'a>, value: &'a PdfValue, depth: usize) -> Option<Self> {
        if depth > MOST_NESTING {
            return None;
        }
        if let PdfValue::Array(items) = book.follow(value) {
            let parts = items.iter().map(|item| Self::read_nested(book, item, depth + 1));
            let parts: Vec<Self> = parts.collect::<Option<_>>()?;
            let domain = parts.first()?.domain.clone();
            let kind = Kind::Side(parts);
            return Some(Self {
                domain,
                range: Vec::new(),
                kind,
            });
        }
        let entries: &Dictionary = book.dictionary(value);
        let domain = book.numbers(book.get(entries, "Domain"));
        let range = book.numbers(book.get(entries, "Range"));
        let kind = match book.number(book.get(entries, "FunctionType"))? as i64 {
            0 => {
                let size: Vec<usize> = book
                    .numbers(book.get(entries, "Size"))
                    .iter()
                    .map(|&entry| entry as usize)
                    .collect();
                let bits = book.number(book.get(entries, "BitsPerSample"))? as u32;
                let inputs = size.len();
                if inputs == 0 || inputs > 8 || inputs * 2 > domain.len() || !(1..=32).contains(&bits) {
                    return None;
                }
                let mut encode = book.numbers(book.get(entries, "Encode"));
                if encode.len() < inputs * 2 {
                    encode = size
                        .iter()
                        .flat_map(|&count| [0.0, count.saturating_sub(1) as f64])
                        .collect();
                }
                let mut decode = book.numbers(book.get(entries, "Decode"));
                if decode.len() < range.len() {
                    decode.clone_from(&range);
                }
                let samples = book.stream(value)?.1.bytes;
                Kind::Sampled {
                    size,
                    bits,
                    encode,
                    decode,
                    samples,
                }
            }
            2 => {
                let ends = |key: &str, fallback: f64| {
                    let numbers = book.numbers(book.get(entries, key));
                    if numbers.is_empty() {
                        vec![fallback]
                    } else {
                        numbers
                    }
                };
                Kind::Power {
                    start: ends("C0", 0.0),
                    end: ends("C1", 1.0),
                    exponent: book.number(book.get(entries, "N")).unwrap_or(1.0),
                }
            }
            3 => {
                let parts = book.array(book.get(entries, "Functions")).iter();
                let parts = parts.map(|item| Self::read_nested(book, item, depth + 1));
                Kind::Stitched {
                    parts: parts.collect::<Option<_>>()?,
                    bounds: book.numbers(book.get(entries, "Bounds")),
                    encode: book.numbers(book.get(entries, "Encode")),
                }
            }
            4 => {
                let program = book.stream(value)?.1.bytes;
                let mut cursor = 0;
                skip_pdf_whitespace(&program, &mut cursor);
                if program.get(cursor) != Some(&b'{') {
                    return None;
                }
                cursor += 1;
                Kind::Calculator(block(&program, &mut cursor, 0))
            }
            _ => return None,
        };
        Some(Self { domain, range, kind })
    }

    pub(super) fn apply(&self, input: &[f64]) -> Vec<f64> {
        let input: Vec<f64> = input
            .iter()
            .enumerate()
            .map(|(n, &x)| held(x, &self.domain, n))
            .collect();
        let first = input.first().copied().unwrap_or(0.0);
        let mut out = match &self.kind {
            Kind::Sampled {
                size,
                bits,
                encode,
                decode,
                samples,
            } => {
                let outputs = self.range.len() / 2;
                // Where the input falls in the table, and how far past that entry.
                let places: Vec<(usize, usize, f64)> = size
                    .iter()
                    .enumerate()
                    .map(|(n, &count)| {
                        let domain = (self.domain[2 * n], self.domain[2 * n + 1]);
                        let span = (encode[2 * n], encode[2 * n + 1]);
                        let last = count.saturating_sub(1);
                        let at = carried(input.get(n).copied().unwrap_or(0.0), domain, span).clamp(0.0, last as f64);
                        let low = at.floor() as usize;
                        (low, (low + 1).min(last), at - low as f64)
                    })
                    .collect();
                let top = (1u64 << *bits) as f64 - 1.0;
                (0..outputs)
                    .map(|output| {
                        let mut total = 0.0;
                        for corner in 0..1usize << places.len() {
                            let (mut weight, mut index, mut step) = (1.0, 0, 1);
                            for (n, &(low, high, past)) in places.iter().enumerate() {
                                let upper = corner >> n & 1 == 1;
                                weight *= if upper { past } else { 1.0 - past };
                                index += step * if upper { high } else { low };
                                step *= size[n];
                            }
                            if weight > 0.0 {
                                let start = (index * outputs + output) * *bits as usize;
                                total += weight * sample(samples, start, *bits);
                            }
                        }
                        let span = (decode[2 * output], decode[2 * output + 1]);
                        carried(total, (0.0, top), span)
                    })
                    .collect()
            }
            Kind::Power { start, end, exponent } => {
                let part = first.powf(*exponent);
                start.iter().zip(end).map(|(a, b)| a + part * (b - a)).collect()
            }
            Kind::Stitched { parts, bounds, encode } => {
                let place = bounds.iter().take_while(|&&bound| first >= bound).count();
                let place = place.min(parts.len().saturating_sub(1));
                let low = place
                    .checked_sub(1)
                    .and_then(|index| bounds.get(index))
                    .or_else(|| self.domain.first());
                let high = bounds.get(place).or_else(|| self.domain.get(1));
                let from = (low.copied().unwrap_or(0.0), high.copied().unwrap_or(1.0));
                let to = match encode.get(2 * place..2 * place + 2) {
                    Some(&[start, end]) => (start, end),
                    _ => (0.0, 1.0),
                };
                parts
                    .get(place)
                    .map_or_else(Vec::new, |part| part.apply(&[carried(first, from, to)]))
            }
            Kind::Calculator(program) => {
                let mut stack: Vec<Item> = input.iter().map(|&x| Item::Number(x)).collect();
                let mut steps = MOST_STEPS;
                run(program, &mut stack, &mut steps);
                stack.iter().map(number_of).collect()
            }
            Kind::Side(parts) => parts
                .iter()
                .filter_map(|part| part.apply(&input).first().copied())
                .collect(),
        };
        for (place, value) in out.iter_mut().enumerate() {
            *value = held(*value, &self.range, place);
        }
        out
    }
}

/// The unsigned number of `bits` bits that starts at bit `start`.
fn sample(samples: &[u8], start: usize, bits: u32) -> f64 {
    let mut value = 0u64;
    for place in start..start + bits as usize {
        let byte = samples.get(place / 8).copied().unwrap_or(0);
        value = value << 1 | u64::from(byte >> (7 - place % 8) & 1);
    }
    value as f64
}

fn block(program: &[u8], cursor: &mut usize, depth: usize) -> Vec<Step> {
    let mut steps = Vec::new();
    if depth > MOST_NESTING {
        return steps;
    }
    loop {
        skip_pdf_whitespace(program, cursor);
        match program.get(*cursor) {
            None => break,
            Some(b'}') => {
                *cursor += 1;
                break;
            }
            Some(b'{') => {
                *cursor += 1;
                steps.push(Step::Value(Item::Block(block(program, cursor, depth + 1))));
            }
            _ => {
                let Some(word) = read_token(program, cursor) else {
                    *cursor += 1;
                    continue;
                };
                steps.push(match word.parse::<f64>() {
                    Ok(number) => Step::Value(Item::Number(number)),
                    Err(_) => Step::Word(word),
                });
            }
        }
    }
    steps
}

fn number_of(item: &Item) -> f64 {
    match item {
        Item::Number(number) => *number,
        Item::Flag(flag) => f64::from(u8::from(*flag)),
        Item::Block(_) => 0.0,
    }
}

fn run(program: &[Step], stack: &mut Vec<Item>, steps: &mut usize) {
    for step in program {
        if *steps == 0 || stack.len() > 1000 {
            return;
        }
        *steps -= 1;
        match step {
            Step::Value(item) => stack.push(item.clone()),
            Step::Word(word) => operate(word, stack, steps),
        }
    }
}

fn operate(word: &str, stack: &mut Vec<Item>, steps: &mut usize) {
    let pop = |stack: &mut Vec<Item>| stack.pop().unwrap_or(Item::Number(0.0));
    let unary: Option<fn(f64) -> f64> = match word {
        "abs" => Some(f64::abs),
        "ceiling" => Some(f64::ceil),
        "floor" => Some(f64::floor),
        "round" => Some(|x| (x + 0.5).floor()),
        "truncate" | "cvi" => Some(f64::trunc),
        "cvr" => Some(|x| x),
        "neg" => Some(|x| -x),
        "sqrt" => Some(|x| x.max(0.0).sqrt()),
        "sin" => Some(|x| x.to_radians().sin()),
        "cos" => Some(|x| x.to_radians().cos()),
        "ln" => Some(f64::ln),
        "log" => Some(f64::log10),
        _ => None,
    };
    if let Some(function) = unary {
        let value = number_of(&pop(stack));
        stack.push(Item::Number(function(value)));
        return;
    }
    let binary: Option<fn(f64, f64) -> f64> = match word {
        "add" => Some(|left, right| left + right),
        "sub" => Some(|left, right| left - right),
        "mul" => Some(|left, right| left * right),
        "div" => Some(|left, right| if right == 0.0 { 0.0 } else { left / right }),
        "idiv" => Some(|left, right| {
            if right.trunc() == 0.0 {
                0.0
            } else {
                (left.trunc() / right.trunc()).trunc()
            }
        }),
        "mod" => Some(|left, right| {
            if right.trunc() == 0.0 {
                0.0
            } else {
                left.trunc() % right.trunc()
            }
        }),
        "exp" => Some(f64::powf),
        "atan" => Some(|left, right| left.atan2(right).to_degrees().rem_euclid(360.0)),
        "bitshift" => Some(|left, right| {
            let (value, by) = (left as i64 as u32, right.clamp(-31.0, 31.0) as i32);
            let shifted = if by >= 0 { value << by } else { value >> -by };
            f64::from(shifted as i32)
        }),
        _ => None,
    };
    if let Some(function) = binary {
        let (second, first) = (number_of(&pop(stack)), number_of(&pop(stack)));
        stack.push(Item::Number(function(first, second)));
        return;
    }
    match word {
        "eq" | "ne" | "gt" | "ge" | "lt" | "le" => {
            let (second, first) = (number_of(&pop(stack)), number_of(&pop(stack)));
            stack.push(Item::Flag(match word {
                "eq" => first == second,
                "ne" => first != second,
                "gt" => first > second,
                "ge" => first >= second,
                "lt" => first < second,
                _ => first <= second,
            }));
        }
        "and" | "or" | "xor" => {
            let (second, first) = (pop(stack), pop(stack));
            let join = |left: i64, right: i64| match word {
                "and" => left & right,
                "or" => left | right,
                _ => left ^ right,
            };
            stack.push(match (first, second) {
                (Item::Flag(left), Item::Flag(right)) => Item::Flag(join(left.into(), right.into()) != 0),
                (left, right) => Item::Number(join(number_of(&left) as i64, number_of(&right) as i64) as f64),
            });
        }
        "not" => {
            let value = pop(stack);
            stack.push(match value {
                Item::Flag(flag) => Item::Flag(!flag),
                other => Item::Number(!(number_of(&other) as i64) as f64),
            });
        }
        "true" | "false" => stack.push(Item::Flag(word == "true")),
        "pop" => {
            pop(stack);
        }
        "dup" => {
            if let Some(top) = stack.last().cloned() {
                stack.push(top);
            }
        }
        "exch" => {
            let length = stack.len();
            if length > 1 {
                stack.swap(length - 1, length - 2);
            }
        }
        "copy" => {
            let count = number_of(&pop(stack)).max(0.0) as usize;
            if count <= stack.len() {
                stack.extend_from_within(stack.len() - count..);
            }
        }
        "index" => {
            let back = number_of(&pop(stack)).max(0.0) as usize;
            if back < stack.len() {
                stack.push(stack[stack.len() - 1 - back].clone());
            }
        }
        "roll" => {
            let by = number_of(&pop(stack)) as i64;
            let count = number_of(&pop(stack)).max(0.0) as usize;
            if count > 0 && count <= stack.len() {
                let start = stack.len() - count;
                stack[start..].rotate_right(by.rem_euclid(count as i64) as usize);
            }
        }
        "if" => {
            let (then, test) = (pop(stack), pop(stack));
            if let (Item::Block(then), true) = (then, number_of(&test) != 0.0) {
                run(&then, stack, steps);
            }
        }
        "ifelse" => {
            let (otherwise, then, test) = (pop(stack), pop(stack), pop(stack));
            let chosen = if number_of(&test) != 0.0 { then } else { otherwise };
            if let Item::Block(chosen) = chosen {
                run(&chosen, stack, steps);
            }
        }
        _ => {}
    }
}
