//! Parsing of one MSL function: its parameters, their qualifiers and defaults, and its body.
//!
//! Used by `msl_parser.rs` and `msl_templates.rs`. Uses `msl_parser`'s cursor,
//! `msl_statement_parser`, `msl_attributes` and `msl_types`.

use super::msl_lexer::TokenKind;
use super::msl_parser::Parser;
use super::msl_types::{AddressSpace, MslFunction, MslParameter, MslType};
use super::ShaderStage;

impl Parser<'_> {
    /// Reads a function's parameters and body; `None` when only its shape is told.
    pub(super) fn parse_function(
        &mut self,
        stage: Option<ShaderStage>,
        return_type: MslType,
        name: String,
    ) -> Result<Option<MslFunction>, String> {
        self.expect(&TokenKind::LParen)?;
        let mut parameters = Vec::new();
        while !self.at_eof() && !self.eat(&TokenKind::RParen) {
            parameters.push(self.parse_parameter()?);
            if !self.eat(&TokenKind::Comma) {
                self.expect(&TokenKind::RParen)?;
                break;
            }
        }
        self.parse_attributes()?;
        self.skip_plain_words();
        if self.eat(&TokenKind::Semicolon) {
            return Ok(None);
        }
        self.local_types.clear();
        let body = self.parse_block_statements()?;
        let computed_types = std::mem::take(&mut self.local_types);
        for (declared, _) in &computed_types {
            self.known_types.remove(declared);
        }
        Ok(Some(MslFunction {
            stage,
            template_parameters: Vec::new(),
            computed_types,
            return_type,
            name,
            parameters,
            body,
        }))
    }

    /// Reads the address space and `const` that stand before a type.
    pub(super) fn parse_qualifiers(&mut self) -> (AddressSpace, bool) {
        let mut address_space = AddressSpace::None;
        let mut is_const = false;
        loop {
            if self.eat_ident("constant") {
                address_space = AddressSpace::Constant;
            } else if self.eat_ident("device") {
                address_space = AddressSpace::Device;
            } else if self.eat_ident("thread") {
                address_space = AddressSpace::Thread;
            } else if self.eat_ident("threadgroup") {
                address_space = AddressSpace::Threadgroup;
            } else if self.eat_ident("const") {
                is_const = true;
            } else if !(self.eat_ident("volatile") || self.eat_ident("typename")) {
                break;
            }
        }
        (address_space, is_const)
    }

    fn parse_parameter(&mut self) -> Result<MslParameter, String> {
        let (address_space, mut is_const) = self.parse_qualifiers();
        // `float const& x` says the same as `const float& x`.
        let start = self.cursor;
        let mut parameter_type = self.parse_type()?;
        let words = self.tokens[start..self.cursor].iter().rev();
        let mut words = words.skip_while(|token| !matches!(token.kind, TokenKind::Star | TokenKind::Amp));
        is_const |= words.any(|token| matches!(&token.kind, TokenKind::Ident(word) if word == "const"));
        self.skip_leading_marks();
        let name = match self.peek().kind {
            TokenKind::Ident(_) | TokenKind::LParen => self.parse_declared_name(&mut parameter_type)?,
            _ => "unnamed_parameter".to_string(),
        };
        let attributes = self.parse_attributes()?;
        let default_value = match self.eat(&TokenKind::Assign) {
            true => Some(self.parse_expression()?),
            false => None,
        };
        Ok(MslParameter {
            address_space,
            parameter_type,
            name,
            attributes,
            is_const,
            default_value,
        })
    }
}
