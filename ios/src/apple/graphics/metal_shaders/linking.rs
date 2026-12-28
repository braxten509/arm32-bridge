//! What linking functions from several libraries needs: each function's number and its signature.
//!
//! Used by `msl_tables` and `graphics::metal::newer` (function tables and stitched libraries). Uses
//! `msl_lexer`, `msl_parser` and `msl_types`.
//!
//! Main parts, in order: `function_number`, a table's header, `Signature` and `signatures`.

use std::sync::{Mutex, PoisonError};

use super::msl_types::{AddressSpace, MslType};
use super::{msl_lexer, msl_parser, ConstantValues};

/// Bytes before a table's first entry, a place every buffer may be bound at.
///
/// The last four of them hold the number of entries, which shaders read for the table's size.
pub const TABLE_HEADER_BYTES: usize = 256;

/// Every function name a table has been given, in the order first seen.
static NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The number a function table holds for this function; never 0, which stands for an empty place.
pub fn function_number(name: &str) -> u32 {
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    let place = match names.iter().position(|known| known == name) {
        Some(place) => place,
        None => {
            names.push(name.to_string());
            names.len() - 1
        }
    };
    place as u32 + 1
}

/// A function's types as Metal source writes them.
#[derive(Clone, Debug)]
pub struct Signature {
    pub name: String,
    pub return_type: String,
    pub parameters: Vec<String>,
}

/// The signatures of the functions of a preprocessed source that are no entry points.
pub fn signatures(source: &str) -> Vec<Signature> {
    let Ok(program) =
        msl_lexer::tokenize(source).and_then(|tokens| msl_parser::parse_program(&tokens, &ConstantValues::default()))
    else {
        return Vec::new();
    };
    let functions = program.functions.iter().filter(|function| function.stage.is_none());
    functions
        .map(|function| Signature {
            name: function.name.clone(),
            return_type: type_text(&function.return_type, ""),
            parameters: function
                .parameters
                .iter()
                .map(|parameter| {
                    let space = match parameter.address_space {
                        AddressSpace::Constant => "constant ",
                        AddressSpace::Device => "device ",
                        AddressSpace::Threadgroup => "threadgroup ",
                        AddressSpace::Thread => "thread ",
                        AddressSpace::None => "",
                    };
                    let constness = if parameter.is_const { "const " } else { "" };
                    type_text(&parameter.parameter_type, &format!("{space}{constness}"))
                })
                .collect(),
        })
        .collect()
}

fn type_text(declared: &MslType, start: &str) -> String {
    let mut text = format!("{start}{}", declared.name);
    if !declared.template_arguments.is_empty() {
        text.push_str(&format!("<{}>", declared.template_arguments.join(",")));
    }
    if declared.is_pointer {
        text.push('*');
    }
    if declared.is_reference {
        text.push('&');
    }
    text
}
