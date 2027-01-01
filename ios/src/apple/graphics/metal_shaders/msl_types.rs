//! Metal Shading Language (MSL) syntax tree types.
//!
//! Used by `msl_parser.rs` and `msl_statement_parser.rs` to build an `MslProgram`, which the
//! `msl_to_glsl`, `msl_statements` and `msl_expressions` modules translate. Uses `ShaderStage`
//! from the parent module.
//!
//! Main parts, in order: address space and attribute enums, then type, struct, function,
//! statement and expression nodes.

use std::collections::HashMap;

use super::{FunctionConstant, ShaderStage};

/// Metal pointer or variable address space qualifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AddressSpace {
    None,
    Constant,
    Device,
    Thread,
    Threadgroup,
}

/// Parsed `[[...]]` attribute attached to an MSL parameter or struct field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MslAttribute {
    Position,
    PointSize,
    PointCoord,
    FrontFacing,
    VertexId,
    InstanceId,
    BaseVertex,
    BaseInstance,
    StageIn,
    Flat,
    /// Blended in a straight line on the screen, whatever the distance.
    Straight,
    Attribute(u32),
    Buffer(u32),
    Threadgroup(u32),
    Texture(u32),
    Sampler(u32),
    Color(u32),
    Index(u32),
    Id(u32),
    RenderTargetArrayIndex,
    ViewportArrayIndex,
    GridOrigin,
    /// `[[grid_size]]`, the size of the stage-in region.
    GridSize,
    FunctionConstant(u32),
    Depth,
    User(String),
    SampleId,
    SampleMask,
    PrimitiveId,
    ClipDistance,
    ThreadsPerGrid,
    ThreadgroupsPerGrid,
    ThreadPositionInGrid,
    ThreadgroupPositionInGrid,
    ThreadPositionInThreadgroup,
    ThreadsPerThreadgroup,
    /// The size the dispatch named, which groups cut off at the grid's edge do not have.
    DispatchThreadsPerThreadgroup,
    ThreadIndexInThreadgroup,
    ThreadIndexInSimdgroup,
    ThreadsPerSimdgroup,
    SimdgroupIndexInThreadgroup,
    SimdgroupsPerThreadgroup,
    ThreadExecutionWidth,
    ThreadIndexInQuadgroup,
    QuadgroupIndexInThreadgroup,
    QuadgroupsPerThreadgroup,
    Other(String),
    /// An argument the variants above do not keep, as a `function_constant`'s name or a
    /// `threadgroup`'s place. Only the lowering to AIR reads these.
    Detail(&'static str, String),
}

/// Parsed MSL type reference (scalar, vector, matrix, texture, sampler, pointer, or struct).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MslType {
    pub(crate) name: String,
    pub(crate) template_arguments: Vec<String>,
    pub(crate) is_pointer: bool,
    pub(crate) is_reference: bool,
    /// The lengths of an array, the outermost first; none for a single value.
    pub(crate) dimensions: Vec<String>,
}

impl MslType {
    /// A type that is only a name.
    pub(crate) fn plain(name: &str) -> Self {
        Self {
            name: name.to_string(),
            template_arguments: Vec::new(),
            is_pointer: false,
            is_reference: false,
            dimensions: Vec::new(),
        }
    }
}

/// One field inside an MSL `struct` declaration.
#[derive(Clone, Debug)]
pub(crate) struct MslField {
    pub(crate) address_space: AddressSpace,
    pub(crate) is_const: bool,
    pub(crate) field_type: MslType,
    pub(crate) name: String,
    pub(crate) attributes: Vec<MslAttribute>,
}

/// Top-level MSL `struct` definition.
#[derive(Clone, Debug)]
pub(crate) struct MslStruct {
    pub(crate) name: String,
    /// What a `template<...>` before it leaves open.
    pub(crate) template_parameters: Vec<String>,
    /// Optional default text for each template parameter (e.g. `int Rows = Cols`).
    pub(crate) template_defaults: Vec<Option<String>>,
    pub(crate) fields: Vec<MslField>,
}

/// Top-level MSL `constant` or `constexpr` declaration.
#[derive(Clone, Debug)]
pub(crate) struct MslGlobal {
    pub(crate) value_type: MslType,
    pub(crate) name: String,
    pub(crate) initializer: Option<MslExpression>,
}

/// A constant the game may set when it asks for a function, and the bytes it gave.
#[derive(Clone, Debug)]
pub(crate) struct MslFunctionConstant {
    pub(crate) constant: FunctionConstant,
    pub(crate) value_type: MslType,
    pub(crate) given: Option<Vec<u8>>,
}

/// One parameter in an MSL function signature.
#[derive(Clone, Debug)]
pub(crate) struct MslParameter {
    pub(crate) address_space: AddressSpace,
    pub(crate) parameter_type: MslType,
    pub(crate) name: String,
    pub(crate) attributes: Vec<MslAttribute>,
    pub(crate) is_const: bool,
    pub(crate) default_value: Option<MslExpression>,
}

/// Top-level MSL function (either an entry point or a helper function).
#[derive(Clone, Debug)]
pub(crate) struct MslFunction {
    pub(crate) stage: Option<ShaderStage>,
    /// What a `template<...>` before it leaves open.
    pub(crate) template_parameters: Vec<String>,
    /// Names for types that follow from the open parts, in the order they are worked out: defaults
    /// of the template and `using` lines of the body.
    pub(crate) computed_types: Vec<(String, MslType)>,
    pub(crate) return_type: MslType,
    pub(crate) name: String,
    pub(crate) parameters: Vec<MslParameter>,
    pub(crate) body: Vec<MslStatement>,
}

/// A sampler written in the shader, with its settings packed as Apple's compiler does.
#[derive(Clone, Debug)]
pub(crate) struct MslSampler {
    pub(crate) name: String,
    pub(crate) settings: u64,
}

/// Complete parsed MSL translation unit.
#[derive(Clone, Debug, Default)]
pub(crate) struct MslProgram {
    pub(crate) structs: Vec<MslStruct>,
    pub(crate) globals: Vec<MslGlobal>,
    pub(crate) constants: Vec<MslFunctionConstant>,
    pub(crate) samplers: Vec<MslSampler>,
    pub(crate) type_aliases: HashMap<String, MslType>,
    /// Names given to a function's type, as for a table: the result, then the parameters.
    pub(crate) function_types: HashMap<String, Vec<MslType>>,
    pub(crate) functions: Vec<MslFunction>,
    /// Those marked `[[visible]]` or `[[stitchable]]`, which function tables can hold.
    pub(crate) visible: Vec<String>,
    /// Functions the parser gave up on, with the reason: they matter only if something calls them.
    pub(crate) unread: HashMap<String, String>,
}

/// A name being declared, with array lengths of its own and its first value.
#[derive(Clone, Debug)]
pub(crate) struct MslVariable {
    pub(crate) name: String,
    pub(crate) dimensions: Vec<String>,
    pub(crate) is_reference: bool,
    pub(crate) initializer: Option<MslExpression>,
}

/// One statement inside an MSL function body.
#[derive(Clone, Debug)]
pub(crate) enum MslStatement {
    Block(Vec<MslStatement>),
    VariableDeclaration {
        variable_type: MslType,
        declarations: Vec<MslVariable>,
    },
    /// The same in `threadgroup` memory.
    Shared {
        variable_type: MslType,
        declarations: Vec<MslVariable>,
    },
    Expression(MslExpression),
    Return(Option<MslExpression>),
    If {
        condition: MslExpression,
        then_branch: Box<MslStatement>,
        else_branch: Option<Box<MslStatement>>,
    },
    While {
        condition: MslExpression,
        body: Box<MslStatement>,
    },
    DoWhile {
        body: Box<MslStatement>,
        condition: MslExpression,
    },
    For {
        initializer: Option<Box<MslStatement>>,
        condition: Option<MslExpression>,
        step: Option<MslExpression>,
        body: Box<MslStatement>,
    },
    Switch {
        expression: MslExpression,
        cases: Vec<(Option<MslExpression>, Vec<MslStatement>)>,
    },
    Break,
    Continue,
    Discard,
    Sampler(MslSampler),
    Empty,
}

/// One expression inside an MSL statement or initializer.
#[derive(Clone, Debug)]
pub(crate) enum MslExpression {
    IntLiteral(String),
    FloatLiteral(String),
    BoolLiteral(bool),
    Ident(String),
    Unary {
        operator: String,
        operand: Box<MslExpression>,
        is_postfix: bool,
    },
    Binary {
        operator: String,
        left: Box<MslExpression>,
        right: Box<MslExpression>,
    },
    Ternary {
        condition: Box<MslExpression>,
        then_expression: Box<MslExpression>,
        else_expression: Box<MslExpression>,
    },
    Call {
        callee: String,
        /// Those written out, as in `convert<float>(x)`.
        template_arguments: Vec<String>,
        arguments: Vec<MslExpression>,
    },
    MethodCall {
        receiver: Box<MslExpression>,
        method: String,
        arguments: Vec<MslExpression>,
    },
    Member {
        receiver: Box<MslExpression>,
        field: String,
    },
    Index {
        receiver: Box<MslExpression>,
        index: Box<MslExpression>,
    },
    Cast {
        target_type: MslType,
        expression: Box<MslExpression>,
    },
    InitializerList(Vec<MslExpression>),
    /// `.field = value` inside a braced list.
    NamedInitializer {
        field: String,
        value: Box<MslExpression>,
    },
    /// `as_type<T>(x)`: the same bits seen as another type.
    Bitcast {
        target_type: MslType,
        expression: Box<MslExpression>,
    },
}
