//! The function constants of a function that only SPIR-V has.
//!
//! Used by the Vulkan chip side, which makes such functions without the translation to OpenGL ES that
//! would have listed them. Uses the folder's `.metallib`, bitcode and text readers.
//!
//! Main parts, in order: `ShaderLibrary::listed_constants`, then the constants a text declares.

use super::{air_metadata, bitcode, metallib, msl_lexer, msl_parser, ConstantValues, FunctionConstant, ShaderLibrary};

impl ShaderLibrary {
    /// The constants a game may set for a function; none when it cannot be read.
    pub fn listed_constants(&self, name: &str) -> Vec<FunctionConstant> {
        if let Some(source) = self.source.as_deref() {
            return text_constants(source);
        }
        let Some(code) = self.function_bitcode(name) else {
            return Vec::new();
        };
        let read = metallib::unwrap_bitcode(&code).and_then(bitcode::decode_bitcode);
        read.map(|module| {
            air_metadata::function_constants(&module)
                .into_iter()
                .map(|(_, constant)| constant)
                .collect()
        })
        .unwrap_or_default()
    }
}

/// The constants a text declares, which is every constant any of its functions may take.
fn text_constants(source: &str) -> Vec<FunctionConstant> {
    let read =
        msl_lexer::tokenize(source).and_then(|tokens| msl_parser::parse_program(&tokens, &ConstantValues::default()));
    read.map(|program| {
        program
            .constants
            .into_iter()
            .map(|declared| declared.constant)
            .collect()
    })
    .unwrap_or_default()
}
