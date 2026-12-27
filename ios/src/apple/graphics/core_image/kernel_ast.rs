//! AST types, runtime values, and bound samplers for the Core Image kernel language.
//!
//! Used by `super::{kernel_language, kernel_eval, kernel_bitcode, custom_kernels}`. Uses
//! `super::raster::Raster`.
//!
//! Main parts, in order: loop limit constant, `ParsedKernel`/`Statement`/`Expression` AST,
//! `BoundSampler`, and `Value` conversion methods.

use super::raster::Raster;
use super::shapes::FilterMode;

pub(super) const MAX_LOOP_STEPS: usize = 4096;

/// Parameter kind declared by a parsed Core Image kernel function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ParamKind {
    Sampler,
    Sample,
    Destination,
    Scalar,
    Vector,
    Color,
}

/// One declared parameter of a parsed kernel function.
#[derive(Clone, Debug)]
pub(super) struct KernelParam {
    pub(super) name: String,
    pub(super) kind: ParamKind,
}

/// One parsed kernel function (from CIKL or MSL source).
#[derive(Clone, Debug)]
pub(super) struct ParsedKernel {
    pub(super) name: String,
    pub(super) return_components: usize,
    pub(super) params: Vec<KernelParam>,
    pub(super) body: Vec<Statement>,
}

/// Runtime scalar or vector value inside the kernel interpreter.
#[derive(Clone, Copy, Debug)]
pub(super) enum Value {
    Float(f32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    Bool(bool),
    SamplerIndex(usize),
}

/// Bound raster input passed into kernel evaluation for one pixel.
pub(super) struct BoundSampler<'a> {
    pub(super) raster: &'a Raster,
    pub(super) filter: FilterMode,
    pub(super) origin: [f32; 2],
    pub(super) size: [f32; 2],
}

#[derive(Clone, Debug)]
pub(super) enum Statement {
    Declare {
        name: String,
        init: Option<Expression>,
    },
    Assign {
        target: String,
        swizzle: Option<String>,
        operator: AssignOp,
        value: Expression,
    },
    Return(Option<Expression>),
    If {
        condition: Expression,
        then_body: Vec<Statement>,
        else_body: Vec<Statement>,
    },
    For {
        init: Option<Box<Statement>>,
        condition: Option<Expression>,
        step: Option<Box<Statement>>,
        body: Vec<Statement>,
    },
    While {
        condition: Expression,
        body: Vec<Statement>,
    },
    Expression(Expression),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum AssignOp {
    Set,
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Clone, Debug)]
pub(super) enum Expression {
    Number(f32),
    Bool(bool),
    Variable(String),
    Unary(UnaryOp, Box<Expression>),
    Binary(BinaryOp, Box<Expression>, Box<Expression>),
    Ternary(Box<Expression>, Box<Expression>, Box<Expression>),
    Field(Box<Expression>, String),
    Method(Box<Expression>, String, Vec<Expression>),
    Call(String, Vec<Expression>),
    Index(Box<Expression>, Box<Expression>),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum UnaryOp {
    Negate,
    Not,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
    NotEqual,
    And,
    Or,
}

impl Value {
    pub(super) fn as_f32(self) -> f32 {
        match self {
            Value::Float(number) => number,
            Value::Vec2(items) => items[0],
            Value::Vec3(items) => items[0],
            Value::Vec4(items) => items[0],
            Value::Bool(flag) => {
                if flag {
                    1.0
                } else {
                    0.0
                }
            }
            Value::SamplerIndex(index) => index as f32,
        }
    }

    pub(super) fn as_vec2(self) -> [f32; 2] {
        match self {
            Value::Float(number) => [number, number],
            Value::Vec2(items) => items,
            Value::Vec3(items) => [items[0], items[1]],
            Value::Vec4(items) => [items[0], items[1]],
            Value::Bool(flag) => {
                let number = if flag { 1.0 } else { 0.0 };
                [number, number]
            }
            Value::SamplerIndex(_) => [0.0, 0.0],
        }
    }

    pub(super) fn as_vec4(self) -> [f32; 4] {
        match self {
            Value::Float(number) => [number, number, number, number],
            Value::Vec2(items) => [items[0], items[1], 0.0, 1.0],
            Value::Vec3(items) => [items[0], items[1], items[2], 1.0],
            Value::Vec4(items) => items,
            Value::Bool(flag) => {
                let number = if flag { 1.0 } else { 0.0 };
                [number, number, number, number]
            }
            Value::SamplerIndex(_) => [0.0; 4],
        }
    }

    pub(super) fn as_bool(self) -> bool {
        match self {
            Value::Bool(flag) => flag,
            Value::Float(number) => number != 0.0,
            _ => true,
        }
    }

    pub(super) fn components(self) -> Vec<f32> {
        match self {
            Value::Float(number) => vec![number],
            Value::Vec2(items) => items.to_vec(),
            Value::Vec3(items) => items.to_vec(),
            Value::Vec4(items) => items.to_vec(),
            Value::Bool(flag) => vec![if flag { 1.0 } else { 0.0 }],
            Value::SamplerIndex(index) => vec![index as f32],
        }
    }

    pub(super) fn from_components(items: &[f32]) -> Value {
        match items.len() {
            0 => Value::Float(0.0),
            1 => Value::Float(items[0]),
            2 => Value::Vec2([items[0], items[1]]),
            3 => Value::Vec3([items[0], items[1], items[2]]),
            _ => Value::Vec4([items[0], items[1], items[2], items[3]]),
        }
    }
}
