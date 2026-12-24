//! Samplers written in shader source, such as `constexpr sampler s(filter::linear);`.
//!
//! They are packed into one number the same way Apple's compiler does it for finished libraries,
//! so the drawing code needs only one way to read them. Used by `msl_parser.rs` (program scope) and
//! `msl_statement_parser.rs` (inside functions). Uses the parser's token helpers.
//!
//! Main parts, in order: the packed layout, `Parser::parse_sampler`, and the option tables.

use super::msl_lexer::TokenKind;
use super::msl_parser::Parser;
use super::msl_types::{MslExpression, MslSampler};
use super::FIXED_SAMPLER_COUNTS_PIXELS;

/// First bit of each setting; the three sides, the filters and the levels come in rows.
const SIDE_SHIFTS: [(&str, u32); 3] = [("s_address", 0), ("t_address", 3), ("r_address", 6)];
const SIDE_BITS: u64 = 0b111;
const MAG_SHIFT: u32 = 9;
const MIN_SHIFT: u32 = 11;
const MIP_SHIFT: u32 = 13;
const FILTER_BITS: u64 = 0b11;
const COMPARE_SHIFT: u32 = 16;
const COMPARE_BITS: u64 = 0b1111;
const ANISOTROPY_SHIFT: u32 = 20;
const LOWEST_LEVEL_SHIFT: u32 = 24;
const HIGHEST_LEVEL_SHIFT: u32 = 40;
const HALF_BITS: u64 = 0xFFFF;
const HALF_INFINITY: u64 = 0x7C00;
/// Clamping to the edge on all sides, never passing a comparison, and every level.
const PLAIN_SETTINGS: u64 = 1 | 1 << 3 | 1 << 6 | 8 << COMPARE_SHIFT | HALF_INFINITY << HIGHEST_LEVEL_SHIFT;

/// How far to look for the word: `static constexpr constant metal::sampler` and some room.
const MOST_LEADING_WORDS: usize = 8;

impl Parser<'_> {
    /// Whether the next statement or declaration makes a sampler: the word, then a name for it.
    pub(super) fn looks_like_sampler(&self) -> bool {
        (0..MOST_LEADING_WORDS)
            .take_while(|&offset| matches!(self.peek_at(offset).kind, TokenKind::Ident(_) | TokenKind::ColonColon))
            .any(|offset| {
                matches!(&self.peek_at(offset).kind, TokenKind::Ident(word) if word == "sampler")
                    && matches!(self.peek_at(offset + 1).kind, TokenKind::Ident(_))
            })
    }

    /// Reads `constexpr sampler name(option, ...);`; an unknown option is an error.
    pub(super) fn parse_sampler(&mut self) -> Result<MslSampler, String> {
        while !self.at_eof() && !self.eat_ident("sampler") {
            self.advance();
        }
        let name = self.expect_ident()?;
        let mut settings = PLAIN_SETTINGS;
        let ending = if self.eat(&TokenKind::LParen) {
            Some(TokenKind::RParen)
        } else if self.eat(&TokenKind::LBrace) {
            Some(TokenKind::RBrace)
        } else {
            None
        };
        if let Some(ending) = ending {
            while !self.eat(&ending) {
                self.sampler_option(&mut settings)?;
                if !self.eat(&TokenKind::Comma) {
                    self.expect(&ending)?;
                    break;
                }
            }
        }
        self.expect(&TokenKind::Semicolon)?;
        Ok(MslSampler { name, settings })
    }

    /// Reads one option: `family::choice`, or `family(numbers)`.
    fn sampler_option(&mut self, settings: &mut u64) -> Result<(), String> {
        let mut family = self.expect_ident()?;
        while family == "metal" && self.eat(&TokenKind::ColonColon) {
            family = self.expect_ident()?;
        }
        if self.eat(&TokenKind::LParen) {
            let mut numbers = Vec::new();
            while !self.eat(&TokenKind::RParen) {
                let expression = self.parse_expression()?;
                numbers.push(plain_number(&expression).ok_or("a sampler setting is not a plain number")?);
                if !self.eat(&TokenKind::Comma) {
                    self.expect(&TokenKind::RParen)?;
                    break;
                }
            }
            return number_option(settings, &family, &numbers);
        }
        self.expect(&TokenKind::ColonColon)?;
        let choice = self.expect_ident()?;
        word_option(settings, &family, &choice)
            .ok_or_else(|| format!("sampler setting '{family}::{choice}' is not supported"))
    }
}

fn set(settings: &mut u64, shift: u32, bits: u64, value: u64) {
    *settings = *settings & !(bits << shift) | (value & bits) << shift;
}

fn number_option(settings: &mut u64, family: &str, numbers: &[f32]) -> Result<(), String> {
    match (family, numbers) {
        ("max_anisotropy", [most]) => set(settings, ANISOTROPY_SHIFT, COMPARE_BITS, (*most as u64).max(1) - 1),
        ("lod_clamp", [lowest, highest]) => {
            set(settings, LOWEST_LEVEL_SHIFT, HALF_BITS, half_bits(*lowest));
            set(settings, HIGHEST_LEVEL_SHIFT, HALF_BITS, half_bits(*highest));
        }
        _ => return Err(format!("sampler setting '{family}' is not supported")),
    }
    Ok(())
}

fn word_option(settings: &mut u64, family: &str, choice: &str) -> Option<()> {
    match family {
        "coord" => match choice {
            "pixel" => *settings |= FIXED_SAMPLER_COUNTS_PIXELS,
            "normalized" => *settings &= !FIXED_SAMPLER_COUNTS_PIXELS,
            _ => return None,
        },
        "address" | "s_address" | "t_address" | "r_address" => {
            let known = ["clamp_to_zero", "clamp_to_edge", "repeat", "mirrored_repeat"];
            let value = known.iter().position(|word| *word == choice)? as u64;
            for (side, shift) in SIDE_SHIFTS {
                if family == "address" || family == side {
                    set(settings, shift, SIDE_BITS, value);
                }
            }
        }
        "filter" | "mag_filter" | "min_filter" => {
            let value = ["nearest", "linear"].iter().position(|word| *word == choice)? as u64;
            if family != "min_filter" {
                set(settings, MAG_SHIFT, FILTER_BITS, value);
            }
            if family != "mag_filter" {
                set(settings, MIN_SHIFT, FILTER_BITS, value);
            }
        }
        "mip_filter" => {
            let value = ["none", "nearest", "linear"].iter().position(|word| *word == choice)?;
            set(settings, MIP_SHIFT, FILTER_BITS, value as u64);
        }
        "compare_func" => {
            let known = [
                "none",
                "less",
                "less_equal",
                "greater",
                "greater_equal",
                "equal",
                "not_equal",
                "always",
                "never",
            ];
            let value = known.iter().position(|word| *word == choice)?;
            // Without a comparison none passes.
            let never = known.len() - 1;
            let value = if value == 0 { never } else { value };
            set(settings, COMPARE_SHIFT, COMPARE_BITS, value as u64);
        }
        _ => return None,
    }
    Some(())
}

fn plain_number(expression: &MslExpression) -> Option<f32> {
    match expression {
        MslExpression::IntLiteral(text) | MslExpression::FloatLiteral(text) => {
            text.trim_end_matches(['f', 'F', 'h', 'H', 'u', 'U']).parse().ok()
        }
        _ => None,
    }
}

/// A level limit as a half float; levels are small and never negative.
fn half_bits(level: f32) -> u64 {
    const FRACTION_STEPS: f32 = 1024.0;
    const EXPONENT_BIAS: i32 = 15;
    if level <= 0.0 {
        return 0;
    }
    let exponent = level.log2().floor() as i32;
    if exponent > EXPONENT_BIAS {
        return HALF_INFINITY;
    }
    if exponent <= -EXPONENT_BIAS {
        return 0;
    }
    let fraction = (level / 2f32.powi(exponent) - 1.0) * FRACTION_STEPS;
    ((exponent + EXPONENT_BIAS) as u64) * FRACTION_STEPS as u64 + fraction.round() as u64
}
