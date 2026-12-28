//! Calls whose function is chosen as the shader runs: visible functions and their tables.
//!
//! Used by `entry`, `instructions`, `calls` and `constants`. Uses `translator`, `control_emit` and
//! the library's global numbering of functions (`function_number`). A function pointer is that
//! number, so a table is the memory of `u32` numbers the game's table object writes. Each function
//! that can be named is a SPIR-V function of its own, and a call is a switch over those that fit.
//!
//! Main parts, in order: `Callable`, writing the functions, `call_pointer`, and the table builtins.

use super::opcodes::op;
use super::translator::Translator;
use super::types::{GROUP_SPACE, THREAD_SPACE};
use crate::apple::graphics::metal_shaders::bitcode_model::{AirFunction, AirGlobalValue, AirModule, AirType};
use crate::apple::graphics::metal_shaders::function_number;

/// What the compiler appends to a function's name where a shader takes its address.
const REFERENCE: &str = ".MTL_VISIBLE_FN_REF";

/// A function a pointer can lead to, once written.
pub(super) struct Callable {
    number: u32,
    id: u32,
    parameters: Vec<u32>,
    result: u32,
}

/// The name of the function that `name` stands for.
pub(super) fn referred_name(name: &str) -> &str {
    name.strip_suffix(REFERENCE).unwrap_or(name)
}

/// The functions whose address `module` takes, though their bodies are in modules of their own.
pub(super) fn referred_functions(module: &AirModule) -> impl Iterator<Item = &str> {
    let declared = module.functions.iter();
    declared.filter_map(|function| function.name.strip_suffix(REFERENCE))
}

/// The functions of `module` whose address some value holds.
fn named_functions(module: &AirModule) -> Vec<&AirFunction> {
    let mut found: Vec<usize> = Vec::new();
    let mut note = |value: usize| {
        if let Some(AirGlobalValue::Function(index)) = module.global_values.get(value) {
            if !found.contains(index) {
                found.push(*index);
            }
        }
    };
    for function in &module.functions {
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            super::translator::each_operand(instruction, &mut note);
        }
    }
    found.sort_unstable();
    found
        .into_iter()
        .filter_map(|index| module.functions.get(index))
        .filter(|function| !function.is_declaration)
        .collect()
}

impl<'a> Translator<'a> {
    /// Writes every function a call through a pointer could reach.
    pub(super) fn write_linked_functions(&mut self) -> Result<(), String> {
        let own = self.module;
        for function in named_functions(own) {
            self.write_callable(own, function)?;
        }
        let linked = self.linked;
        for (name, module) in linked {
            let mut defined = module.functions.iter().filter(|function| !function.is_declaration);
            let function = defined
                .clone()
                .find(|function| function.name == *name)
                .or_else(|| defined.next())
                .ok_or_else(|| format!("linked function '{name}' has no body"))?;
            if self.callables.iter().any(|known| known.number == function_number(name)) {
                continue;
            }
            self.write_callable_named(module, function, name)?;
        }
        Ok(())
    }

    fn write_callable(&mut self, module: &'a AirModule, function: &'a AirFunction) -> Result<(), String> {
        self.write_callable_named(module, function, &function.name)
    }

    fn write_callable_named(
        &mut self,
        module: &'a AirModule,
        function: &'a AirFunction,
        name: &str,
    ) -> Result<(), String> {
        // A pointer into a caller's own memory cannot be followed into another function.
        let takes_local_memory = function.parameter_types.iter().any(|&parameter| {
            matches!(module.type_at(parameter), AirType::Pointer { address_space, .. } if matches!(*address_space, THREAD_SPACE | GROUP_SPACE))
        });
        if takes_local_memory {
            return Ok(());
        }
        // What the translator knows of types, globals and pointers belongs to one module.
        let own_module = std::mem::replace(&mut self.module, module);
        let types = std::mem::take(&mut self.type_cache);
        let pointers = std::mem::take(&mut self.pointers);
        let samplers = std::mem::take(&mut self.textures.fixed_sampler_of);
        let access = std::mem::take(&mut self.textures.access);
        let made = self.write_function(function, name);
        self.module = own_module;
        self.type_cache = types;
        self.pointers = pointers;
        self.textures.fixed_sampler_of = samplers;
        self.textures.access = access;
        made
    }

    fn write_function(&mut self, function: &'a AirFunction, name: &str) -> Result<(), String> {
        self.find_fixed_samplers();
        self.place_globals(&[function])?;
        self.function = function;
        self.values.clear();
        self.variables.clear();
        self.phis.clear();
        self.defined_in.clear();
        let result = match self.module.type_at(function.return_type) {
            AirType::Void => self.builder.type_void(),
            _ => self.value_type_of(function.return_type)?,
        };
        let parameters = function
            .parameter_types
            .iter()
            .map(|&parameter| self.value_type_of(parameter))
            .collect::<Result<Vec<_>, _>>()?;
        let id = self.builder.id();
        let given = self.builder.begin_function(id, result, &parameters);
        let first = self.module.global_values.len();
        for (index, value) in given.into_iter().enumerate() {
            self.values.insert(first + index, value);
        }
        self.write_body()?;
        self.builder.end_function();
        self.callables.push(Callable {
            number: function_number(name),
            id,
            parameters,
            result,
        });
        Ok(())
    }

    /// A call of whichever function the pointer's number names.
    pub(super) fn call_pointer(
        &mut self,
        result: Option<usize>,
        pointer: usize,
        arguments: &[usize],
    ) -> Result<(), String> {
        let number = self.value(pointer)?;
        let number = self.resized(number, 32);
        let values = arguments
            .iter()
            .map(|&argument| self.value(argument))
            .collect::<Result<Vec<_>, _>>()?;
        let kind = match result {
            Some(result) => {
                let type_index = self.air_type(result)?;
                self.value_type_of(type_index)?
            }
            None => self.builder.type_void(),
        };
        let given: Vec<u32> = values.iter().map(|&value| self.builder.type_of(value)).collect();
        let fitting: Vec<(u32, u32)> = self
            .callables
            .iter()
            .filter(|function| function.result == kind && function.parameters == given)
            .map(|function| (function.number, function.id))
            .collect();
        let merge = self.builder.id();
        let nothing = self.builder.id();
        let cases: Vec<(u32, u32)> = fitting.iter().map(|&(number, _)| (number, self.builder.id())).collect();
        self.builder.effect(op::SELECTION_MERGE, &[merge, 0]);
        let mut operands = vec![number, nothing];
        for &(literal, label) in &cases {
            operands.extend([literal, label]);
        }
        self.builder.terminate(op::SWITCH, &operands);
        let mut answers: Vec<u32> = Vec::new();
        for (&(_, function), &(_, label)) in fitting.iter().zip(&cases) {
            self.builder.label(label);
            let mut operands = vec![function];
            operands.extend(&values);
            let answer = self.builder.value(op::FUNCTION_CALL, kind, &operands);
            answers.extend([answer, label]);
            self.builder.branch(merge);
        }
        // An empty place in the table calls nothing and answers zero.
        self.builder.label(nothing);
        let zero = result.map(|_| self.zero(kind));
        self.builder.branch(merge);
        self.builder.label(merge);
        if let (Some(result), Some(zero)) = (result, zero) {
            answers.extend([zero, nothing]);
            let value = self.builder.value(op::PHI, kind, &answers);
            self.define(result, value);
        }
        Ok(())
    }

    /// A direct call of a function by the name its address has.
    pub(super) fn call_named(
        &mut self,
        result: Option<usize>,
        callee: &str,
        arguments: &[usize],
    ) -> Result<(), String> {
        let name = referred_name(callee);
        let number = function_number(name);
        let found = self.callables.iter().find(|function| function.number == number);
        let (id, kind) = found
            .map(|function| (function.id, function.result))
            .ok_or_else(|| format!("function '{name}' is not in the library"))?;
        let mut operands = vec![id];
        for &argument in arguments {
            operands.push(self.value(argument)?);
        }
        let answer = self.builder.value(op::FUNCTION_CALL, kind, &operands);
        if let Some(result) = result {
            self.define(result, answer);
        }
        Ok(())
    }

    /// `air.get_function_pointer_visible_function_table` and the tables' sizes.
    pub(super) fn table_builtin(
        &mut self,
        result: Option<usize>,
        name: &str,
        arguments: &[usize],
    ) -> Result<(), String> {
        let unknown = || format!("'air.{name}' has unknown arguments");
        let (Some(result), Some(&table)) = (result, arguments.first()) else {
            return Err(unknown());
        };
        let long = self.builder.type_int(64, false);
        let table = self.value(table)?;
        let table = self.resized(table, 64);
        // The entries are words from the table's address on, their count the word before it.
        let address = if name.starts_with("get_size") {
            let four = self.builder.constant_u64(4);
            self.builder.value(op::INTEGER_SUB, long, &[table, four])
        } else if name.starts_with("get_function_pointer") {
            let index = self.index_value(*arguments.get(1).ok_or_else(unknown)?)?;
            let index = self.builder.value(op::UNSIGNED_CONVERT, long, &[index]);
            let four = self.builder.constant_u64(4);
            let offset = self.builder.value(op::INTEGER_MUL, long, &[index, four]);
            self.builder.value(op::INTEGER_ADD, long, &[table, offset])
        } else {
            return Err(format!("'air.{name}' is not supported"));
        };
        let number = self.load_number(
            super::memory::Place::Physical(address),
            super::types::Number::Whole(32),
            false,
        )?;
        let type_index = self.air_type(result)?;
        let wanted = self.value_type_of(type_index)?;
        let width = self.builder.width_of(wanted);
        let value = self.resized(number, width);
        self.define(result, value);
        Ok(())
    }
}
