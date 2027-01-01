//! MSL templates: reading them, and working out what a call fills in for the open parts.
//!
//! Used by `msl_parser.rs` (`parse_template`) and by `msl_scope`, `msl_helpers` (`Bound` and the
//! rest). A template that can't be read is left out, and matters only when something uses it.
//! Uses the parser's helpers, `msl_type_parser`, `msl_types` and `glsl_shapes`.
//!
//! Main parts, in order: `Parser::parse_template`, `Bound`, `type_from_text`, and `fill_in`.

use std::collections::BTreeMap;

use super::glsl_shapes::{Scalar, Shape, TextureShape};
use super::msl_lexer::TokenKind;
use super::msl_parser::Parser;
use super::msl_scope::Translator;
use super::msl_types::{MslProgram, MslStruct, MslType};

impl Parser<'_> {
    /// Reads `template<typename Kind, uint count>` and the struct or function after it.
    pub(super) fn parse_template(&mut self, program: &mut MslProgram) {
        self.advance();
        if !self.eat(&TokenKind::Less) {
            return self.skip_item();
        }
        let parameters: Option<Vec<(String, Option<String>)>> = self.parse_template_names();
        let start = self.cursor;
        let Some(parameters) = parameters.filter(|names| !names.is_empty()) else {
            return self.skip_item();
        };
        let mut added_types = Vec::with_capacity(parameters.len());
        for (name, _) in &parameters {
            if self.known_types.insert(name.clone()) {
                added_types.push(name.clone());
            }
        }
        let read = self.parse_templated_item(program, parameters);
        for name in added_types {
            self.known_types.remove(&name);
        }
        match read {
            Ok(None) => {}
            Ok(Some(name)) => {
                self.known_types.insert(name);
            }
            Err(reason) => {
                self.cursor = start;
                self.reset_depth();
                if let Some(name) = self.name_of_item() {
                    program.unread.insert(name, reason);
                }
                self.skip_item();
            }
        }
    }

    /// The names and optional defaults between `<` and `>`; `None` for a variadic parameter pack.
    fn parse_template_names(&mut self) -> Option<Vec<(String, Option<String>)>> {
        let mut names = Vec::new();
        let (mut name, mut has_default, mut default_text, mut is_open) = (None, false, String::new(), false);
        let mut depth = 1usize;
        while !self.at_eof() {
            let kind = self.advance().kind.clone();
            let ends_name = kind == TokenKind::Comma;
            match &kind {
                TokenKind::Less => {
                    depth += 1;
                    if has_default {
                        default_text.push('<');
                    }
                }
                TokenKind::Greater => {
                    depth -= 1;
                    if has_default && depth > 0 {
                        default_text.push('>');
                    }
                }
                TokenKind::ShiftRight => {
                    depth = depth.saturating_sub(2);
                    if has_default && depth > 0 {
                        default_text.push_str(">>");
                    }
                }
                TokenKind::Assign if depth == 1 && !has_default => has_default = true,
                TokenKind::Dot => is_open = true,
                TokenKind::Ident(word) if !has_default && depth == 1 => name = Some(word.clone()),
                _ if has_default && !(depth == 1 && ends_name) => {
                    default_text.push_str(kind.text());
                }
                _ => {}
            }
            if depth == 0 || (depth == 1 && ends_name) {
                if let Some(param_name) = name.take() {
                    let default_value =
                        (has_default && !default_text.is_empty()).then(|| default_text.trim().to_string());
                    names.push((param_name, default_value));
                }
                has_default = false;
                default_text.clear();
            }
            if depth == 0 {
                break;
            }
        }
        (!is_open).then_some(names)
    }

    /// Reads what a template stands before, and gives the name of a new type.
    fn parse_templated_item(
        &mut self,
        program: &mut MslProgram,
        parameters: Vec<(String, Option<String>)>,
    ) -> Result<Option<String>, String> {
        self.skip_leading_marks();
        if self.eat_ident("struct") {
            let name = self.expect_ident()?;
            if self.eat(&TokenKind::Semicolon) {
                return Ok(Some(name));
            }
            // `struct Name<T, 2> {...}` is one case of a struct told already; it is left out.
            if self.peek().kind == TokenKind::Less {
                self.skip_item();
                return Ok(None);
            }
            let fields = self.parse_struct_body()?;
            self.eat(&TokenKind::Semicolon);
            let template_parameters = parameters.iter().map(|(param, _)| param.clone()).collect();
            let template_defaults = parameters.into_iter().map(|(_, default)| default).collect();
            program.structs.push(MslStruct {
                name: name.clone(),
                template_parameters,
                template_defaults,
                fields,
            });
            return Ok(Some(name));
        }
        if self.peek_ident("using") {
            return Err("a template for another name of a type is not supported".to_string());
        }
        let return_type = self.parse_type()?;
        self.skip_leading_marks();
        let name = self.expect_ident()?;
        if let Some(mut function) = self.parse_function(None, return_type, name)? {
            // A parameter with a default is not inferred: its type follows from the others.
            let mut defaulted = Vec::new();
            for (param, default) in parameters {
                match default {
                    Some(text) => defaulted.push((param, type_from_text(&text))),
                    None => function.template_parameters.push(param),
                }
            }
            function.computed_types.splice(0..0, defaulted);
            program.functions.push(function);
        }
        Ok(None)
    }

    /// The word in front of the first `(` or `{`.
    fn name_of_item(&self) -> Option<String> {
        let mut last = None;
        for token in &self.tokens[self.cursor..] {
            match &token.kind {
                TokenKind::Ident(word) => last = Some(word.clone()),
                TokenKind::LParen | TokenKind::LBrace | TokenKind::Eof => break,
                _ => {}
            }
        }
        last
    }
}

impl Translator<'_> {
    /// The types the standard library picks or changes: `conditional_t` and `make_unsigned_t`.
    pub(super) fn type_trait(&mut self, name: &str, arguments: &[String]) -> Result<Option<Shape>, String> {
        match (name, arguments) {
            ("conditional_t", [test, then, otherwise]) => {
                let test = type_from_text(test);
                let asked = test.name.strip_prefix("metal::").unwrap_or(&test.name);
                let ("is_scalar_v", [of]) = (asked, &test.template_arguments[..]) else {
                    return Err(format!("the test '{asked}' of a type is not supported"));
                };
                let is_scalar = matches!(self.resolve(&type_from_text(of))?, Shape::Scalar(_));
                let chosen = if is_scalar { then } else { otherwise };
                self.resolve(&type_from_text(chosen)).map(Some)
            }
            ("make_unsigned_t" | "make_signed_t", [of]) => {
                let shape = self.resolve(&type_from_text(of))?;
                let unsigned = name == "make_unsigned_t";
                let kind = match shape.base() {
                    Some(Scalar::Char | Scalar::Uchar) if unsigned => Scalar::Uchar,
                    Some(Scalar::Char | Scalar::Uchar) => Scalar::Char,
                    Some(Scalar::Short | Scalar::Ushort) if unsigned => Scalar::Ushort,
                    Some(Scalar::Short | Scalar::Ushort) => Scalar::Short,
                    Some(Scalar::Int | Scalar::Uint) if unsigned => Scalar::Uint,
                    Some(Scalar::Int | Scalar::Uint) => Scalar::Int,
                    _ => return Err(format!("'{name}' needs a whole number")),
                };
                Ok(Some(Shape::of(kind, shape.lanes())))
            }
            _ => Ok(None),
        }
    }
}

/// What a template's open part stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Bound {
    Type(Shape),
    Texture(TextureShape),
    Number(u32),
}

/// The open parts of a template by name, in a fixed order.
pub(crate) type Bounds = BTreeMap<String, Bound>;

/// A type written as text, as template arguments are kept.
pub(crate) fn type_from_text(text: &str) -> MslType {
    let text = text.trim();
    let Some((name, rest)) = text.split_once('<') else {
        return MslType::plain(text);
    };
    let mut parsed = MslType::plain(name);
    let mut depth = 0usize;
    let mut current = String::new();
    for letter in rest.strip_suffix('>').unwrap_or(rest).chars() {
        match letter {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parsed.template_arguments.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(letter);
    }
    parsed.template_arguments.push(current);
    if let ("array" | "metal::array" | "spvUnsafeArray", [element, length]) = (name, &parsed.template_arguments[..]) {
        let mut array = type_from_text(element);
        array.dimensions.insert(0, length.trim().to_string());
        return array;
    }
    parsed
}

/// Fills in the open `names` from one argument of a call: a parameter was `declared` so, and is
/// given a value of `shape`. False when they can't go together.
pub(crate) fn fill_in(declared: &MslType, shape: &Shape, names: &[String], bounds: &mut Bounds) -> bool {
    if let Some(length) = declared.dimensions.first() {
        let Shape::Array(element, count) = shape else {
            return false;
        };
        let mut inner = declared.clone();
        inner.dimensions.remove(0);
        return fill_number(length, *count, names, bounds) && fill_in(&inner, element, names, bounds);
    }
    let name = declared.name.strip_prefix("metal::").unwrap_or(&declared.name);
    if names.iter().any(|open| open == name) {
        return set(name, Bound::Type(shape.clone()), bounds);
    }
    let arguments = &declared.template_arguments;
    let scalar = |text: &String, kind: Scalar, bounds: &mut Bounds| {
        fill_in(&type_from_text(text), &Shape::Scalar(kind), names, bounds)
    };
    match (name, shape, arguments.as_slice()) {
        ("vec", Shape::Vector(kind, lanes) | Shape::Packed(kind, lanes), [element, length]) => {
            scalar(element, *kind, bounds) && fill_number(length, *lanes, names, bounds)
        }
        ("vec", ..) => false,
        ("matrix", Shape::Matrix(kind, columns, rows), [element, wide, high]) => {
            scalar(element, *kind, bounds)
                && fill_number(wide, *columns, names, bounds)
                && fill_number(high, *rows, names, bounds)
        }
        ("matrix", ..) => false,
        // An ordinary type: the call converts to it, or not.
        _ => true,
    }
}

fn fill_number(text: &str, number: u32, names: &[String], bounds: &mut Bounds) -> bool {
    if names.iter().any(|open| open == text) {
        return set(text, Bound::Number(number), bounds);
    }
    text.parse::<u32>().map_or(true, |fixed| fixed == number)
}

/// The first argument decides; a later one must agree.
fn set(name: &str, value: Bound, bounds: &mut Bounds) -> bool {
    *bounds.entry(name.to_string()).or_insert_with(|| value.clone()) == value
}
