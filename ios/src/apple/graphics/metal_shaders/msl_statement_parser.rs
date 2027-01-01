//! Metal Shading Language (MSL) statement and expression recursive-descent parser.
//!
//! Used by `msl_parser.rs` to parse function bodies, control flow (`if`, `for`, `while`, `do`,
//! `switch`), local variable declarations, and operator-precedence expressions into `MslStatement`
//! and `MslExpression` nodes. Uses `msl_lexer`, `msl_parser`, and `msl_types`.
//!
//! Main parts, in order: `Parser` statement methods (`parse_block_statements`, `parse_statement`,
//! `parse_for_statement`, `parse_switch_statement`, `parse_variable_declaration`), expression
//! precedence climbers, and the binary operator precedence table.

use super::msl_lexer::TokenKind;
use super::msl_parser::{size_from_list, Parser};
use super::msl_types::{MslExpression, MslStatement, MslType, MslVariable};

/// Most operators one expression may chain at the same level.
const MAX_CHAINED_OPERATORS: usize = 512;

impl<'a> Parser<'a> {
    pub(super) fn parse_block_statements(&mut self) -> Result<Vec<MslStatement>, String> {
        self.expect(&TokenKind::LBrace)?;
        let mut statements = Vec::new();
        while !self.at_eof() && !self.eat(&TokenKind::RBrace) {
            statements.push(self.parse_statement()?);
        }
        Ok(statements)
    }

    pub(super) fn parse_expression(&mut self) -> Result<MslExpression, String> {
        self.parse_assignment()
    }

    fn parse_statement(&mut self) -> Result<MslStatement, String> {
        self.enter()?;
        let statement = self.parse_nested_statement();
        self.leave();
        statement
    }

    fn parse_nested_statement(&mut self) -> Result<MslStatement, String> {
        self.skip_leading_marks();
        if self.peek_ident("using") && self.peek_at(2).kind == TokenKind::Assign {
            return self.parse_local_type();
        }
        if self.peek_ident("static_assert") || (self.peek_ident("using") && self.peek_at(1).kind != TokenKind::Assign) {
            self.skip_item();
            return Ok(MslStatement::Empty);
        }
        if self.eat(&TokenKind::Semicolon) {
            return Ok(MslStatement::Empty);
        }
        if matches!(self.peek().kind, TokenKind::LBrace) {
            return Ok(MslStatement::Block(self.parse_block_statements()?));
        }
        if self.eat_ident("return") {
            let value = if self.eat(&TokenKind::Semicolon) {
                None
            } else {
                let expression = self.parse_expression()?;
                self.expect(&TokenKind::Semicolon)?;
                Some(expression)
            };
            return Ok(MslStatement::Return(value));
        }
        if self.eat_ident("if") {
            self.eat_ident("constexpr");
            self.expect(&TokenKind::LParen)?;
            let condition = self.parse_expression()?;
            self.expect(&TokenKind::RParen)?;
            let then_branch = Box::new(self.parse_statement()?);
            let else_branch = if self.eat_ident("else") {
                Some(Box::new(self.parse_statement()?))
            } else {
                None
            };
            return Ok(MslStatement::If {
                condition,
                then_branch,
                else_branch,
            });
        }
        if self.eat_ident("while") {
            self.expect(&TokenKind::LParen)?;
            let condition = self.parse_expression()?;
            self.expect(&TokenKind::RParen)?;
            let body = Box::new(self.parse_statement()?);
            return Ok(MslStatement::While { condition, body });
        }
        if self.eat_ident("do") {
            let body = Box::new(self.parse_statement()?);
            self.expect_ident()?;
            self.expect(&TokenKind::LParen)?;
            let condition = self.parse_expression()?;
            self.expect(&TokenKind::RParen)?;
            self.expect(&TokenKind::Semicolon)?;
            return Ok(MslStatement::DoWhile { body, condition });
        }
        if self.eat_ident("for") {
            return self.parse_for_statement();
        }
        if self.eat_ident("switch") {
            return self.parse_switch_statement();
        }
        if self.eat_ident("break") {
            self.expect(&TokenKind::Semicolon)?;
            return Ok(MslStatement::Break);
        }
        if self.eat_ident("continue") {
            self.expect(&TokenKind::Semicolon)?;
            return Ok(MslStatement::Continue);
        }
        if self.eat_ident("discard_fragment") {
            if self.eat(&TokenKind::LParen) {
                self.expect(&TokenKind::RParen)?;
            }
            self.expect(&TokenKind::Semicolon)?;
            return Ok(MslStatement::Discard);
        }
        if self.peek_ident("metal")
            && self.peek_at(1).kind == TokenKind::ColonColon
            && matches!(&self.peek_at(2).kind, TokenKind::Ident(word) if word == "discard_fragment")
        {
            self.advance();
            self.advance();
            self.advance();
            if self.eat(&TokenKind::LParen) {
                self.expect(&TokenKind::RParen)?;
            }
            self.expect(&TokenKind::Semicolon)?;
            return Ok(MslStatement::Discard);
        }
        if self.looks_like_sampler() {
            return self.parse_sampler().map(MslStatement::Sampler);
        }
        if self.looks_like_variable_declaration() {
            return self.parse_variable_declaration();
        }
        let expression = self.parse_sequence()?;
        self.expect(&TokenKind::Semicolon)?;
        Ok(MslStatement::Expression(expression))
    }

    /// `using Name = type;` inside a body: the name is worked out when the function is translated.
    fn parse_local_type(&mut self) -> Result<MslStatement, String> {
        self.advance();
        let name = self.expect_ident()?;
        self.expect(&TokenKind::Assign)?;
        let named = self.parse_type()?;
        self.expect(&TokenKind::Semicolon)?;
        self.known_types.insert(name.clone());
        self.local_types.push((name, named));
        Ok(MslStatement::Empty)
    }

    fn parse_for_statement(&mut self) -> Result<MslStatement, String> {
        self.expect(&TokenKind::LParen)?;
        let initializer = if self.eat(&TokenKind::Semicolon) {
            None
        } else if self.looks_like_variable_declaration() {
            Some(Box::new(self.parse_variable_declaration()?))
        } else {
            let expression = self.parse_sequence()?;
            self.expect(&TokenKind::Semicolon)?;
            Some(Box::new(MslStatement::Expression(expression)))
        };
        let condition = if self.eat(&TokenKind::Semicolon) {
            None
        } else {
            let expression = self.parse_expression()?;
            self.expect(&TokenKind::Semicolon)?;
            Some(expression)
        };
        let step = if self.eat(&TokenKind::RParen) {
            None
        } else {
            let expression = self.parse_sequence()?;
            self.expect(&TokenKind::RParen)?;
            Some(expression)
        };
        let body = Box::new(self.parse_statement()?);
        Ok(MslStatement::For {
            initializer,
            condition,
            step,
            body,
        })
    }

    fn parse_switch_statement(&mut self) -> Result<MslStatement, String> {
        self.expect(&TokenKind::LParen)?;
        let expression = self.parse_expression()?;
        self.expect(&TokenKind::RParen)?;
        self.expect(&TokenKind::LBrace)?;
        let mut cases = Vec::new();
        while !self.at_eof() && !self.eat(&TokenKind::RBrace) {
            let label = if self.eat_ident("case") {
                let value = self.parse_expression()?;
                self.expect(&TokenKind::Colon)?;
                Some(value)
            } else if self.eat_ident("default") {
                self.expect(&TokenKind::Colon)?;
                None
            } else {
                self.advance();
                continue;
            };
            let mut body = Vec::new();
            while !self.at_eof()
                && !matches!(self.peek().kind, TokenKind::RBrace)
                && !self.peek_ident("case")
                && !self.peek_ident("default")
            {
                body.push(self.parse_statement()?);
            }
            cases.push((label, body));
        }
        Ok(MslStatement::Switch { expression, cases })
    }

    fn parse_variable_declaration(&mut self) -> Result<MslStatement, String> {
        let start = self.cursor;
        let variable_type = self.parse_type()?;
        let mut words = self.tokens[start..self.cursor].iter();
        let is_shared = !variable_type.is_pointer
            && !variable_type.is_reference
            && words.any(|token| matches!(&token.kind, TokenKind::Ident(word) if word == "threadgroup"));
        let mut declarations = Vec::new();
        loop {
            let mut own = MslType::plain("");
            let name = self.parse_declared_name(&mut own)?;
            self.skip_leading_marks();
            let initializer = if self.eat(&TokenKind::Assign) || self.peek().kind == TokenKind::LBrace {
                Some(self.parse_assignment()?)
            } else if self.eat(&TokenKind::LParen) {
                let mut items = Vec::new();
                while !self.at_eof() && !self.eat(&TokenKind::RParen) {
                    items.push(self.parse_assignment()?);
                    if !self.eat(&TokenKind::Comma) {
                        self.expect(&TokenKind::RParen)?;
                        break;
                    }
                }
                if items.len() == 1 {
                    items.into_iter().next()
                } else {
                    Some(MslExpression::InitializerList(items))
                }
            } else {
                None
            };
            size_from_list(&mut own.dimensions, initializer.as_ref());
            declarations.push(MslVariable {
                name,
                dimensions: own.dimensions,
                is_reference: own.is_reference,
                initializer,
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::Semicolon)?;
        Ok(if is_shared {
            MslStatement::Shared {
                variable_type,
                declarations,
            }
        } else {
            MslStatement::VariableDeclaration {
                variable_type,
                declarations,
            }
        })
    }

    /// Several expressions with commas between them, worked out one after another.
    fn parse_sequence(&mut self) -> Result<MslExpression, String> {
        let mut left = self.parse_expression()?;
        while self.eat(&TokenKind::Comma) {
            left = MslExpression::Binary {
                operator: ",".to_string(),
                left: Box::new(left),
                right: Box::new(self.parse_expression()?),
            };
        }
        Ok(left)
    }

    fn parse_assignment(&mut self) -> Result<MslExpression, String> {
        self.enter()?;
        let expression = self.parse_nested_assignment();
        self.leave();
        expression
    }

    fn parse_nested_assignment(&mut self) -> Result<MslExpression, String> {
        let left = self.parse_ternary()?;
        let operator = match self.peek().kind {
            TokenKind::Assign => "=",
            TokenKind::PlusAssign => "+=",
            TokenKind::MinusAssign => "-=",
            TokenKind::StarAssign => "*=",
            TokenKind::SlashAssign => "/=",
            TokenKind::PercentAssign => "%=",
            TokenKind::AmpAssign => "&=",
            TokenKind::PipeAssign => "|=",
            TokenKind::CaretAssign => "^=",
            TokenKind::ShlAssign => "<<=",
            TokenKind::ShrAssign => ">>=",
            _ => return Ok(left),
        };
        self.advance();
        let right = self.parse_assignment()?;
        Ok(MslExpression::Binary {
            operator: operator.to_string(),
            left: Box::new(left),
            right: Box::new(right),
        })
    }

    fn parse_ternary(&mut self) -> Result<MslExpression, String> {
        let condition = self.parse_binary(1)?;
        if self.eat(&TokenKind::Question) {
            let then_expression = self.parse_expression()?;
            self.expect(&TokenKind::Colon)?;
            let else_expression = self.parse_ternary()?;
            return Ok(MslExpression::Ternary {
                condition: Box::new(condition),
                then_expression: Box::new(then_expression),
                else_expression: Box::new(else_expression),
            });
        }
        Ok(condition)
    }

    fn parse_binary(&mut self, min_precedence: u8) -> Result<MslExpression, String> {
        let mut left = self.parse_unary()?;
        let mut terms = 0;
        while let Some((precedence, operator)) = binary_operator_info(&self.peek().kind) {
            if precedence < min_precedence {
                break;
            }
            // Each operator deepens the tree that later passes walk by recursion.
            terms += 1;
            if terms > MAX_CHAINED_OPERATORS {
                return Err("MSL expression chains too many operators".to_string());
            }
            self.advance();
            let right = self.parse_binary(precedence + 1)?;
            left = MslExpression::Binary {
                operator: operator.to_string(),
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<MslExpression, String> {
        self.enter()?;
        let expression = self.parse_nested_unary();
        self.leave();
        expression
    }

    fn parse_nested_unary(&mut self) -> Result<MslExpression, String> {
        if matches!(self.peek().kind, TokenKind::LParen) && self.looks_like_type_cast() {
            self.advance();
            let target_type = self.parse_type()?;
            self.expect(&TokenKind::RParen)?;
            let expression = self.parse_unary()?;
            return Ok(MslExpression::Cast {
                target_type,
                expression: Box::new(expression),
            });
        }
        let operator = match self.peek().kind {
            TokenKind::Minus => "-",
            TokenKind::Plus => "+",
            TokenKind::Bang => "!",
            TokenKind::Tilde => "~",
            TokenKind::PlusPlus => "++",
            TokenKind::MinusMinus => "--",
            TokenKind::Star => "*",
            TokenKind::Amp => "&",
            _ => return self.parse_postfix(),
        };
        self.advance();
        let operand = self.parse_unary()?;
        Ok(MslExpression::Unary {
            operator: operator.to_string(),
            operand: Box::new(operand),
            is_postfix: false,
        })
    }

    fn parse_postfix(&mut self) -> Result<MslExpression, String> {
        let mut expression = self.parse_primary()?;
        loop {
            if self.eat(&TokenKind::Dot) || self.eat(&TokenKind::Arrow) {
                let field = self.expect_ident()?;
                if self.eat(&TokenKind::LParen) {
                    let arguments = self.parse_argument_list()?;
                    expression = MslExpression::MethodCall {
                        receiver: Box::new(expression),
                        method: field,
                        arguments,
                    };
                } else {
                    expression = MslExpression::Member {
                        receiver: Box::new(expression),
                        field,
                    };
                }
            } else if self.eat(&TokenKind::LBracket) {
                let index = self.parse_expression()?;
                self.expect(&TokenKind::RBracket)?;
                expression = MslExpression::Index {
                    receiver: Box::new(expression),
                    index: Box::new(index),
                };
            } else if matches!(expression, MslExpression::Index { .. }) && self.eat(&TokenKind::LParen) {
                // `table[place](...)`: a call through a function table.
                let arguments = self.parse_argument_list()?;
                expression = MslExpression::MethodCall {
                    receiver: Box::new(expression),
                    method: super::msl_tables::CALL.to_string(),
                    arguments,
                };
            } else if self.eat(&TokenKind::PlusPlus) {
                expression = MslExpression::Unary {
                    operator: "++".to_string(),
                    operand: Box::new(expression),
                    is_postfix: true,
                };
            } else if self.eat(&TokenKind::MinusMinus) {
                expression = MslExpression::Unary {
                    operator: "--".to_string(),
                    operand: Box::new(expression),
                    is_postfix: true,
                };
            } else {
                break;
            }
        }
        Ok(expression)
    }

    /// One item of a braced list: a value, or `.field = value`.
    fn parse_list_item(&mut self) -> Result<MslExpression, String> {
        if !self.eat(&TokenKind::Dot) {
            return self.parse_expression();
        }
        let field = self.expect_ident()?;
        self.expect(&TokenKind::Assign)?;
        let value = Box::new(self.parse_expression()?);
        Ok(MslExpression::NamedInitializer { field, value })
    }

    fn parse_primary(&mut self) -> Result<MslExpression, String> {
        match self.peek().kind.clone() {
            TokenKind::IntLiteral(digits) => {
                self.advance();
                Ok(MslExpression::IntLiteral(digits))
            }
            TokenKind::FloatLiteral(digits) => {
                self.advance();
                Ok(MslExpression::FloatLiteral(digits))
            }
            TokenKind::LParen => {
                self.advance();
                let inner = self.parse_sequence()?;
                self.expect(&TokenKind::RParen)?;
                Ok(inner)
            }
            TokenKind::LBrace => {
                self.advance();
                let mut items = Vec::new();
                while !self.at_eof() && !self.eat(&TokenKind::RBrace) {
                    items.push(self.parse_list_item()?);
                    if !self.eat(&TokenKind::Comma) {
                        self.expect(&TokenKind::RBrace)?;
                        break;
                    }
                }
                Ok(MslExpression::InitializerList(items))
            }
            TokenKind::Ident(mut name) => {
                self.advance();
                if name == "true" {
                    return Ok(MslExpression::BoolLiteral(true));
                }
                if name == "false" {
                    return Ok(MslExpression::BoolLiteral(false));
                }
                while self.eat(&TokenKind::ColonColon) {
                    let segment = self.expect_ident()?;
                    name.push_str("::");
                    name.push_str(&segment);
                }
                let plain = name.strip_prefix("metal::").unwrap_or(&name);
                if matches!(plain, "static_cast" | "reinterpret_cast" | "as_type") && self.eat(&TokenKind::Less) {
                    let is_bitcast = plain == "as_type";
                    let target_type = self.parse_type()?;
                    self.expect(&TokenKind::Greater)?;
                    self.expect(&TokenKind::LParen)?;
                    let expression = Box::new(self.parse_expression()?);
                    self.expect(&TokenKind::RParen)?;
                    return Ok(if is_bitcast {
                        MslExpression::Bitcast {
                            target_type,
                            expression,
                        }
                    } else {
                        MslExpression::Cast {
                            target_type,
                            expression,
                        }
                    });
                }
                let mut template_arguments = Vec::new();
                if self.peek().kind == TokenKind::Less {
                    let after = self.template_arguments_end_at(0).map(|after| &self.peek_at(after).kind);
                    // `a < b > (c)` is not something anybody writes.
                    if matches!(
                        after,
                        Some(TokenKind::LParen | TokenKind::LBrace | TokenKind::ColonColon)
                    ) {
                        self.advance();
                        template_arguments = self.parse_template_arguments();
                        while self.eat(&TokenKind::ColonColon) {
                            let segment = self.expect_ident()?;
                            name.push_str("::");
                            name.push_str(&segment);
                        }
                    }
                }
                let is_list = self.peek().kind == TokenKind::LBrace && self.is_known_type_name(&name);
                if is_list || self.peek().kind == TokenKind::LParen {
                    let arguments = if is_list {
                        match self.parse_primary()? {
                            MslExpression::InitializerList(items) => items,
                            other => vec![other],
                        }
                    } else {
                        self.advance();
                        self.parse_argument_list()?
                    };
                    return Ok(MslExpression::Call {
                        callee: name,
                        template_arguments,
                        arguments,
                    });
                }
                Ok(MslExpression::Ident(name))
            }
            other => Err(format!(
                "unexpected token {:?} in MSL expression at line {}",
                other,
                self.peek().line
            )),
        }
    }

    fn parse_argument_list(&mut self) -> Result<Vec<MslExpression>, String> {
        let mut arguments = Vec::new();
        while !self.at_eof() && !self.eat(&TokenKind::RParen) {
            arguments.push(self.parse_expression()?);
            if !self.eat(&TokenKind::Comma) {
                self.expect(&TokenKind::RParen)?;
                break;
            }
        }
        Ok(arguments)
    }
}

fn binary_operator_info(kind: &TokenKind) -> Option<(u8, &'static str)> {
    match kind {
        TokenKind::PipePipe => Some((1, "||")),
        TokenKind::AmpAmp => Some((2, "&&")),
        TokenKind::Pipe => Some((3, "|")),
        TokenKind::Caret => Some((4, "^")),
        TokenKind::Amp => Some((5, "&")),
        TokenKind::Equal => Some((6, "==")),
        TokenKind::NotEqual => Some((6, "!=")),
        TokenKind::Less => Some((7, "<")),
        TokenKind::LessEqual => Some((7, "<=")),
        TokenKind::Greater => Some((7, ">")),
        TokenKind::GreaterEqual => Some((7, ">=")),
        TokenKind::ShiftLeft => Some((8, "<<")),
        TokenKind::ShiftRight => Some((8, ">>")),
        TokenKind::Plus => Some((9, "+")),
        TokenKind::Minus => Some((9, "-")),
        TokenKind::Star => Some((10, "*")),
        TokenKind::Slash => Some((10, "/")),
        TokenKind::Percent => Some((10, "%")),
        _ => None,
    }
}
