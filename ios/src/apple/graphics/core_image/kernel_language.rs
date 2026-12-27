//! Core Image Kernel Language (CIKL) and CoreImage Metal shading language lexer and parser.
//!
//! Used by `super::{custom_kernels, kernel_bitcode}`. Uses `super::kernel_ast` and
//! `super::kernel_eval`.
//!
//! Main parts, in order: re-exports from `kernel_ast`/`kernel_eval`, `parse_kernels`,
//! `Token` and `tokenize`, and `Parser`.

pub(super) use super::kernel_ast::{
    AssignOp, BinaryOp, BoundSampler, Expression, KernelParam, ParamKind, ParsedKernel, Statement, UnaryOp, Value,
};
pub(super) use super::kernel_eval::evaluate_kernel;
use super::kernel_lexer::{tokenize, Token};

const MAX_SOURCE_BYTES: usize = 256 * 1024;
const MAX_PARSE_DEPTH: usize = 64;
const MAX_AST_NODES: usize = 16_384;

/// Parses every kernel function from CIKL or CoreImage Metal source text.
pub(super) fn parse_kernels(source: &str) -> Result<Vec<ParsedKernel>, String> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err("Core Image kernel source exceeds size limit".to_string());
    }
    let tokens = tokenize(source)?;
    let mut parser = Parser {
        tokens,
        offset: 0,
        depth: 0,
        nodes: 0,
    };
    let mut kernels = Vec::new();
    while !parser.at_end() {
        if parser.try_parse_kernel(&mut kernels)? {
            continue;
        }
        parser.offset += 1;
    }
    if kernels.is_empty() {
        return Err("no Core Image kernel function found in source".to_string());
    }
    Ok(kernels)
}

struct Parser {
    tokens: Vec<Token>,
    offset: usize,
    depth: usize,
    nodes: usize,
}

impl Parser {
    fn enter_depth(&mut self) -> Result<(), String> {
        if self.depth >= MAX_PARSE_DEPTH {
            return Err("Core Image kernel nesting depth exceeded".to_string());
        }
        self.depth += 1;
        Ok(())
    }

    fn leave_depth(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn bump_node(&mut self) -> Result<(), String> {
        if self.nodes >= MAX_AST_NODES {
            return Err("Core Image kernel expression node limit exceeded".to_string());
        }
        self.nodes += 1;
        Ok(())
    }

    fn at_end(&self) -> bool {
        self.offset >= self.tokens.len()
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.offset)
    }

    fn is_punct(&self, expected: &str) -> bool {
        matches!(self.peek(), Some(Token::Punct(text)) if text == expected)
    }

    fn eat_punct(&mut self, expected: &str) -> bool {
        if self.is_punct(expected) {
            self.offset += 1;
            true
        } else {
            false
        }
    }

    fn eat_ident(&mut self) -> Option<String> {
        match self.peek().cloned() {
            Some(Token::Ident(name)) => {
                self.offset += 1;
                Some(name)
            }
            _ => None,
        }
    }

    fn try_parse_kernel(&mut self, out: &mut Vec<ParsedKernel>) -> Result<bool, String> {
        let saved = self.offset;
        if matches!(self.peek(), Some(Token::Ident(word)) if word == "extern") {
            self.offset += 1;
        }
        if matches!(self.peek(), Some(Token::Ident(word)) if word == "kernel" || word == "stitchable") {
            self.offset += 1;
        }
        let Some(return_type) = self.read_type_name() else {
            self.offset = saved;
            return Ok(false);
        };
        let return_components = match return_type.as_str() {
            "vec4" | "float4" | "half4" => 4,
            "vec2" | "float2" | "half2" => 2,
            _ => {
                self.offset = saved;
                return Ok(false);
            }
        };
        let Some(name) = self.eat_ident() else {
            self.offset = saved;
            return Ok(false);
        };
        if !self.eat_punct("(") {
            self.offset = saved;
            return Ok(false);
        }
        let mut params = Vec::new();
        while !self.at_end() && !self.is_punct(")") {
            let Some(param) = self.parse_param() else {
                self.offset = saved;
                return Ok(false);
            };
            params.push(param);
            if !self.eat_punct(",") {
                break;
            }
        }
        if !self.eat_punct(")") || !self.eat_punct("{") {
            self.offset = saved;
            return Ok(false);
        }
        let body = self.parse_block_body()?;
        out.push(ParsedKernel {
            name,
            return_components,
            params,
            body,
        });
        Ok(true)
    }

    fn read_type_name(&mut self) -> Option<String> {
        while matches!(self.peek(), Some(Token::Ident(word)) if matches!(word.as_str(), "const" | "thread" | "device" | "constant"))
        {
            self.offset += 1;
        }
        let mut name = self.eat_ident()?;
        while self.eat_punct("::") {
            if let Some(next) = self.eat_ident() {
                name = next;
            }
        }
        while self.eat_punct("&") || self.eat_punct("*") {}
        Some(name)
    }

    fn parse_param(&mut self) -> Option<KernelParam> {
        let type_name = self.read_type_name()?;
        let name = self.eat_ident()?;
        let kind = match type_name.as_str() {
            "sampler" | "sampler_h" => ParamKind::Sampler,
            "__sample" | "sample_t" | "sample_h" => ParamKind::Sample,
            "destination" | "dest_h" => ParamKind::Destination,
            "__color" => ParamKind::Color,
            "vec2" | "vec3" | "vec4" | "float2" | "float3" | "float4" | "half2" | "half3" | "half4" => {
                ParamKind::Vector
            }
            _ => ParamKind::Scalar,
        };
        Some(KernelParam { name, kind })
    }

    fn parse_block_body(&mut self) -> Result<Vec<Statement>, String> {
        self.enter_depth()?;
        let mut statements = Vec::new();
        while !self.at_end() && !self.is_punct("}") {
            let before = self.offset;
            if let Some(statement) = self.parse_statement()? {
                statements.push(statement);
            }
            if self.offset == before {
                self.leave_depth();
                return Err("unexpected token in kernel body".to_string());
            }
        }
        if !self.eat_punct("}") {
            self.leave_depth();
            return Err("unterminated kernel block".to_string());
        }
        self.leave_depth();
        Ok(statements)
    }

    fn parse_statement(&mut self) -> Result<Option<Statement>, String> {
        self.bump_node()?;
        if self.eat_punct(";") {
            return Ok(None);
        }
        if matches!(self.peek(), Some(Token::Ident(word)) if word == "return") {
            self.offset += 1;
            if self.eat_punct(";") {
                return Ok(Some(Statement::Return(None)));
            }
            let expr = self.parse_expression()?;
            self.eat_punct(";");
            return Ok(Some(Statement::Return(Some(expr))));
        }
        if matches!(self.peek(), Some(Token::Ident(word)) if word == "if") {
            self.offset += 1;
            if !self.eat_punct("(") {
                return Err("expected '(' after if".to_string());
            }
            let condition = self.parse_expression()?;
            if !self.eat_punct(")") {
                return Err("expected ')' after if condition".to_string());
            }
            let then_body = self.parse_single_or_block()?;
            let else_body = if matches!(self.peek(), Some(Token::Ident(word)) if word == "else") {
                self.offset += 1;
                self.parse_single_or_block()?
            } else {
                Vec::new()
            };
            return Ok(Some(Statement::If {
                condition,
                then_body,
                else_body,
            }));
        }
        if matches!(self.peek(), Some(Token::Ident(word)) if word == "while") {
            self.offset += 1;
            if !self.eat_punct("(") {
                return Err("expected '(' after while".to_string());
            }
            let condition = self.parse_expression()?;
            if !self.eat_punct(")") {
                return Err("expected ')' after while condition".to_string());
            }
            let body = self.parse_single_or_block()?;
            return Ok(Some(Statement::While { condition, body }));
        }
        if matches!(self.peek(), Some(Token::Ident(word)) if word == "for") {
            self.offset += 1;
            if !self.eat_punct("(") {
                return Err("expected '(' after for".to_string());
            }
            let init = if self.eat_punct(";") {
                None
            } else {
                self.parse_statement()?.map(Box::new)
            };
            let condition = if self.is_punct(";") {
                None
            } else {
                Some(self.parse_expression()?)
            };
            if !self.eat_punct(";") {
                return Err("expected ';' in for header".to_string());
            }
            let step = if self.is_punct(")") {
                None
            } else {
                Some(Box::new(self.parse_simple_assign_or_expr()?))
            };
            if !self.eat_punct(")") {
                return Err("expected ')' after for header".to_string());
            }
            let body = self.parse_single_or_block()?;
            return Ok(Some(Statement::For {
                init,
                condition,
                step,
                body,
            }));
        }
        if self.looks_like_declaration() {
            let _ = self.read_type_name();
            let Some(name) = self.eat_ident() else {
                return Err("expected variable name in declaration".to_string());
            };
            let init = if self.eat_punct("=") {
                Some(self.parse_expression()?)
            } else {
                None
            };
            self.eat_punct(";");
            return Ok(Some(Statement::Declare { name, init }));
        }
        let statement = self.parse_simple_assign_or_expr()?;
        self.eat_punct(";");
        Ok(Some(statement))
    }

    fn parse_single_or_block(&mut self) -> Result<Vec<Statement>, String> {
        if self.eat_punct("{") {
            self.parse_block_body()
        } else {
            Ok(self.parse_statement()?.into_iter().collect())
        }
    }

    fn looks_like_declaration(&self) -> bool {
        let mut cursor = self.offset;
        if matches!(self.tokens.get(cursor), Some(Token::Ident(word)) if word == "const") {
            cursor += 1;
        }
        let is_type = matches!(
            self.tokens.get(cursor),
            Some(Token::Ident(word)) if matches!(
                word.as_str(),
                "float" | "half" | "int" | "uint" | "bool" | "vec2" | "vec3" | "vec4"
                | "float2" | "float3" | "float4" | "half2" | "half3" | "half4" | "auto"
            )
        );
        is_type && matches!(self.tokens.get(cursor + 1), Some(Token::Ident(_)))
    }

    fn parse_simple_assign_or_expr(&mut self) -> Result<Statement, String> {
        let saved = self.offset;
        if let Some(target) = self.eat_ident() {
            let swizzle = if self.eat_punct(".") { self.eat_ident() } else { None };
            if self.eat_punct("++") {
                return Ok(Statement::Assign {
                    target: target.clone(),
                    swizzle: None,
                    operator: AssignOp::Add,
                    value: Expression::Number(1.0),
                });
            }
            if self.eat_punct("--") {
                return Ok(Statement::Assign {
                    target: target.clone(),
                    swizzle: None,
                    operator: AssignOp::Sub,
                    value: Expression::Number(1.0),
                });
            }
            let operator = if self.eat_punct("=") {
                Some(AssignOp::Set)
            } else if self.eat_punct("+=") {
                Some(AssignOp::Add)
            } else if self.eat_punct("-=") {
                Some(AssignOp::Sub)
            } else if self.eat_punct("*=") {
                Some(AssignOp::Mul)
            } else if self.eat_punct("/=") {
                Some(AssignOp::Div)
            } else {
                None
            };
            if let Some(operator) = operator {
                let value = self.parse_expression()?;
                return Ok(Statement::Assign {
                    target,
                    swizzle,
                    operator,
                    value,
                });
            }
        }
        self.offset = saved;
        Ok(Statement::Expression(self.parse_expression()?))
    }

    fn parse_expression(&mut self) -> Result<Expression, String> {
        self.enter_depth()?;
        let result = self.parse_ternary();
        self.leave_depth();
        result
    }

    fn parse_ternary(&mut self) -> Result<Expression, String> {
        let condition = self.parse_or()?;
        if self.eat_punct("?") {
            self.bump_node()?;
            let when_true = self.parse_expression()?;
            if !self.eat_punct(":") {
                return Err("expected ':' in ternary expression".to_string());
            }
            let when_false = self.parse_expression()?;
            return Ok(Expression::Ternary(
                Box::new(condition),
                Box::new(when_true),
                Box::new(when_false),
            ));
        }
        Ok(condition)
    }

    fn parse_or(&mut self) -> Result<Expression, String> {
        let mut left = self.parse_and()?;
        while self.eat_punct("||") {
            self.bump_node()?;
            let right = self.parse_and()?;
            left = Expression::Binary(BinaryOp::Or, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expression, String> {
        let mut left = self.parse_equality()?;
        while self.eat_punct("&&") {
            self.bump_node()?;
            let right = self.parse_equality()?;
            left = Expression::Binary(BinaryOp::And, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_equality(&mut self) -> Result<Expression, String> {
        let mut left = self.parse_comparison()?;
        loop {
            let operator = if self.eat_punct("==") {
                BinaryOp::Equal
            } else if self.eat_punct("!=") {
                BinaryOp::NotEqual
            } else {
                break;
            };
            self.bump_node()?;
            let right = self.parse_comparison()?;
            left = Expression::Binary(operator, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_comparison(&mut self) -> Result<Expression, String> {
        let mut left = self.parse_additive()?;
        loop {
            let operator = if self.eat_punct("<=") {
                BinaryOp::LessEqual
            } else if self.eat_punct(">=") {
                BinaryOp::GreaterEqual
            } else if self.eat_punct("<") {
                BinaryOp::Less
            } else if self.eat_punct(">") {
                BinaryOp::Greater
            } else {
                break;
            };
            self.bump_node()?;
            let right = self.parse_additive()?;
            left = Expression::Binary(operator, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_additive(&mut self) -> Result<Expression, String> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let operator = if self.eat_punct("+") {
                BinaryOp::Add
            } else if self.eat_punct("-") {
                BinaryOp::Sub
            } else {
                break;
            };
            self.bump_node()?;
            let right = self.parse_multiplicative()?;
            left = Expression::Binary(operator, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> Result<Expression, String> {
        let mut left = self.parse_unary()?;
        loop {
            let operator = if self.eat_punct("*") {
                BinaryOp::Mul
            } else if self.eat_punct("/") {
                BinaryOp::Div
            } else if self.eat_punct("%") {
                BinaryOp::Mod
            } else {
                break;
            };
            self.bump_node()?;
            let right = self.parse_unary()?;
            left = Expression::Binary(operator, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expression, String> {
        if self.eat_punct("-") {
            self.enter_depth()?;
            self.bump_node()?;
            let inner = self.parse_unary();
            self.leave_depth();
            return Ok(Expression::Unary(UnaryOp::Negate, Box::new(inner?)));
        }
        if self.eat_punct("!") {
            self.enter_depth()?;
            self.bump_node()?;
            let inner = self.parse_unary();
            self.leave_depth();
            return Ok(Expression::Unary(UnaryOp::Not, Box::new(inner?)));
        }
        if self.eat_punct("+") {
            self.enter_depth()?;
            let inner = self.parse_unary();
            self.leave_depth();
            return inner;
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Result<Expression, String> {
        let mut expr = self.parse_primary()?;
        loop {
            if self.eat_punct(".") {
                let Some(member) = self.eat_ident() else {
                    return Err("expected member name after '.'".to_string());
                };
                self.bump_node()?;
                if self.eat_punct("(") {
                    let arguments = self.parse_arg_list()?;
                    expr = Expression::Method(Box::new(expr), member, arguments);
                } else {
                    expr = Expression::Field(Box::new(expr), member);
                }
                continue;
            }
            if self.eat_punct("[") {
                self.bump_node()?;
                let index = self.parse_expression()?;
                if !self.eat_punct("]") {
                    return Err("expected ']' after index expression".to_string());
                }
                expr = Expression::Index(Box::new(expr), Box::new(index));
                continue;
            }
            break;
        }
        Ok(expr)
    }

    fn parse_arg_list(&mut self) -> Result<Vec<Expression>, String> {
        let mut arguments = Vec::new();
        while !self.at_end() && !self.is_punct(")") {
            arguments.push(self.parse_expression()?);
            if !self.eat_punct(",") {
                break;
            }
        }
        if !self.eat_punct(")") {
            return Err("expected ')' after argument list".to_string());
        }
        Ok(arguments)
    }

    fn parse_primary(&mut self) -> Result<Expression, String> {
        self.bump_node()?;
        if self.eat_punct("(") {
            let inner = self.parse_expression()?;
            if !self.eat_punct(")") {
                return Err("expected ')' after parenthesized expression".to_string());
            }
            return Ok(inner);
        }
        match self.peek().cloned() {
            Some(Token::Number(number)) => {
                self.offset += 1;
                Ok(Expression::Number(number))
            }
            Some(Token::Ident(mut name)) => {
                self.offset += 1;
                while self.eat_punct("::") {
                    if let Some(next) = self.eat_ident() {
                        name = next;
                    }
                }
                if name == "true" {
                    return Ok(Expression::Bool(true));
                }
                if name == "false" {
                    return Ok(Expression::Bool(false));
                }
                if self.eat_punct("(") {
                    let arguments = self.parse_arg_list()?;
                    return Ok(Expression::Call(name, arguments));
                }
                Ok(Expression::Variable(name))
            }
            _ => Err("unexpected token in kernel expression".to_string()),
        }
    }
}
