//! Looking things up in a PDF file's objects while drawing a page.
//!
//! Used by every part of `render`. Uses `pdf::parser` for the values and `pdf::filters`.
//!
//! Main parts, in order: `Dictionary` and `Book`.

use std::collections::HashMap;

use super::super::filters::{decode, Decoded};
use super::super::parser::{dict_lookup, follow, PdfObjectKey, PdfValue};

pub(super) type Dictionary = [(String, PdfValue)];

/// The objects of one file. Every look-up follows references.
#[derive(Clone, Copy)]
pub(super) struct Book<'a>(pub(super) &'a HashMap<PdfObjectKey, PdfValue>);

impl<'a> Book<'a> {
    pub(super) fn follow(self, value: &'a PdfValue) -> &'a PdfValue {
        follow(value, self.0)
    }

    /// The entry called `key`, or null.
    pub(super) fn get(self, entries: &'a Dictionary, key: &str) -> &'a PdfValue {
        dict_lookup(entries, key).map_or(&PdfValue::Null, |value| self.follow(value))
    }

    pub(super) fn number(self, value: &'a PdfValue) -> Option<f64> {
        match self.follow(value) {
            PdfValue::Integer(number) => Some(*number as f64),
            PdfValue::Real(number) => Some(*number),
            _ => None,
        }
    }

    pub(super) fn numbers(self, value: &'a PdfValue) -> Vec<f64> {
        let items = self.array(value).iter();
        items.map(|item| self.number(item).unwrap_or(0.0)).collect()
    }

    /// `N` numbers, or `fallback` when the value does not hold that many.
    pub(super) fn exactly<const COUNT: usize>(self, value: &'a PdfValue, fallback: [f64; COUNT]) -> [f64; COUNT] {
        self.numbers(value).try_into().unwrap_or(fallback)
    }

    pub(super) fn name(self, value: &'a PdfValue) -> &'a str {
        match self.follow(value) {
            PdfValue::Name(name) => name,
            _ => "",
        }
    }

    pub(super) fn array(self, value: &'a PdfValue) -> &'a [PdfValue] {
        match self.follow(value) {
            PdfValue::Array(items) => items,
            _ => &[],
        }
    }

    /// A dictionary's entries, or those of a stream's dictionary.
    pub(super) fn dictionary(self, value: &'a PdfValue) -> &'a Dictionary {
        match self.follow(value) {
            PdfValue::Dictionary(entries)
            | PdfValue::Stream {
                dictionary: entries, ..
            } => entries,
            _ => &[],
        }
    }

    /// A stream's dictionary and its bytes after their filters.
    pub(super) fn stream(self, value: &'a PdfValue) -> Option<(&'a Dictionary, Decoded)> {
        match self.follow(value) {
            PdfValue::Stream { dictionary, bytes } => Some((dictionary, decode(dictionary, bytes, self.0))),
            _ => None,
        }
    }
}
