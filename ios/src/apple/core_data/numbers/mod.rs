//! `NSNumberFormatter` with locale-aware decimal/grouping separators, currencies, and parsing.
//!
//! Used by `crate::apple::register` to register `NSFormatter` and `NSNumberFormatter`, and by sibling
//! `core_data::scanner` (via `locale_info`). Uses sibling `collections`, `dates`, and `string`,
//! plus `apple::shared::object`, `apple_objects::runtime`, and `loader::symbols`.
//!
//! Main parts, in order: submodule declarations and public re-exports for `locale`, `formatting`,
//! `parsing`, and `formatter` (`register`).

mod formatter;
mod formatter_extras;
mod formatting;
mod locale;
mod parsing;

#[cfg(test)]
mod numbers_tests;

pub use formatter::register;
pub use formatting::{
    format_amount, format_number, Amount, Settings, STYLE_CURRENCY, STYLE_CURRENCY_ACCOUNTING, STYLE_CURRENCY_ISO,
    STYLE_CURRENCY_PLURAL, STYLE_DECIMAL, STYLE_NONE, STYLE_ORDINAL, STYLE_PERCENT, STYLE_SCIENTIFIC, STYLE_SPELL_OUT,
};
pub use locale::{currency_digits, currency_symbol, locale_info, LocaleInfo};
pub use parsing::{parse_amount, parse_number};
