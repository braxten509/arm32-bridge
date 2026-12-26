//! Server names with letters outside ASCII, which travel as "xn--…" (Punycode, RFC 3492).
//!
//! Used by `super::url_text` and `super::url_components` when a link's text or host is set. Uses
//! `crate::apple::core_data::string` and `crate::apple_objects::runtime` for the plain form of letters.
//!
//! Main parts, in order: the numbers of RFC 3492, `encoded_host`, and `punycode` for one label.

use crate::apple::core_data::string;
use crate::apple_objects::runtime;

const BASE: u32 = 36;
const LEAST_THRESHOLD: u32 = 1;
const MOST_THRESHOLD: u32 = 26;
const SKEW: u32 = 38;
const DAMP: u32 = 700;
const FIRST_BIAS: u32 = 72;
const FIRST_LETTER: u32 = 0x80;
const PREFIX: &str = "xn--";

/// The ASCII form of `host`, unchanged if it already is ASCII; `None` if a label can't be written.
pub(super) fn encoded_host(host: &str) -> Option<String> {
    if host.is_ascii() {
        return Some(host.into());
    }
    let selector = "precomposedStringWithCompatibilityMapping";
    let plain = string::get(runtime::send(string::make(&host.to_lowercase()), selector, &[]));
    let labels: Option<Vec<String>> = plain
        .split(['.', '\u{3002}'])
        .map(|label| match label.is_ascii() {
            true => Some(label.to_string()),
            false => punycode(label).map(|code| format!("{PREFIX}{code}")),
        })
        .collect();
    labels.map(|labels| labels.join("."))
}

/// How much later letters shift the next threshold.
fn adapted(delta: u32, letters: u32, first: bool) -> u32 {
    let mut delta = if first { delta / DAMP } else { delta / 2 };
    delta += delta / letters;
    let mut steps = 0;
    while delta > ((BASE - LEAST_THRESHOLD) * MOST_THRESHOLD) / 2 {
        delta /= BASE - LEAST_THRESHOLD;
        steps += BASE;
    }
    steps + (BASE - LEAST_THRESHOLD + 1) * delta / (delta + SKEW)
}

fn digit(value: u32) -> char {
    let value = value as u8;
    char::from(if value < 26 { b'a' + value } else { b'0' + value - 26 })
}

fn punycode(label: &str) -> Option<String> {
    let letters: Vec<u32> = label.chars().map(u32::from).collect();
    let mut code: String = label.chars().filter(char::is_ascii).collect();
    let plain = code.len() as u32;
    if plain > 0 {
        code.push('-');
    }
    let (mut next, mut delta, mut bias, mut done) = (FIRST_LETTER, 0u32, FIRST_BIAS, plain);
    while (done as usize) < letters.len() {
        let smallest = letters.iter().copied().filter(|&letter| letter >= next).min()?;
        delta = delta.checked_add((smallest - next).checked_mul(done + 1)?)?;
        next = smallest;
        for &letter in &letters {
            if letter < next {
                delta = delta.checked_add(1)?;
            }
            if letter != next {
                continue;
            }
            let (mut rest, mut step) = (delta, BASE);
            loop {
                let threshold = step.saturating_sub(bias).clamp(LEAST_THRESHOLD, MOST_THRESHOLD);
                if rest < threshold {
                    break;
                }
                code.push(digit(threshold + (rest - threshold) % (BASE - threshold)));
                rest = (rest - threshold) / (BASE - threshold);
                step += BASE;
            }
            code.push(digit(rest));
            bias = adapted(delta, done + 1, done == plain);
            delta = 0;
            done += 1;
        }
        delta += 1;
        next += 1;
    }
    Some(code)
}
