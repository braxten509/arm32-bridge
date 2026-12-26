//! Top-level recursive-descent parser for Metal Shading Language (MSL) declarations and types.
//!
//! Used by `compile_msl` in `metal_shaders/mod.rs` to parse structs, enums, type aliases, global
//! constants, and function signatures into an `MslProgram`, delegating statements and expressions
//! to `msl_statement_parser.rs` and `[[...]]` lists to `msl_attributes.rs`. Uses `msl_lexer`, `msl_types` and `glsl_shapes`.
//!
//! Main parts, in order: nesting limit and `Parser` cursor state, `parse_program`, cursor
//! helpers, top-level `struct`/`using`/`typedef`/`enum`/function parsers, and type parsers.

use std::collections::HashMap;

use super::glsl_shapes::{Shape, TextureShape};
use super::msl_lexer::{Token, TokenKind};
use super::msl_types::{
    AddressSpace, MslExpression, MslField, MslFunction, MslGlobal, MslParameter, MslProgram, MslStruct, MslType,
};
use super::ShaderStage;

/// Deepest nesting of statements and expressions that is followed, to keep the stack safe.
const MAX_DEPTH: usize = 96;

/// Stateful token cursor shared between top-level and statement/expression MSL parsers.
pub(crate) struct Parser<'a> {
    pub(super) tokens: &'a [Token],
    pub(super) cursor: usize,
    pub(super) known_types: Vec<String>,
    /// Enum members and integer `constant`s, which attribute indices may name.
    pub(super) constants: HashMap<String, i64>,
    depth: usize,
}

/// Parses a slice of MSL tokens into an `MslProgram`.
pub(crate) fn parse_program(tokens: &[Token]) -> Result<MslProgram, String> {
    let mut parser = Parser {
        tokens,
        cursor: 0,
        known_types: Vec::new(),
        constants: HashMap::new(),
        depth: 0,
    };
    let mut program = MslProgram::default();

    while !parser.at_eof() {
        if parser.eat(&TokenKind::Semicolon) {
            continue;
        }
        if parser.peek_ident("using") {
            parser.parse_using(&mut program)?;
            continue;
        }
        if parser.peek_ident("typedef") {
            parser.parse_typedef(&mut program)?;
            continue;
        }
        if parser.peek_ident("struct") {
            parser.parse_struct_item(&mut program)?;
            continue;
        }
        if parser.looks_like_sampler() {
            let sampler = parser.parse_sampler()?;
            program.samplers.push(sampler);
            continue;
        }
        if parser.peek_ident("enum") {
            parser.parse_enum(&mut program)?;
            parser.eat(&TokenKind::Semicolon);
            continue;
        }
        parser.parse_top_level_item(&mut program)?;
    }

    Ok(program)
}

impl<'a> Parser<'a> {
    pub(super) fn peek(&self) -> &Token {
        self.tokens
            .get(self.cursor)
            .unwrap_or_else(|| self.tokens.last().unwrap())
    }

    pub(super) fn peek_at(&self, offset: usize) -> &Token {
        self.tokens
            .get(self.cursor + offset)
            .unwrap_or_else(|| self.tokens.last().unwrap())
    }

    pub(super) fn at_eof(&self) -> bool {
        matches!(self.peek().kind, TokenKind::Eof)
    }

    pub(super) fn advance(&mut self) -> &Token {
        let token = self
            .tokens
            .get(self.cursor)
            .unwrap_or_else(|| self.tokens.last().unwrap());
        if self.cursor + 1 < self.tokens.len() {
            self.cursor += 1;
        }
        token
    }

    pub(super) fn eat(&mut self, expected: &TokenKind) -> bool {
        if &self.peek().kind == expected {
            self.advance();
            true
        } else {
            false
        }
    }

    pub(super) fn expect(&mut self, expected: &TokenKind) -> Result<(), String> {
        if self.eat(expected) {
            Ok(())
        } else {
            Err(format!(
                "expected {:?} at line {}, found {:?}",
                expected,
                self.peek().line,
                self.peek().kind
            ))
        }
    }

    pub(super) fn peek_ident(&self, expected: &str) -> bool {
        matches!(&self.peek().kind, TokenKind::Ident(name) if name == expected)
    }

    pub(super) fn eat_ident(&mut self, expected: &str) -> bool {
        if self.peek_ident(expected) {
            self.advance();
            true
        } else {
            false
        }
    }

    pub(super) fn expect_ident(&mut self) -> Result<String, String> {
        match self.peek().kind.clone() {
            TokenKind::Ident(name) => {
                self.advance();
                Ok(name)
            }
            other => Err(format!(
                "expected identifier at line {}, found {:?}",
                self.peek().line,
                other
            )),
        }
    }

    pub(super) fn is_known_type_name(&self, name: &str) -> bool {
        let stripped = name
            .strip_prefix("metal::")
            .or_else(|| name.strip_prefix("simd::"))
            .unwrap_or(name);
        Shape::parse(stripped).is_some()
            || TextureShape::parse(stripped, &[]).is_some()
            || matches!(stripped, "void" | "sampler" | "auto")
            || self.known_types.iter().any(|known| known == stripped)
    }

    /// Consumes the `[` of an array size, but not the `[[` that opens an attribute.
    fn eat_array_bracket(&mut self) -> bool {
        !matches!(self.peek_at(1).kind, TokenKind::LBracket) && self.eat(&TokenKind::LBracket)
    }

    /// Counts one level of nesting; pair with `leave`.
    pub(super) fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(format!("MSL nests too deeply at line {}", self.peek().line));
        }
        Ok(())
    }

    pub(super) fn leave(&mut self) {
        self.depth -= 1;
    }

    pub(super) fn parse_type(&mut self) -> Result<MslType, String> {
        self.skip_leading_qualifiers();
        let mut name = self.expect_ident()?;
        while self.eat(&TokenKind::ColonColon) {
            let segment = self.expect_ident()?;
            name.push_str("::");
            name.push_str(&segment);
        }
        if name == "unsigned" {
            if let TokenKind::Ident(next_word) = self.peek().kind.clone() {
                if matches!(next_word.as_str(), "int" | "short" | "char" | "long") {
                    self.advance();
                    name = format!("u{next_word}");
                }
            }
        }
        let mut template_arguments = Vec::new();
        if self.eat(&TokenKind::Less) {
            let mut depth = 1usize;
            let mut current = String::new();
            while !self.at_eof() && depth > 0 {
                match self.advance().kind.clone() {
                    TokenKind::Less => {
                        depth += 1;
                        current.push('<');
                    }
                    TokenKind::Greater => {
                        depth -= 1;
                        if depth == 0 {
                            if !current.trim().is_empty() {
                                template_arguments.push(current.trim().to_string());
                            }
                        } else {
                            current.push('>');
                        }
                    }
                    TokenKind::Comma if depth == 1 => {
                        template_arguments.push(current.trim().to_string());
                        current.clear();
                    }
                    TokenKind::Ident(word) => current.push_str(&word),
                    TokenKind::ColonColon => current.push_str("::"),
                    TokenKind::IntLiteral(digits) => current.push_str(&digits),
                    _ => {}
                }
            }
        }
        self.skip_leading_qualifiers();
        let mut is_pointer = false;
        let mut is_reference = false;
        while self.eat(&TokenKind::Star) || self.eat(&TokenKind::Amp) {
            if matches!(self.tokens[self.cursor - 1].kind, TokenKind::Star) {
                is_pointer = true;
            } else {
                is_reference = true;
            }
            self.skip_leading_qualifiers();
        }
        Ok(MslType {
            name,
            template_arguments,
            is_pointer,
            is_reference,
            array_length: None,
        })
    }

    pub(super) fn read_bracket_text(&mut self) -> Result<String, String> {
        let mut text = String::new();
        let mut depth = 1usize;
        while !self.at_eof() && depth > 0 {
            match self.advance().kind.clone() {
                TokenKind::LBracket => {
                    depth += 1;
                    text.push('[');
                }
                TokenKind::RBracket => {
                    depth -= 1;
                    if depth > 0 {
                        text.push(']');
                    }
                }
                TokenKind::Ident(word) | TokenKind::IntLiteral(word) | TokenKind::FloatLiteral(word) => {
                    text.push_str(&word);
                }
                TokenKind::Plus => text.push('+'),
                TokenKind::Minus => text.push('-'),
                TokenKind::Star => text.push('*'),
                TokenKind::Slash => text.push('/'),
                _ => {}
            }
        }
        Ok(text)
    }

    fn parse_using(&mut self, program: &mut MslProgram) -> Result<(), String> {
        self.advance();
        if self.eat_ident("namespace") {
            while !self.at_eof() && !self.eat(&TokenKind::Semicolon) {
                self.advance();
            }
            return Ok(());
        }
        let alias = self.expect_ident()?;
        if self.eat(&TokenKind::Assign) {
            let target = self.parse_type()?;
            self.known_types.push(alias.clone());
            program.type_aliases.insert(alias, target);
        }
        self.eat(&TokenKind::Semicolon);
        Ok(())
    }

    fn parse_typedef(&mut self, program: &mut MslProgram) -> Result<(), String> {
        self.advance();
        // `typedef struct { ... } Name;` and the same with `enum` declare the type in place.
        let braced =
            matches!(self.peek_at(1).kind, TokenKind::LBrace) || matches!(self.peek_at(2).kind, TokenKind::LBrace);
        if self.peek_ident("struct") && braced {
            self.advance();
            let tag = self.parse_optional_name();
            let fields = self.parse_struct_body()?;
            let name = self.expect_ident()?;
            self.expect(&TokenKind::Semicolon)?;
            self.declare_struct(program, name.clone(), fields);
            if let Some(tag) = tag {
                self.declare_alias(program, tag, plain_type(&name));
            }
            return Ok(());
        }
        if self.peek_ident("enum") {
            self.parse_enum(program)?;
            let name = self.expect_ident()?;
            self.expect(&TokenKind::Semicolon)?;
            self.declare_alias(program, name, plain_type("int"));
            return Ok(());
        }
        let target = self.parse_type()?;
        let alias = self.expect_ident()?;
        self.expect(&TokenKind::Semicolon)?;
        self.declare_alias(program, alias, target);
        Ok(())
    }

    fn declare_alias(&mut self, program: &mut MslProgram, alias: String, target: MslType) {
        // `typedef struct Name Name;` must not become an alias of itself.
        if alias != target.name {
            self.known_types.push(alias.clone());
            program.type_aliases.insert(alias, target);
        }
    }

    fn declare_struct(&mut self, program: &mut MslProgram, name: String, fields: Vec<MslField>) {
        self.known_types.push(name.clone());
        program.structs.push(MslStruct { name, fields });
    }

    fn parse_optional_name(&mut self) -> Option<String> {
        match self.peek().kind.clone() {
            TokenKind::Ident(name) => {
                self.advance();
                Some(name)
            }
            _ => None,
        }
    }

    /// Records each member as an integer constant and the enum's name as `int`.
    fn parse_enum(&mut self, program: &mut MslProgram) -> Result<(), String> {
        self.advance();
        let _ = self.eat_ident("class") || self.eat_ident("struct");
        let name = self.parse_optional_name();
        if let Some(name) = &name {
            self.declare_alias(program, name.clone(), plain_type("int"));
        }
        if self.eat(&TokenKind::Colon) {
            self.parse_type()?;
        }
        if !self.eat(&TokenKind::LBrace) {
            return Ok(());
        }
        let mut next_value = 0i64;
        while !self.at_eof() && !self.eat(&TokenKind::RBrace) {
            let member = self.expect_ident()?;
            if self.eat(&TokenKind::Assign) {
                let expression = self.parse_expression()?;
                next_value = self
                    .constant_value(&expression)
                    .ok_or_else(|| format!("enum member '{member}' is not a plain constant"))?;
            }
            let scoped = name.iter().map(|name| format!("{name}::{member}"));
            for full in scoped.chain([member.clone()]) {
                self.constants.insert(full.clone(), next_value);
                program.globals.push(MslGlobal {
                    value_type: plain_type("int"),
                    name: full,
                    initializer: Some(MslExpression::IntLiteral(next_value.to_string())),
                });
            }
            next_value = next_value.wrapping_add(1);
            if !self.eat(&TokenKind::Comma) {
                self.expect(&TokenKind::RBrace)?;
                break;
            }
        }
        Ok(())
    }

    /// Evaluates the simple integer constants used for enum values and attribute indices.
    fn constant_value(&self, expression: &MslExpression) -> Option<i64> {
        match expression {
            MslExpression::IntLiteral(text) => {
                let digits = text.trim_end_matches(['u', 'U', 'l', 'L']);
                match digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")) {
                    Some(hex) => i64::from_str_radix(hex, 16).ok(),
                    None => digits.parse().ok(),
                }
            }
            MslExpression::Ident(name) => self.constants.get(name).copied(),
            MslExpression::Binary { operator, left, right } => {
                let (left, right) = (self.constant_value(left)?, self.constant_value(right)?);
                match operator.as_str() {
                    "+" => left.checked_add(right),
                    "-" => left.checked_sub(right),
                    "*" => left.checked_mul(right),
                    "<<" => left.checked_shl(u32::try_from(right).ok()?),
                    "|" => Some(left | right),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn parse_struct_item(&mut self, program: &mut MslProgram) -> Result<(), String> {
        self.advance();
        let name = self.expect_ident()?;
        if self.eat(&TokenKind::Semicolon) {
            return Ok(());
        }
        let fields = self.parse_struct_body()?;
        self.eat(&TokenKind::Semicolon);
        self.declare_struct(program, name, fields);
        Ok(())
    }

    fn parse_struct_body(&mut self) -> Result<Vec<MslField>, String> {
        self.expect(&TokenKind::LBrace)?;
        let mut fields = Vec::new();
        while !self.at_eof() && !self.eat(&TokenKind::RBrace) {
            if self.eat(&TokenKind::Semicolon) {
                continue;
            }
            self.skip_leading_qualifiers();
            let field_type = self.parse_type()?;
            loop {
                let mut declared = field_type.clone();
                let name = self.expect_ident()?;
                if self.eat_array_bracket() {
                    declared.array_length = Some(self.read_bracket_text()?);
                }
                let attributes = self.parse_attributes()?;
                fields.push(MslField {
                    field_type: declared,
                    name,
                    attributes,
                });
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::Semicolon)?;
        }
        Ok(fields)
    }

    fn parse_top_level_item(&mut self, program: &mut MslProgram) -> Result<(), String> {
        let mut stage: Option<ShaderStage> = None;
        loop {
            if self.eat_ident("vertex") {
                stage = Some(ShaderStage::Vertex);
            } else if self.eat_ident("fragment") {
                stage = Some(ShaderStage::Fragment);
            } else if self.eat_ident("kernel") {
                stage = Some(ShaderStage::Compute);
            } else if self.eat_ident("inline")
                || self.eat_ident("static")
                || self.eat_ident("constexpr")
                || self.eat_ident("constant")
                || self.eat_ident("const")
                || self.eat_ident("device")
                || self.eat_ident("thread")
                || self.eat_ident("threadgroup")
            {
                // Accepted leading qualifiers.
            } else {
                break;
            }
        }

        let mut item_type = self.parse_type()?;
        let name = self.expect_ident()?;

        if self.eat(&TokenKind::LParen) {
            let mut parameters = Vec::new();
            while !self.at_eof() && !self.eat(&TokenKind::RParen) {
                let parameter = self.parse_parameter()?;
                parameters.push(parameter);
                if !self.eat(&TokenKind::Comma) {
                    self.expect(&TokenKind::RParen)?;
                    break;
                }
            }
            let _trailing_attributes = self.parse_attributes()?;
            if self.eat(&TokenKind::Semicolon) {
                return Ok(());
            }
            let body = self.parse_block_statements()?;
            program.functions.push(MslFunction {
                stage,
                return_type: item_type,
                name,
                parameters,
                body,
            });
            return Ok(());
        }

        if self.eat_array_bracket() {
            item_type.array_length = Some(self.read_bracket_text()?);
        }
        let initializer = if self.eat(&TokenKind::Assign) || self.peek().kind == TokenKind::LBrace {
            Some(self.parse_expression()?)
        } else {
            None
        };
        self.expect(&TokenKind::Semicolon)?;
        size_from_list(&mut item_type.array_length, initializer.as_ref());
        if let Some(value) = initializer.as_ref().and_then(|value| self.constant_value(value)) {
            self.constants.insert(name.clone(), value);
        }
        if let Some(MslExpression::InitializerList(items)) = &initializer {
            for (place, item) in items.iter().enumerate() {
                if let Some(value) = self.constant_value(item) {
                    self.constants.insert(format!("{name}[{place}]"), value);
                }
            }
        }
        program.globals.push(MslGlobal {
            value_type: item_type,
            name,
            initializer,
        });
        Ok(())
    }

    fn parse_parameter(&mut self) -> Result<MslParameter, String> {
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
            } else if !self.eat_ident("volatile") {
                break;
            }
        }
        let mut parameter_type = self.parse_type()?;
        let name = match self.peek().kind.clone() {
            TokenKind::Ident(ident) => {
                self.advance();
                ident
            }
            _ => "unnamed_parameter".to_string(),
        };
        if self.eat_array_bracket() {
            parameter_type.array_length = Some(self.read_bracket_text()?);
        }
        let attributes = self.parse_attributes()?;
        Ok(MslParameter {
            address_space,
            parameter_type,
            name,
            attributes,
            is_const,
        })
    }

    fn skip_leading_qualifiers(&mut self) {
        while self.eat_ident("const")
            || self.eat_ident("constexpr")
            || self.eat_ident("static")
            || self.eat_ident("constant")
            || self.eat_ident("device")
            || self.eat_ident("thread")
            || self.eat_ident("threadgroup")
        {}
    }
}

/// Gives an array declared with `[]` the length of its braced list.
pub(super) fn size_from_list(array_length: &mut Option<String>, initializer: Option<&MslExpression>) {
    if let (Some(length), Some(MslExpression::InitializerList(items))) = (array_length, initializer) {
        if length.is_empty() {
            *length = items.len().to_string();
        }
    }
}

/// A type that is only a name.
fn plain_type(name: &str) -> MslType {
    MslType {
        name: name.to_string(),
        template_arguments: Vec::new(),
        is_pointer: false,
        is_reference: false,
        array_length: None,
    }
}
