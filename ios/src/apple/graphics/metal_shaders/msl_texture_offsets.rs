//! Pixel offsets a shader works out while it runs, as when they are handed to a function.
//!
//! GLSL ES takes only a constant offset when sampling, so such an offset moves the coordinate instead.
//! Used by `msl_textures`.

use super::msl_scope::Translator;
use super::msl_types::MslExpression;

impl Translator<'_> {
    /// Whether a value is only known while the shader runs: it names a variable or calls a function.
    pub(crate) fn changes_at_run_time(&self, expression: &MslExpression) -> bool {
        use MslExpression as Expression;
        match expression {
            Expression::IntLiteral(_) | Expression::FloatLiteral(_) | Expression::BoolLiteral(_) => false,
            // Constants of the whole program are kept apart from the names declared inside functions.
            Expression::Ident(name) => self.scopes.iter().any(|scope| scope.contains_key(name)),
            Expression::Unary { operand, .. } => self.changes_at_run_time(operand),
            Expression::Cast { expression, .. } => self.changes_at_run_time(expression),
            Expression::Member { receiver, .. } => self.changes_at_run_time(receiver),
            Expression::Binary { left, right, .. } => self.changes_at_run_time(left) || self.changes_at_run_time(right),
            Expression::Call { callee, arguments, .. } => {
                self.program.functions.iter().any(|function| function.name == *callee)
                    || arguments.iter().any(|argument| self.changes_at_run_time(argument))
            }
            _ => true,
        }
    }
}

/// `coordinate`, which has `total` lanes, moved by `offset` pixels of one level of the texture.
///
/// The offset has `lanes` lanes. A slice or a depth to compare with comes after them and stays.
pub(crate) fn moved_by_pixels(
    uniform: &str,
    coordinate: &str,
    offset: &str,
    level: &str,
    lanes: u32,
    total: u32,
) -> String {
    let across = if lanes == 2 { ".xy" } else { "" };
    let moved = format!("vec{lanes}({offset}) / vec{lanes}(textureSize({uniform}, {level}){across})");
    match total.saturating_sub(lanes) {
        0 => format!("({coordinate} + {moved})"),
        others => format!(
            "({coordinate} + vec{total}({moved}{}))",
            ", 0.0".repeat(others as usize)
        ),
    }
}
