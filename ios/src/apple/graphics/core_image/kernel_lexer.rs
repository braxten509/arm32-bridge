//! Bounded lexer for Core Image Kernel Language (CIKL) and CoreImage Metal source text.
//!
//! Used by `super::kernel_language`. Uses only the standard library.
//!
//! Main parts, in order: `Token` and `tokenize`.

const MAX_TOKENS: usize = 32_768;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Token {
    Ident(String),
    Number(f32),
    Punct(String),
}

pub(super) fn tokenize(source: &str) -> Result<Vec<Token>, String> {
    let bytes = source.as_bytes();
    let mut index = 0;
    let mut tokens = Vec::new();
    while index < bytes.len() {
        if tokens.len() >= MAX_TOKENS {
            return Err("Core Image kernel source exceeds token limit".to_string());
        }
        let byte = bytes[index];
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        if byte == b'/' && index + 1 < bytes.len() && bytes[index + 1] == b'/' {
            index += 2;
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if byte == b'/' && index + 1 < bytes.len() && bytes[index + 1] == b'*' {
            index += 2;
            while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/') {
                index += 1;
            }
            index = (index + 2).min(bytes.len());
            continue;
        }
        if byte == b'#' {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if byte == b'"' {
            index += 1;
            while index < bytes.len() && bytes[index] != b'"' {
                if bytes[index] == b'\\' {
                    index += 1;
                }
                index += 1;
            }
            index = (index + 1).min(bytes.len());
            continue;
        }
        if byte.is_ascii_alphabetic() || byte == b'_' {
            let start = index;
            while index < bytes.len() && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_') {
                index += 1;
            }
            tokens.push(Token::Ident(source[start..index].to_string()));
            continue;
        }
        if byte.is_ascii_digit() || (byte == b'.' && index + 1 < bytes.len() && bytes[index + 1].is_ascii_digit()) {
            let start = index;
            while index < bytes.len() && (bytes[index].is_ascii_digit() || bytes[index] == b'.') {
                index += 1;
            }
            if index < bytes.len() && (bytes[index] == b'e' || bytes[index] == b'E') {
                index += 1;
                if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
                    index += 1;
                }
                while index < bytes.len() && bytes[index].is_ascii_digit() {
                    index += 1;
                }
            }
            let text = &source[start..index];
            if index < bytes.len() && matches!(bytes[index], b'f' | b'F' | b'h' | b'H' | b'u' | b'U') {
                index += 1;
            }
            tokens.push(Token::Number(text.parse::<f32>().unwrap_or(0.0)));
            continue;
        }
        if index + 1 < bytes.len() {
            let pair = &source[index..index + 2];
            if matches!(
                pair,
                "==" | "!=" | "<=" | ">=" | "&&" | "||" | "+=" | "-=" | "*=" | "/=" | "::" | "++" | "--"
            ) {
                tokens.push(Token::Punct(pair.to_string()));
                index += 2;
                continue;
            }
        }
        tokens.push(Token::Punct((byte as char).to_string()));
        index += 1;
    }
    Ok(tokens)
}
