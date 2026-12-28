//! The state of one module being written, and how an AIR value is found again as a SPIR-V id.
//!
//! Used by every other part of the translator. Uses `module_builder`, `pointers`, `arguments`,
//! `stage_outputs`, `textures` and `bitcode_model`.
//!
//! Main parts, in order: `Kind` of entry point, `Translator` with what it keeps, the values of the
//! function being written (kept in variables when another block reads them), and small helpers.

use std::collections::{HashMap, HashSet};

use super::arguments::Arguments;
use super::function_tables::Callable;
use super::mesh::Ending;
use super::module_builder::Builder;
use super::opcodes::op;
use super::pointers::PointerState;
use super::stage_inputs::Inputs;
use super::stage_outputs::Outputs;
use super::tessellation::Patch;
use super::textures::Textures;
use super::{SpirvGeometry, SpirvNeeds, SpirvOptions};
use crate::apple::graphics::metal_shaders::bitcode_model::{AirConstant, AirFunction, AirInstruction, AirModule};
use crate::apple::graphics::metal_shaders::ConstantValues;

/// What kind of entry point is being written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Vertex,
    Fragment,
    Kernel,
    /// A `[[patch]]` vertex function: tessellation evaluation, with a control stage made here.
    PostTessellation,
    Object,
    Mesh,
}

/// The state of one SPIR-V module being written from one AIR module.
pub(super) struct Translator<'a> {
    pub module: &'a AirModule,
    /// The function whose instructions are being written.
    pub function: &'a AirFunction,
    pub kind: Kind,
    pub builder: Builder,
    pub options: &'a SpirvOptions,
    pub constants: &'a ConstantValues,
    pub needs: SpirvNeeds,
    pub type_cache: HashMap<usize, u32>,
    /// SSA values of the current function by AIR value id.
    pub values: HashMap<usize, u32>,
    /// Values that other blocks read, by AIR value id: their variable and its type.
    pub variables: HashMap<usize, (u32, u32)>,
    /// The values that are phis, which are always read from their variable.
    pub phis: HashSet<usize>,
    pub defined_in: HashMap<usize, usize>,
    /// The AIR block being written.
    pub block: usize,
    pub pointers: PointerState,
    pub textures: Textures,
    pub arguments: Arguments,
    pub inputs: Inputs,
    pub outputs: Outputs,
    /// The specialization constant of the threads per group, once declared.
    pub group_size: Option<u32>,
    pub writes_buffers: bool,
    pub writes_images: bool,
    pub reads_colors: u32,
    /// Ray query objects by AIR value id.
    pub queries: HashMap<usize, u32>,
    /// The functions written for calls through pointers, and the libraries' own linked ones.
    pub callables: Vec<Callable>,
    pub linked: &'a [(String, AirModule)],
    /// The entry function's id.
    pub main: u32,
    pub patch: Patch,
    pub ending: Ending,
    pub geometry: Option<SpirvGeometry>,
    /// Whether fragments of one pixel are being held in order.
    pub ordered: bool,
}

impl<'a> Translator<'a> {
    pub fn new(
        module: &'a AirModule,
        function: &'a AirFunction,
        kind: Kind,
        options: &'a SpirvOptions,
        constants: &'a ConstantValues,
    ) -> Self {
        Self {
            module,
            function,
            kind,
            builder: Builder::new(),
            options,
            constants,
            needs: SpirvNeeds::default(),
            type_cache: HashMap::new(),
            values: HashMap::new(),
            variables: HashMap::new(),
            phis: HashSet::new(),
            defined_in: HashMap::new(),
            block: 0,
            pointers: PointerState::default(),
            textures: Textures::default(),
            arguments: Arguments::default(),
            inputs: Inputs::default(),
            outputs: Outputs::default(),
            group_size: None,
            writes_buffers: false,
            writes_images: false,
            reads_colors: 0,
            queries: HashMap::new(),
            callables: Vec::new(),
            linked: &[],
            main: 0,
            patch: Patch::default(),
            ending: Ending::default(),
            geometry: None,
            ordered: false,
        }
    }

    /// The AIR type of a value of the current function or of the module.
    pub fn air_type(&self, value_id: usize) -> Result<usize, String> {
        if let Some(&type_index) = self.function.value_types.get(&value_id) {
            return Ok(type_index);
        }
        if let Some(constant) = self.module.constant(value_id) {
            return Ok(constant.type_index());
        }
        self.global_pointer_type(value_id)
            .ok_or_else(|| format!("AIR value {value_id} has no type"))
    }

    pub fn find_constant(&self, value_id: usize) -> Option<&'a AirConstant> {
        let function: &'a AirFunction = self.function;
        let module: &'a AirModule = self.module;
        function
            .local_constants
            .get(&value_id)
            .or_else(|| module.constant(value_id))
    }

    /// The number behind a constant value.
    pub fn constant_integer(&self, value_id: usize) -> Option<i64> {
        match self.find_constant(value_id)? {
            AirConstant::Integer { value, .. } => Some(*value),
            AirConstant::Zero { .. } => Some(0),
            _ => None,
        }
    }

    /// The SPIR-V id of an AIR value, made from a constant or read from its variable when needed.
    pub fn value(&mut self, value_id: usize) -> Result<u32, String> {
        if let Some(&(variable, type_id)) = self.variables.get(&value_id) {
            if self.phis.contains(&value_id) || self.defined_in.get(&value_id) != Some(&self.block) {
                return Ok(self.builder.value(op::LOAD, type_id, &[variable]));
            }
        }
        if let Some(&known) = self.values.get(&value_id) {
            return Ok(known);
        }
        self.constant(value_id, 0)
    }

    /// Records the SPIR-V id that an instruction's result is.
    pub fn define(&mut self, value_id: usize, id: u32) {
        self.values.insert(value_id, id);
        if let Some(&(variable, _)) = self.variables.get(&value_id) {
            self.builder.effect(op::STORE, &[variable, id]);
        }
    }

    /// Makes a variable for every value that another block reads, and for every phi.
    pub fn declare_crossing_values(&mut self) -> Result<(), String> {
        let function: &'a AirFunction = self.function;
        self.defined_in.clear();
        self.variables.clear();
        self.phis.clear();
        for (block, contents) in function.blocks.iter().enumerate() {
            for instruction in &contents.instructions {
                if let Some(result) = result_of(instruction) {
                    self.defined_in.insert(result, block);
                    if matches!(instruction, AirInstruction::Phi { .. }) {
                        self.phis.insert(result);
                    }
                }
            }
        }
        let mut crossing: Vec<usize> = self.phis.iter().copied().collect();
        for (block, contents) in function.blocks.iter().enumerate() {
            for instruction in &contents.instructions {
                // A phi reads its values at the end of the blocks it names.
                if let AirInstruction::Phi { incoming, .. } = instruction {
                    for &(value, from) in incoming {
                        if self.defined_in.get(&value).is_some_and(|&defined| defined != from) {
                            crossing.push(value);
                        }
                    }
                    continue;
                }
                each_operand(instruction, |value| {
                    if self.defined_in.get(&value).is_some_and(|&defined| defined != block) {
                        crossing.push(value);
                    }
                });
            }
        }
        crossing.sort_unstable();
        crossing.dedup();
        for value in crossing {
            let type_index = self.air_type(value)?;
            // Objects that cannot be kept in variables are found again where they are read.
            let type_id = self.value_type_of(type_index)?;
            let variable = self.builder.local(type_id);
            self.variables.insert(value, (variable, type_id));
        }
        Ok(())
    }

    /// An `if` around what `inside` writes.
    pub fn when(&mut self, condition: u32, inside: impl FnOnce(&mut Self) -> Result<(), String>) -> Result<(), String> {
        let (yes, merge) = (self.builder.id(), self.builder.id());
        self.builder.effect(op::SELECTION_MERGE, &[merge, 0]);
        self.builder.terminate(op::BRANCH_CONDITIONAL, &[condition, yes, merge]);
        self.builder.label(yes);
        inside(self)?;
        self.builder.branch(merge);
        self.builder.label(merge);
        Ok(())
    }

    pub fn extract(&mut self, type_id: u32, composite: u32, index: u32) -> u32 {
        self.builder.value(op::COMPOSITE_EXTRACT, type_id, &[composite, index])
    }

    pub fn construct(&mut self, type_id: u32, parts: &[u32]) -> u32 {
        self.builder.value(op::COMPOSITE_CONSTRUCT, type_id, parts)
    }

    /// The same value in every lane of a vector type.
    pub fn splat(&mut self, type_id: u32, value: u32) -> u32 {
        match self.builder.lanes_of(type_id) {
            1 => value,
            lanes => {
                let parts = vec![value; lanes as usize];
                self.construct(type_id, &parts)
            }
        }
    }

    pub fn bitcast(&mut self, type_id: u32, value: u32) -> u32 {
        if self.builder.type_of(value) == type_id {
            return value;
        }
        self.builder.value(op::BITCAST, type_id, &[value])
    }
}

/// The value an instruction gives, if any.
pub(super) fn result_of(instruction: &AirInstruction) -> Option<usize> {
    use AirInstruction::*;
    match instruction {
        BinaryOp { result_id, .. }
        | Negate { result_id, .. }
        | Cast { result_id, .. }
        | Compare { result_id, .. }
        | Select { result_id, .. }
        | GetElementPtr { result_id, .. }
        | Alloca { result_id, .. }
        | Load { result_id, .. }
        | ExtractElement { result_id, .. }
        | InsertElement { result_id, .. }
        | ShuffleVector { result_id, .. }
        | ExtractValue { result_id, .. }
        | InsertValue { result_id, .. }
        | Phi { result_id, .. } => Some(*result_id),
        Call { result_id, .. } | CallPointer { result_id, .. } => *result_id,
        Store { .. } | Branch { .. } | CondBranch { .. } | Switch { .. } | Return { .. } | Unreachable => None,
    }
}

/// Every value an instruction reads.
pub(super) fn each_operand(instruction: &AirInstruction, mut work: impl FnMut(usize)) {
    use AirInstruction::*;
    match instruction {
        BinaryOp { left, right, .. } | Compare { left, right, .. } => {
            work(*left);
            work(*right);
        }
        Negate { operand, .. } | Cast { operand, .. } => work(*operand),
        Select {
            condition,
            true_value,
            false_value,
            ..
        } => [*condition, *true_value, *false_value].into_iter().for_each(work),
        GetElementPtr { base, indices, .. } => {
            work(*base);
            indices.iter().copied().for_each(work);
        }
        Alloca { count, .. } => work(*count),
        Load { pointer, .. } => work(*pointer),
        Store { value, pointer, .. } => {
            work(*value);
            work(*pointer);
        }
        ExtractElement { vector, index, .. } => {
            work(*vector);
            work(*index);
        }
        InsertElement {
            vector, element, index, ..
        } => [*vector, *element, *index].into_iter().for_each(work),
        ShuffleVector { first, second, .. } => {
            work(*first);
            work(*second);
        }
        ExtractValue { aggregate, .. } => work(*aggregate),
        InsertValue { aggregate, element, .. } => {
            work(*aggregate);
            work(*element);
        }
        Call { arguments, .. } => arguments.iter().copied().for_each(work),
        CallPointer { pointer, arguments, .. } => {
            work(*pointer);
            arguments.iter().copied().for_each(work);
        }
        Phi { incoming, .. } => incoming.iter().for_each(|&(value, _)| work(value)),
        CondBranch { condition, .. } => work(*condition),
        Switch { value, .. } => work(*value),
        Return { value } => value.iter().copied().for_each(work),
        Branch { .. } | Unreachable => {}
    }
}
