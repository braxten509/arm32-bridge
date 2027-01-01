//! Parameters with default values, as in `half4 sample(sampler2D i, float2 p, float b = -0.475)`.
//!
//! Each way of leaving arguments out becomes a function of its own, which calls the full one with
//! the default written out. Used by `msl_parser.rs` after reading a program. Uses `msl_types`.
//!
//! Main part: `add_shorter_functions`.

use super::msl_types::{MslExpression, MslFunction, MslProgram, MslStatement};

/// Adds a function for each number of arguments a call may leave out.
pub(super) fn add_shorter_functions(program: &mut MslProgram) {
    let mut shorter = Vec::new();
    for function in &program.functions {
        let parameters = &function.parameters;
        let defaulted = parameters.iter().rev();
        let defaulted = defaulted
            .take_while(|parameter| parameter.default_value.is_some())
            .count();
        for given in parameters.len() - defaulted..parameters.len() {
            let named = parameters[..given].iter().map(|parameter| parameter.name.clone());
            let defaults = parameters[given..]
                .iter()
                .filter_map(|parameter| parameter.default_value.clone());
            let call = MslExpression::Call {
                callee: function.name.clone(),
                template_arguments: Vec::new(),
                arguments: named.map(MslExpression::Ident).chain(defaults).collect(),
            };
            let body = match function.return_type.name.as_str() {
                "void" => MslStatement::Expression(call),
                _ => MslStatement::Return(Some(call)),
            };
            shorter.push(MslFunction {
                parameters: parameters[..given].to_vec(),
                body: vec![body],
                ..function.clone()
            });
        }
    }
    program.functions.extend(shorter);
}
