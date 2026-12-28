//! Decoded LLVM and Apple AIR intermediate representation types shared by the decoder and emitter.
//!
//! Used by `bitcode.rs` to construct an `AirModule` from an LLVM bitstream and by the `air_*`
//! modules to translate its types, constants, metadata and instructions into GLSL ES.
//! Uses only `std::collections`.
//!
//! Main parts, in order: `AirType`, `AirConstant`, `AirGlobal`, `AirMetadataNode`, `AirInstruction`,
//! `AirBasicBlock`, `AirFunction`, `AirModule`, and lookup methods.

use std::collections::HashMap;

use super::bitcode_attributes::ParameterAlignments;

/// Decoded LLVM / Apple AIR type table entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AirType {
    Void,
    Half,
    /// The 16-bit float with the range of `float`, which the SPIR-V way tells from `half`.
    BFloat,
    Float,
    Double,
    Integer(u32),
    Pointer {
        pointee: Option<usize>,
        address_space: u32,
    },
    Vector {
        element: usize,
        count: u32,
    },
    Array {
        element: usize,
        count: u64,
    },
    Struct {
        fields: Vec<usize>,
        packed: bool,
    },
    Function {
        return_type: usize,
        parameters: Vec<usize>,
        variadic: bool,
    },
    Opaque(String),
    Metadata,
    Label,
    /// A type kind the translator does not know; it still holds its place in the table.
    Unknown,
}

/// Decoded LLVM constant value.
#[derive(Clone, Debug)]
pub(crate) enum AirConstant {
    /// `zeroinitializer`, `null`, `undef` or `poison`: all read as zero.
    Zero {
        type_index: usize,
    },
    Integer {
        type_index: usize,
        value: i64,
    },
    Float {
        type_index: usize,
        value: f32,
    },
    Aggregate {
        type_index: usize,
        elements: Vec<usize>,
    },
    /// A packed list of raw element bit patterns (arrays and vectors of numbers).
    Data {
        type_index: usize,
        values: Vec<u64>,
    },
    GetElementPtr {
        type_index: usize,
        source_type: Option<usize>,
        base: usize,
        indices: Vec<usize>,
    },
    Cast {
        type_index: usize,
        operand: usize,
    },
    Unsupported {
        type_index: usize,
    },
}

impl AirConstant {
    /// The settings of a sampler written in a shader: one number in older libraries, the first of
    /// two in newer ones.
    pub(crate) fn sampler_settings<'a>(&self, find: impl Fn(usize) -> Option<&'a AirConstant>) -> Option<u64> {
        match self {
            Self::Integer { value, .. } => Some(*value as u64),
            Self::Data { values, .. } => values.first().copied(),
            Self::Aggregate { elements, .. } => match find(*elements.first()?) {
                Some(Self::Integer { value, .. }) => Some(*value as u64),
                _ => None,
            },
            _ => None,
        }
    }

    /// Returns the LLVM type table index of this constant.
    pub(crate) fn type_index(&self) -> usize {
        match self {
            Self::Zero { type_index }
            | Self::Integer { type_index, .. }
            | Self::Float { type_index, .. }
            | Self::Aggregate { type_index, .. }
            | Self::Data { type_index, .. }
            | Self::GetElementPtr { type_index, .. }
            | Self::Cast { type_index, .. }
            | Self::Unsupported { type_index } => *type_index,
        }
    }
}

/// Decoded global variable entry in an LLVM module.
#[derive(Clone, Debug)]
pub(crate) struct AirGlobal {
    pub(crate) value_type: usize,
    pub(crate) address_space: u32,
    pub(crate) is_constant: bool,
    /// Value ID of the initial contents, when the global has any.
    pub(crate) initializer: Option<usize>,
}

/// Entry in the module's unified global value table.
#[derive(Clone, Debug)]
pub(crate) enum AirGlobalValue {
    Global(usize),
    Function(usize),
    Constant(AirConstant),
    /// Aliases and resolvers: they take a value ID but shaders do not use them.
    Other,
}

/// Decoded metadata node used for `!air.vertex`, `!air.fragment`, `!air.kernel`, and bindings.
#[derive(Clone, Debug)]
pub(crate) enum AirMetadataNode {
    String(String),
    Value {
        value_id: usize,
    },
    /// A number added after decoding, which has no constant of its own.
    Number(i64),
    Tuple(Vec<Option<usize>>),
    Other,
}

/// Decoded LLVM instruction inside a basic block.
#[derive(Clone, Debug)]
pub(crate) enum AirInstruction {
    BinaryOp {
        result_id: usize,
        opcode: u64,
        left: usize,
        right: usize,
    },
    Negate {
        result_id: usize,
        operand: usize,
    },
    Cast {
        result_id: usize,
        opcode: u64,
        operand: usize,
    },
    Compare {
        result_id: usize,
        predicate: u64,
        left: usize,
        right: usize,
    },
    Select {
        result_id: usize,
        condition: usize,
        true_value: usize,
        false_value: usize,
    },
    GetElementPtr {
        result_id: usize,
        source_type: Option<usize>,
        base: usize,
        indices: Vec<usize>,
    },
    Alloca {
        result_id: usize,
        element_type: usize,
        count: usize,
    },
    Load {
        result_id: usize,
        pointer: usize,
        /// Bytes the address is a multiple of; 0 when the bitcode does not say.
        alignment: u32,
    },
    Store {
        value: usize,
        pointer: usize,
        /// As `Load`'s.
        alignment: u32,
    },
    ExtractElement {
        result_id: usize,
        vector: usize,
        index: usize,
    },
    InsertElement {
        result_id: usize,
        vector: usize,
        element: usize,
        index: usize,
    },
    ShuffleVector {
        result_id: usize,
        first: usize,
        second: usize,
        mask: usize,
    },
    ExtractValue {
        result_id: usize,
        aggregate: usize,
        indices: Vec<u64>,
    },
    InsertValue {
        result_id: usize,
        aggregate: usize,
        element: usize,
        indices: Vec<u64>,
    },
    Call {
        result_id: Option<usize>,
        callee_name: String,
        arguments: Vec<usize>,
        /// For `llvm.mem*` only: bytes both pointers are multiples of; 0 for other calls.
        alignment: u32,
    },
    Phi {
        result_id: usize,
        incoming: Vec<(usize, usize)>,
    },
    /// A call through a computed address, as a function table gives.
    CallPointer {
        result_id: Option<usize>,
        pointer: usize,
        arguments: Vec<usize>,
    },
    Branch {
        target_block: usize,
    },
    CondBranch {
        condition: usize,
        true_block: usize,
        false_block: usize,
    },
    Switch {
        value: usize,
        default_block: usize,
        /// Value ID of each case's constant, and the block it jumps to.
        cases: Vec<(usize, usize)>,
    },
    Return {
        value: Option<usize>,
    },
    Unreachable,
}

/// One basic block of decoded instructions inside an AIR function.
#[derive(Clone, Debug, Default)]
pub(crate) struct AirBasicBlock {
    pub(crate) instructions: Vec<AirInstruction>,
}

/// One declared or defined function inside an LLVM / AIR module.
#[derive(Clone, Debug)]
pub(crate) struct AirFunction {
    pub(crate) name: String,
    pub(crate) return_type: usize,
    pub(crate) parameter_types: Vec<usize>,
    pub(crate) is_declaration: bool,
    pub(crate) local_constants: HashMap<usize, AirConstant>,
    pub(crate) value_types: HashMap<usize, usize>,
    pub(crate) blocks: Vec<AirBasicBlock>,
}

/// Complete decoded LLVM / Apple AIR module.
#[derive(Clone, Debug, Default)]
pub(crate) struct AirModule {
    pub(crate) types: Vec<AirType>,
    pub(crate) globals: Vec<AirGlobal>,
    pub(crate) functions: Vec<AirFunction>,
    pub(crate) global_values: Vec<AirGlobalValue>,
    pub(crate) metadata_nodes: Vec<AirMetadataNode>,
    pub(crate) named_metadata: HashMap<String, Vec<usize>>,
    pub(crate) parameter_alignments: ParameterAlignments,
}

impl AirModule {
    /// Looks up a type entry safely, returning `AirType::Void` if out of bounds.
    pub(crate) fn type_at(&self, index: usize) -> &AirType {
        self.types.get(index).unwrap_or(&AirType::Void)
    }

    /// Finds a type in the table, adding it when the module never spelled it out.
    pub(crate) fn type_index_of(&mut self, wanted: AirType) -> usize {
        match self.types.iter().position(|item| *item == wanted) {
            Some(index) => index,
            None => {
                self.types.push(wanted);
                self.types.len() - 1
            }
        }
    }

    /// The constant behind a module-level value ID.
    pub(crate) fn constant(&self, value_id: usize) -> Option<&AirConstant> {
        match self.global_values.get(value_id)? {
            AirGlobalValue::Constant(constant) => Some(constant),
            _ => None,
        }
    }

    /// Returns the string stored in a metadata node if it is `AirMetadataNode::String`.
    pub(crate) fn metadata_string(&self, node_id: usize) -> Option<&str> {
        match self.metadata_nodes.get(node_id) {
            Some(AirMetadataNode::String(text)) => Some(text.as_str()),
            _ => None,
        }
    }

    /// Returns the integer value of a `Metadata::Value` node referencing an integer constant.
    pub(crate) fn metadata_int(&self, node_id: usize) -> Option<i64> {
        match self.metadata_nodes.get(node_id) {
            Some(AirMetadataNode::Number(value)) => Some(*value),
            Some(AirMetadataNode::Value { value_id }) => match self.constant(*value_id)? {
                AirConstant::Integer { value, .. } => Some(*value),
                AirConstant::Zero { .. } => Some(0),
                _ => None,
            },
            _ => None,
        }
    }

    /// The value ID a metadata node stands for.
    pub(crate) fn metadata_value(&self, node_id: usize) -> Option<usize> {
        match self.metadata_nodes.get(node_id) {
            Some(AirMetadataNode::Value { value_id }) => Some(*value_id),
            _ => None,
        }
    }

    /// Returns the function name referenced by a `Metadata::Value` node, if any.
    pub(crate) fn metadata_function_name(&self, node_id: usize) -> Option<&str> {
        match self.metadata_nodes.get(node_id) {
            Some(AirMetadataNode::Value { value_id }) => match self.global_values.get(*value_id) {
                Some(AirGlobalValue::Function(function_index)) => self
                    .functions
                    .get(*function_index)
                    .map(|function| function.name.as_str()),
                _ => None,
            },
            _ => None,
        }
    }

    /// Returns the tuple elements of a metadata node, if it is a tuple.
    pub(crate) fn metadata_tuple(&self, node_id: usize) -> Option<&[Option<usize>]> {
        match self.metadata_nodes.get(node_id) {
            Some(AirMetadataNode::Tuple(items)) => Some(items.as_slice()),
            _ => None,
        }
    }
}
