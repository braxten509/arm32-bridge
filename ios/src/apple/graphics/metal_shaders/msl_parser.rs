//! Top-level recursive-descent parser for Metal Shading Language (MSL) declarations and types.
//!
//! Used by `compile_msl` in `metal_shaders/mod.rs` to parse structs, enums, type aliases, global
//! constants, and function signatures into an `MslProgram`, delegating statements and expressions
//! to `msl_statement_parser.rs`, `[[...]]` lists to `msl_attributes.rs` and constants to
//! `msl_constants.rs`. Uses `msl_lexer`, `msl_types` and `glsl_shapes`.
//!
//! Main parts, in order: nesting limit and `Parser` cursor state, `parse_program`, cursor
//! helpers, top-level `struct`/`using`/`typedef`/`enum`/function parsers, and type parsers.

use std::collections::{HashMap, HashSet};

use super::glsl_shapes::{Shape, TextureShape};
use super::msl_lexer::{Token, TokenKind};
use super::msl_types::{
    AddressSpace, MslExpression, MslField, MslFunction, MslGlobal, MslParameter, MslProgram, MslStruct, MslType,
};
use super::{ConstantValues, ShaderStage};

/// Deepest nesting of statements and expressions that is followed, to keep the stack safe.
const MAX_DEPTH: usize = 96;

/// Stateful token cursor shared between top-level and statement/expression MSL parsers.
pub(crate) struct Parser<'a> {
    pub(super) tokens: &'a [Token],
    pub(super) cursor: usize,
    pub(super) known_types: HashSet<String>,
    /// Enum members and integer `constant`s, which attribute indices may name.
    pub(super) constants: HashMap<String, i64>,
    /// What the game gave for the function constants.
    pub(super) given: &'a ConstantValues,
    depth: usize,
}

/// Parses a slice of MSL tokens into an `MslProgram`, with the constants the game gives.
/// One expression written as text, such as a template's number or an array's length.
pub(super) fn expression_from_text(text: &str) -> Option<MslExpression> {
    let tokens = super::msl_lexer::tokenize(text).ok()?;
    let mut parser = Parser {
        tokens: &tokens,
        cursor: 0,
        known_types: HashSet::new(),
        constants: HashMap::new(),
        given: &ConstantValues::default(),
        depth: 0,
    };
    let read = parser.parse_expression().ok()?;
    parser.at_eof().then_some(read)
}

pub(crate) fn parse_program(tokens: &[Token], given: &ConstantValues) -> Result<MslProgram, String> {
    let mut parser = Parser {
        tokens,
        cursor: 0,
        known_types: HashSet::new(),
        constants: HashMap::new(),
        given,
        depth: 0,
    };
    let mut program = MslProgram::default();

    let mut first_failure = None;
    while !parser.at_eof() {
        let start = parser.cursor;
        if let Err(reason) = parser.parse_item(&mut program) {
            // One item that can't be read must not take the others with it.
            crate::log!("Metal shader source: a part left out: {reason}");
            first_failure.get_or_insert(reason);
            parser.cursor = start;
            parser.reset_depth();
            parser.skip_item();
        }
    }
    match first_failure {
        Some(reason) if program.functions.is_empty() => Err(reason),
        _ => Ok(program),
    }
}

impl<'a> Parser<'a> {
    /// Reads the next declaration of the file.
    fn parse_item(&mut self, program: &mut MslProgram) -> Result<(), String> {
        if self.eat(&TokenKind::Semicolon) {
            return Ok(());
        }
        if self.peek_ident("static_assert") || self.peek().kind == TokenKind::Text {
            self.skip_item();
            return Ok(());
        }
        if self.peek_ident("template") {
            self.parse_template(program);
            return Ok(());
        }
        if self.peek_ident("using") {
            return self.parse_using(program);
        }
        if self.peek_ident("typedef") {
            return self.parse_typedef(program);
        }
        if self.peek_ident("struct") {
            return self.parse_struct_item(program);
        }
        if self.looks_like_sampler() {
            let sampler = self.parse_sampler()?;
            program.samplers.push(sampler);
            return Ok(());
        }
        if self.peek_ident("enum") {
            self.parse_enum(program)?;
            self.eat(&TokenKind::Semicolon);
            return Ok(());
        }
        self.parse_function_or_global(program)
    }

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
            || matches!(
                stripped,
                "void"
                    | "sampler"
                    | "auto"
                    | "vec"
                    | "matrix"
                    | "array"
                    | "spvUnsafeArray"
                    | "atomic"
                    | "atomic_uint"
                    | "atomic_int"
                    | "atomic_bool"
                    | "atomic_float"
                    | "gradient2d"
                    | "gradientcube"
                    | "gradient3d"
            )
            || self.known_types.contains(stripped)
    }

    /// Counts one level of nesting; pair with `leave`.
    pub(super) fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(format!("MSL nests too deeply at line {}", self.peek().line));
        }
        Ok(())
    }

    /// Forgets the nesting of something the parser gave up on.
    pub(super) fn reset_depth(&mut self) {
        self.depth = 0;
    }

    pub(super) fn leave(&mut self) {
        self.depth -= 1;
    }

    fn parse_using(&mut self, program: &mut MslProgram) -> Result<(), String> {
        self.advance();
        if self.eat_ident("namespace") {
            while !self.at_eof() && !self.eat(&TokenKind::Semicolon) {
                self.advance();
            }
            return Ok(());
        }
        let mut full = self.expect_ident()?;
        if self.peek().kind == TokenKind::ColonColon {
            let mut imported = full.clone();
            while self.eat(&TokenKind::ColonColon) {
                imported = self.expect_ident()?;
                full.push_str("::");
                full.push_str(&imported);
            }
            if !self.is_known_type_name(&imported) && self.is_known_type_name(&full) {
                self.declare_alias(program, imported, MslType::plain(&full));
            }
            self.eat(&TokenKind::Semicolon);
            return Ok(());
        }
        if self.eat(&TokenKind::Assign) {
            let target = self.parse_type()?;
            if self.peek().kind == TokenKind::LParen {
                self.parse_function_type(program, &full, &target);
            }
            self.known_types.insert(full.clone());
            program.type_aliases.insert(full, target);
        }
        self.eat(&TokenKind::Semicolon);
        Ok(())
    }

    /// Keeps the parameters of `using F = float(float2);`; what cannot be read is left alone.
    fn parse_function_type(&mut self, program: &mut MslProgram, alias: &str, result: &MslType) {
        let start = self.cursor;
        self.advance();
        let mut types = vec![result.clone()];
        while self.peek().kind != TokenKind::RParen && !self.at_eof() {
            self.parse_qualifiers();
            let Ok(parameter) = self.parse_type() else {
                self.cursor = start;
                return;
            };
            types.push(parameter);
            // A parameter's name may be given, and says nothing.
            while !matches!(self.peek().kind, TokenKind::Comma | TokenKind::RParen) && !self.at_eof() {
                self.advance();
            }
            self.eat(&TokenKind::Comma);
        }
        self.advance();
        program.function_types.insert(alias.to_string(), types);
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
                self.declare_alias(program, tag, MslType::plain(&name));
            }
            return Ok(());
        }
        if self.peek_ident("enum") {
            self.parse_enum(program)?;
            let name = self.expect_ident()?;
            self.expect(&TokenKind::Semicolon)?;
            self.declare_alias(program, name, MslType::plain("int"));
            return Ok(());
        }
        let mut target = self.parse_type()?;
        let alias = self.parse_declared_name(&mut target)?;
        self.expect(&TokenKind::Semicolon)?;
        self.declare_alias(program, alias, target);
        Ok(())
    }

    fn declare_alias(&mut self, program: &mut MslProgram, alias: String, target: MslType) {
        // `typedef struct Name Name;` must not become an alias of itself.
        if alias != target.name {
            self.known_types.insert(alias.clone());
            program.type_aliases.insert(alias, target);
        }
    }

    pub(super) fn declare_struct(&mut self, program: &mut MslProgram, name: String, fields: Vec<MslField>) {
        self.known_types.insert(name.clone());
        program.structs.push(MslStruct {
            name,
            template_parameters: Vec::new(),
            template_defaults: Vec::new(),
            fields,
        });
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
            self.declare_alias(program, name.clone(), MslType::plain("int"));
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
                    value_type: MslType::plain("int"),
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

    fn parse_struct_item(&mut self, program: &mut MslProgram) -> Result<(), String> {
        self.advance();
        let name = self.expect_ident()?;
        if self.eat(&TokenKind::Semicolon) {
            return Ok(());
        }
        let start = self.cursor;
        match self.parse_struct_body() {
            Ok(fields) => self.declare_struct(program, name, fields),
            Err(reason) => {
                // It matters only if a function that is translated uses it.
                self.cursor = start;
                self.reset_depth();
                self.skip_balanced(&TokenKind::LBrace, &TokenKind::RBrace);
                self.known_types.insert(name.clone());
                program.unread.insert(name, reason);
            }
        }
        self.eat(&TokenKind::Semicolon);
        Ok(())
    }

    pub(super) fn parse_struct_body(&mut self) -> Result<Vec<MslField>, String> {
        self.expect(&TokenKind::LBrace)?;
        let mut fields = Vec::new();
        while !self.at_eof() && !self.eat(&TokenKind::RBrace) {
            if self.eat(&TokenKind::Semicolon) {
                continue;
            }
            if self.peek_ident("static_assert") || self.peek_ident("enum") || self.peek_ident("template") {
                self.skip_item();
                continue;
            }
            if self.peek_ident("alignas") {
                return Err("a struct member with an alignment of its own is not supported".to_string());
            }
            let start = self.cursor;
            let (address_space, mut is_const) = self.parse_qualifiers();
            if self.peek_ident("operator") {
                self.cursor = start;
                self.skip_item();
                continue;
            }
            let type_start = self.cursor;
            let field_type = self.parse_type()?;
            let words = self.tokens[type_start..self.cursor].iter().rev();
            let mut words = words.skip_while(|token| !matches!(token.kind, TokenKind::Star | TokenKind::Amp));
            is_const |= words.any(|token| matches!(&token.kind, TokenKind::Ident(word) if word == "const"));
            // A function of the struct: only one that something calls would matter.
            let has_name = self.peek().kind != TokenKind::LParen && !self.peek_ident("operator");
            if !has_name || self.peek_at(1).kind == TokenKind::LParen {
                self.cursor = start;
                self.skip_item();
                continue;
            }
            loop {
                let mut declared = field_type.clone();
                let name = self.parse_declared_name(&mut declared)?;
                let attributes = self.parse_attributes()?;
                declared.dimensions.extend(self.parse_dimensions()?);
                fields.push(MslField {
                    address_space,
                    is_const,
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

    /// Skips a declaration that is not followed: up to its `;`, or past its block.
    pub(super) fn skip_item(&mut self) {
        while !self.at_eof() {
            match self.peek().kind {
                TokenKind::LBrace => {
                    self.skip_balanced(&TokenKind::LBrace, &TokenKind::RBrace);
                    self.eat(&TokenKind::Semicolon);
                    return;
                }
                TokenKind::LParen => self.skip_balanced(&TokenKind::LParen, &TokenKind::RParen),
                TokenKind::Semicolon => {
                    self.advance();
                    return;
                }
                _ => {
                    self.advance();
                }
            }
        }
    }

    /// Reads a function or a variable; a helper function that can't be read is set aside.
    fn parse_function_or_global(&mut self, program: &mut MslProgram) -> Result<(), String> {
        let mut stage: Option<ShaderStage> = None;
        let mut visible = false;
        loop {
            visible |= self.marked_visible();
            self.skip_leading_marks();
            self.skip_plain_words();
            if self.eat_ident("vertex") {
                stage = Some(ShaderStage::Vertex);
            } else if self.eat_ident("fragment") {
                stage = Some(ShaderStage::Fragment);
            } else if self.eat_ident("kernel") {
                stage = Some(ShaderStage::Compute);
            } else if self.peek().kind != TokenKind::LBracket {
                break;
            }
        }
        let start = self.cursor;
        let item_type = self.parse_type()?;
        self.skip_leading_marks();
        let TokenKind::Ident(name) = self.peek().kind.clone() else {
            return self.expect_ident().map(drop);
        };
        if self.peek_at(1).kind != TokenKind::LParen {
            return self.parse_global(program, item_type);
        }
        self.advance();
        if visible {
            program.visible.push(name.clone());
        }
        match self.parse_function(stage, item_type, name.clone()) {
            Ok(function) => program.functions.extend(function),
            Err(reason) if stage.is_none() => {
                program.unread.insert(name, reason);
                self.cursor = start;
                self.reset_depth();
                self.skip_item();
            }
            Err(reason) => return Err(reason),
        }
        Ok(())
    }

    /// Whether the marks here say that a table may hold the function that follows.
    fn marked_visible(&self) -> bool {
        self.peek().kind == TokenKind::LBracket
            && self.peek_at(1).kind == TokenKind::LBracket
            && matches!(&self.peek_at(2).kind, TokenKind::Ident(word) if word == "visible" || word == "stitchable")
    }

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
        Ok(Some(MslFunction {
            stage,
            template_parameters: Vec::new(),
            return_type,
            name,
            parameters,
            body: self.parse_block_statements()?,
        }))
    }

    fn parse_global(&mut self, program: &mut MslProgram, mut item_type: MslType) -> Result<(), String> {
        let name = self.parse_declared_name(&mut item_type)?;
        let attributes = self.parse_attributes()?;
        if self.declare_function_constant(program, &item_type, &name, &attributes) {
            return self.expect(&TokenKind::Semicolon);
        }
        let initializer = if self.eat(&TokenKind::Assign) || self.peek().kind == TokenKind::LBrace {
            Some(self.parse_expression()?)
        } else {
            None
        };
        self.expect(&TokenKind::Semicolon)?;
        size_from_list(&mut item_type.dimensions, initializer.as_ref());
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

    fn parse_qualifiers(&mut self) -> (AddressSpace, bool) {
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
        Ok(MslParameter {
            address_space,
            parameter_type,
            name,
            attributes,
            is_const,
        })
    }
}

/// Gives an array declared with `[]` the length of its braced list.
pub(super) fn size_from_list(dimensions: &mut [String], initializer: Option<&MslExpression>) {
    if let (Some(length), Some(MslExpression::InitializerList(items))) = (dimensions.first_mut(), initializer) {
        if length.is_empty() {
            *length = items.len().to_string();
        }
    }
}
