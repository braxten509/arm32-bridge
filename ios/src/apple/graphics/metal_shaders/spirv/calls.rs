//! Every call a function makes: AIR's `air.*` builtins and LLVM's `llvm.*` ones, by their names.
//!
//! Used by `instructions`. Uses every builtin file. A name is its words joined by dots, the
//! operation first and the types of the values after it, such as `air.max.u.v4i32`.
//!
//! Main parts, in order: `call`, LLVM's intrinsics, AIR's builtins, then the few answered here.

use super::arguments::RootField;
use super::opcodes::{capability, op};
use super::translator::Translator;
use super::types::lanes_of;
use super::{Kind, SpirvNeeds};

/// LLVM's intrinsics that only tell its own optimiser something.
const SILENT: [&str; 6] = ["lifetime", "dbg", "assume", "experimental", "donothing", "invariant"];
/// The starts of the names of the questions a texture answers about itself.
const TEXTURE_QUESTIONS: [&str; 6] = [
    "get_width",
    "get_height",
    "get_depth",
    "get_array_size",
    "get_num_mip_levels",
    "get_num_samples",
];

impl Translator<'_> {
    pub(super) fn call(&mut self, result: Option<usize>, callee: &str, arguments: &[usize]) -> Result<(), String> {
        if let Some(name) = callee.strip_prefix("llvm.") {
            return self.llvm_intrinsic(result, name, arguments);
        }
        if let Some(name) = callee.strip_prefix("air.") {
            return self.air_builtin(result, name, arguments);
        }
        if callee.ends_with("MTL_VISIBLE_FN_REF") {
            return self.call_named(result, callee, arguments);
        }
        if callee.ends_with("MTL_CONTROL_POINT_FN") {
            return self.control_point(result, arguments);
        }
        // Metal's library keeps a few functions of two answers under names of its own.
        if let Some(name) = callee.strip_prefix("___metal_") {
            let head = name.split('_').next().unwrap_or(name);
            let head = match head {
                "fract" if arguments.len() == 2 => "fract_two",
                other => other,
            };
            if self.float_math(result, head, arguments)? {
                return Ok(());
            }
        }
        Err(format!("a call of '{callee}', which has no body, is not supported"))
    }

    /// `llvm.memcpy`, `llvm.memmove` and `llvm.memset`, with what their pointers are aligned to.
    pub(super) fn copy_call(&mut self, callee: &str, arguments: &[usize], alignment: u32) -> Result<(), String> {
        let &[to, other, length, ref rest @ ..] = arguments else {
            return Err(format!("'{callee}' has unknown arguments"));
        };
        // The old form gives the alignment as an argument before the volatile flag.
        let alignment = match rest {
            &[given, _] => self
                .constant_integer(given)
                .map_or(1, |given| given.clamp(1, 16) as u32),
            _ => alignment,
        };
        match callee.starts_with("llvm.memset") {
            true => self.copy_memory(to, None, Some(other), length, alignment),
            false => self.copy_memory(to, Some(other), None, length, alignment),
        }
    }

    fn llvm_intrinsic(&mut self, result: Option<usize>, name: &str, arguments: &[usize]) -> Result<(), String> {
        let mut words = name.split('.');
        let head = words.next().unwrap_or(name);
        let second = words.next().unwrap_or_default();
        let unsupported = || format!("'llvm.{name}' is not supported");
        if SILENT.contains(&head) {
            return Ok(());
        }
        if let ("expect" | "canonicalize", [value, ..]) = (head, arguments) {
            if let Some(result) = result {
                let value = self.value(*value)?;
                self.define(result, value);
            }
            return Ok(());
        }
        let (head, signed) = match (head, second) {
            ("uadd", "sat") => ("add_sat", false),
            ("sadd", "sat") => ("add_sat", true),
            ("usub", "sat") => ("sub_sat", false),
            ("ssub", "sat") => ("sub_sat", true),
            ("smax" | "smin" | "abs", _) => (head, true),
            ("nearbyint", _) => ("rint", false),
            _ => (head, false),
        };
        let number = arguments
            .first()
            .and_then(|&first| self.argument_number(first))
            .ok_or_else(unsupported)?;
        let handled = match number.is_float() {
            true => self.float_math(result, head, arguments)?,
            false => self.whole_math(result, head, signed, arguments)?,
        };
        match handled {
            true => Ok(()),
            false => Err(unsupported()),
        }
    }

    fn air_builtin(&mut self, result: Option<usize>, name: &str, arguments: &[usize]) -> Result<(), String> {
        let mut words = name.split('.');
        let head = words.next().unwrap_or(name);
        let second = words.next().unwrap_or_default();
        let starts = |prefix: &str| head.starts_with(prefix);
        match head {
            "atomic" if second == "fence" => {
                let flags = arguments.first().and_then(|&flags| self.constant_integer(flags));
                self.fence(flags);
                Ok(())
            }
            "atomic" => self.memory_atomic(result, name, arguments),
            _ if starts("atomic_") => self.texture_atomic(result, name, arguments),
            _ if starts("sample_") => self.sample(result, name, arguments),
            _ if starts("gather_") => self.gather(result, name, arguments),
            _ if starts("calculate_") => self.level_query(result, name, arguments),
            _ if starts("read_texture") => self.read_pixel(result, name, arguments),
            _ if starts("write_texture") => self.write_pixel(name, arguments),
            _ if starts("fence_") => {
                self.fence(None);
                Ok(())
            }
            _ if TEXTURE_QUESTIONS.iter().any(|question| starts(question)) => {
                self.texture_question(result, head, arguments)
            }
            "convert" => self.convert(result, name, arguments),
            "pack" => self.pack(result, name, arguments),
            "unpack" => self.unpack(result, name, arguments),
            "wg" => self.barrier(arguments, false),
            "simdgroup" => self.barrier(arguments, true),
            _ if starts("simdgroup_matrix") => self.matrix(result, name, arguments),
            "load" | "store" if second == "implicit_imageblock" => self.imageblock_builtin(result, name, arguments),
            "imageblock_data" => self.imageblock_builtin(result, name, arguments),
            "load" | "store" => self.coherent_access(result, head, arguments),
            _ if starts("simd_") || starts("quad_") => self.shared_operation(result, name, arguments),
            "discard_fragment" => self.discard(),
            "is_function_constant_defined" => self.constant_is_set(result, arguments),
            _ if starts("interpolate_") => self.interpolate(result, head, arguments),
            _ if name.contains("_mesh") => self.mesh_builtin(result, name, arguments),
            _ if name.contains("intersection") || head == "intersect" => self.ray_builtin(result, name, arguments),
            _ if name.contains("visible_function_table") => self.table_builtin(result, name, arguments),
            "get_read_sampler" => self.nothing_of_type(result),
            "get_sample_position" => self.sample_position(result, arguments),
            "any" | "all" => self.all_or_any(result, head == "all", arguments),
            _ => {
                // Fast and precise `atan2` answer differently, so the fast one keeps its name.
                let head = match head {
                    "fast_atan2" => head,
                    _ => head
                        .strip_prefix("fast_")
                        .or_else(|| head.strip_prefix("precise_"))
                        .unwrap_or(head),
                };
                let number = arguments
                    .first()
                    .and_then(|&first| self.argument_number(first))
                    .ok_or_else(|| format!("'air.{name}' is not supported"))?;
                let handled = match number.is_float() {
                    true => self.float_math(result, head, arguments)?,
                    false => self.whole_math(result, head, second == "s", arguments)?,
                };
                match handled {
                    true => Ok(()),
                    false => Err(format!("'air.{name}' is not supported")),
                }
            }
        }
    }

    /// `air.load.device_coherent.*` and `air.store.device_coherent.*`.
    fn coherent_access(&mut self, result: Option<usize>, head: &str, arguments: &[usize]) -> Result<(), String> {
        match (head, result, arguments) {
            ("load", Some(result), [pointer, ..]) => {
                let type_index = self.air_type(result)?;
                let value = self.load(*pointer, type_index, true)?;
                self.define(result, value);
                Ok(())
            }
            ("store", _, [value, pointer, ..]) => {
                let type_index = self.air_type(*value)?;
                let value = self.value(*value)?;
                self.store(*pointer, type_index, value, true)
            }
            _ => Err(format!("'air.{head}' has unknown arguments")),
        }
    }

    fn discard(&mut self) -> Result<(), String> {
        if self.kind != Kind::Fragment {
            return Ok(());
        }
        if self.options.demote {
            // The thread goes on as a helper, so its neighbours still have derivatives.
            self.builder.capability(capability::DEMOTE_TO_HELPER);
            self.needs.insert(SpirvNeeds::DEMOTE);
            self.builder.effect(op::DEMOTE_TO_HELPER_INVOCATION, &[]);
            return Ok(());
        }
        let always = self.builder.constant_bool(true);
        self.when(always, |translator| {
            translator.builder.terminate(op::KILL, &[]);
            Ok(())
        })
    }

    fn constant_is_set(&mut self, result: Option<usize>, arguments: &[usize]) -> Result<(), String> {
        let (Some(result), Some(&global)) = (result, arguments.first()) else {
            return Ok(());
        };
        let set = self.function_constant_bytes(global)?.is_some();
        let kind = self.air_type(result)?;
        let type_id = self.value_type_of(kind)?;
        let value = match self.builder.is_bool(type_id) {
            true => self.builder.constant_bool(set),
            false => self.builder.constant_number(type_id, u64::from(set)),
        };
        self.define(result, value);
        Ok(())
    }

    fn nothing_of_type(&mut self, result: Option<usize>) -> Result<(), String> {
        if let Some(result) = result {
            let kind = self.air_type(result)?;
            let type_id = self.value_type_of(kind)?;
            let value = self.zero(type_id);
            self.define(result, value);
        }
        Ok(())
    }

    fn sample_position(&mut self, result: Option<usize>, arguments: &[usize]) -> Result<(), String> {
        let (Some(result), Some(&sample)) = (result, arguments.first()) else {
            return Ok(());
        };
        let sample = self.index_value(sample)?;
        let value = self.root_element(RootField::SamplePositions, sample);
        self.define(result, value);
        Ok(())
    }

    fn all_or_any(&mut self, result: Option<usize>, all: bool, arguments: &[usize]) -> Result<(), String> {
        let (Some(result), Some(&argument)) = (result, arguments.first()) else {
            return Ok(());
        };
        let kind = self.air_type(argument)?;
        let (_, lanes) = lanes_of(self.module, kind).ok_or("'any' of an aggregate")?;
        let value = self.value(argument)?;
        let boolean = self.builder.type_bool();
        let code = if all { op::ALL } else { op::ANY };
        let answer = match lanes {
            1 => value,
            2..=4 => self.builder.value(code, boolean, &[value]),
            _ => {
                let join = if all { op::LOGICAL_AND } else { op::LOGICAL_OR };
                let mut answer = self.extract(boolean, value, 0);
                for lane in 1..lanes {
                    let next = self.extract(boolean, value, lane);
                    answer = self.builder.value(join, boolean, &[answer, next]);
                }
                answer
            }
        };
        self.define(result, answer);
        Ok(())
    }
}
