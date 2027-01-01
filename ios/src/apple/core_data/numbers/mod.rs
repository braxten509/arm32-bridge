//! `NSNumberFormatter` (separators, currencies, parsing) and `NSDecimal` arithmetic.
//!
//! Used by `crate::apple::register` to register `NSFormatter` and `NSNumberFormatter`, and by sibling
//! `core_data::scanner` (via `locale_info`). Uses sibling `collections`, `dates`, and `string`,
//! plus `apple::shared::object`, `apple_objects::runtime`, and `loader::symbols`.
//!
//! Main parts, in order: submodule declarations, public re-exports for `locale`, `formatting`,
//! and `parsing`, and `register` (the formatter classes and the `NSDecimal` family).

pub(crate) mod decimal;
mod decimal_functions;
mod decimal_number;
mod formatter;
mod formatter_extras;
pub mod formatting;
pub mod locale;
mod measurement;
pub mod measurement_formatter;
mod parsing;
mod quantity_formatters;
mod unit_table;
pub mod units;

#[cfg(feature = "own_tests")]
mod numbers_tests;

pub use formatting::group_digits_min;
pub use formatting::{
    format_amount, format_number, Amount, Settings, STYLE_CURRENCY, STYLE_CURRENCY_ACCOUNTING, STYLE_CURRENCY_ISO,
    STYLE_CURRENCY_PLURAL, STYLE_DECIMAL, STYLE_NONE, STYLE_ORDINAL, STYLE_PERCENT, STYLE_SCIENTIFIC, STYLE_SPELL_OUT,
};
pub use locale::locale_identifier;
pub use locale::{currency_digits, currency_symbol, locale_info, LocaleInfo};
pub use measurement_formatter::{format_unit_value, standalone_unit_label};
pub(crate) use parsing::{apply_pattern, parse_amount_prefix};
pub use parsing::{parse_amount, parse_number};
pub use units::{decode_double, encode_double};

/// Registers `NSFormatter`, `NSNumberFormatter`, the `NSDecimal*` functions, and `NSDecimalNumber`'s
/// arithmetic with its handler class.
pub fn register(registry: &mut crate::loader::symbols::Registry) {
    formatter::register(registry);
    decimal_functions::register(registry);
    decimal_number::register();
    units::register();
    measurement::register();
    quantity_formatters::register();
}
