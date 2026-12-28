//! The function constants of a function that only SPIR-V has.
//!
//! Used by the Vulkan chip side, which makes such functions without the translation to OpenGL ES that
//! would have listed them. Uses the folder's `.metallib` and bitcode readers.
//!
//! Main parts, in order: `ShaderLibrary::listed_constants`.

use super::{air_metadata, bitcode, metallib, FunctionConstant, ShaderLibrary};

impl ShaderLibrary {
    /// The constants a game may set for a function of a compiled library; none when it cannot be read.
    pub fn listed_constants(&self, name: &str) -> Vec<FunctionConstant> {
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
