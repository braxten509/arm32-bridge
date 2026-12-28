//! Atomics on buffers and threadgroup memory, barriers and fences.
//!
//! Used by `calls`. Uses `memory`, `texture_access` and `translator`. Metal's orders are all
//! relaxed, so an atomic orders nothing by itself; a barrier or fence names what it orders.
//!
//! Main parts, in order: `memory_atomic`, the float add, then `barrier` and `fence`.

use super::memory::{Place, SCOPE_DEVICE, SCOPE_WORKGROUP};
use super::opcodes::{capability, op, storage};
use super::texture_access::atomic_code;
use super::translator::Translator;
use super::types::{lanes_of, Number, GROUP_SPACE};
use super::{Kind, SpirvNeeds};

const SCOPE_SUBGROUP: u32 = 3;
const SEMANTICS_ACQUIRE_RELEASE: u32 = 0x8;
const SEMANTICS_BUFFERS: u32 = 0x40;
const SEMANTICS_WORKGROUP: u32 = 0x100;
const SEMANTICS_IMAGES: u32 = 0x800;
/// The bits of Metal's `mem_flags`.
const FLAG_DEVICE: i64 = 1;
const FLAG_THREADGROUP: i64 = 2;
const FLAG_TEXTURE: i64 = 4;
const FLAG_IMAGEBLOCK: i64 = 8;

/// What one atomic does to its word.
#[derive(Clone, Copy)]
struct Atomic {
    /// The instruction for a load, a store or a read-modify-write; zero for a float add.
    code: u16,
    value: Option<u32>,
    /// The value a comparison expects.
    expected: Option<u32>,
    scope: u32,
    float: bool,
    wide: bool,
}

impl Translator<'_> {
    /// `air.atomic.<global|local>.<operation>[.<sign>].<type>`.
    pub(super) fn memory_atomic(
        &mut self,
        result: Option<usize>,
        name: &str,
        arguments: &[usize],
    ) -> Result<(), String> {
        let parts: Vec<&str> = name.split('.').collect();
        let operation = parts.get(2).copied().unwrap_or_default();
        let signed = parts.get(3) == Some(&"s");
        let kind_name = parts.last().copied().unwrap_or_default();
        let (float, wide) = (kind_name == "f32", kind_name == "i64");
        let short = || format!("'{name}' has too few arguments");
        let &pointer = arguments.first().ok_or_else(short)?;
        let scope = match self.space_of(pointer)? {
            GROUP_SPACE => SCOPE_WORKGROUP,
            _ => SCOPE_DEVICE,
        };
        let number = match (float, wide) {
            (true, _) => Number::Float,
            (false, true) => Number::Whole(64),
            _ => Number::Whole(32),
        };
        let number_type = self.number_type(number);
        let mut atomic = Atomic {
            code: op::ATOMIC_LOAD,
            value: None,
            expected: None,
            scope,
            float,
            wide,
        };
        // The expected value of a comparison lies in thread memory.
        let mut expected_place = None;
        match operation {
            "load" => {}
            "store" => {
                atomic.code = op::ATOMIC_STORE;
                atomic.value = Some(self.value(*arguments.get(1).ok_or_else(short)?)?);
            }
            "cmpxchg" => {
                let &expected = arguments.get(1).ok_or_else(short)?;
                let &desired = arguments.get(2).ok_or_else(short)?;
                let type_index = self.air_type(desired)?;
                let held = self.load(expected, type_index, false)?;
                atomic.code = op::ATOMIC_COMPARE_EXCHANGE;
                atomic.expected = Some(held);
                atomic.value = Some(self.value(desired)?);
                expected_place = Some((expected, type_index));
            }
            _ => {
                let value = self.value(*arguments.get(1).ok_or_else(short)?)?;
                atomic.value = Some(value);
                atomic.code = match (float, operation) {
                    (true, "add") => 0,
                    (true, "sub") => {
                        atomic.value = Some(self.builder.value(op::FLOAT_NEGATE, number_type, &[value]));
                        0
                    }
                    _ => atomic_code(operation, signed).ok_or_else(|| format!("atomic '{name}' is not supported"))?,
                };
            }
        }
        if wide {
            self.builder.capability(capability::INT64_ATOMICS);
            self.needs.insert(SpirvNeeds::INT64_ATOMICS);
        }
        if atomic.code != op::ATOMIC_LOAD && self.space_of(pointer)? != GROUP_SPACE {
            self.writes_buffers = true;
        }
        let answered = (atomic.code != op::ATOMIC_STORE).then_some(number_type);
        let old = self.access(pointer, answered, &mut |translator, place| {
            translator.atomic_at(place, atomic)
        })?;
        if let (Some(old), Some((expected, type_index))) = (old, expected_place) {
            self.store(expected, type_index, old, false)?;
        }
        if let (Some(result), Some(old)) = (result, old) {
            let kind = self.air_type(result)?;
            let (wanted, _) = lanes_of(self.module, kind).ok_or("an atomic that gives an aggregate")?;
            let value = match wanted.is_float() {
                true => old,
                false => {
                    let type_id = self.number_type(wanted);
                    let width = self.builder.width_of(type_id);
                    self.resized(old, width)
                }
            };
            self.define(result, value);
        }
        Ok(())
    }

    fn atomic_at(&mut self, place: Place, atomic: Atomic) -> Result<Option<u32>, String> {
        let width = if atomic.wide { 64 } else { 32 };
        let whole = self.builder.type_int(width, false);
        let float = self.builder.type_f32();
        let native_float = atomic.code == 0 && self.options.atomic_float && matches!(place, Place::Physical(_));
        let held = if native_float { float } else { whole };
        let pointer = match place {
            Place::Physical(address) => {
                let pointer_type = self.builder.type_pointer(storage::PHYSICAL_STORAGE_BUFFER, held);
                self.builder
                    .value(op::CONVERT_UNSIGNED_TO_POINTER, pointer_type, &[address])
            }
            Place::Words { .. } if atomic.wide => {
                return Err("a 64-bit atomic in threadgroup memory".to_string());
            }
            Place::Words { .. } => self.word_pointer(place),
        };
        let scope = self.builder.constant_u32(atomic.scope);
        let relaxed = self.builder.constant_u32(0);
        // Values travel as whole numbers; a float is its bits.
        let bits = |translator: &mut Self, value: Option<u32>| {
            let value = value.ok_or("an atomic without a value")?;
            Ok::<u32, String>(match atomic.float {
                true => translator.bitcast(whole, value),
                false => translator.resized(value, width),
            })
        };
        let old = match atomic.code {
            0 if native_float => {
                self.builder.capability(capability::ATOMIC_FLOAT32_ADD);
                self.needs.insert(SpirvNeeds::ATOMIC_FLOAT);
                let value = atomic.value.ok_or("an atomic without a value")?;
                let operands = [pointer, scope, relaxed, value];
                return Ok(Some(self.builder.value(op::ATOMIC_FLOAT_ADD, float, &operands)));
            }
            0 => {
                let value = atomic.value.ok_or("an atomic without a value")?;
                self.float_add(pointer, atomic.scope, value)
            }
            op::ATOMIC_LOAD => self.builder.value(op::ATOMIC_LOAD, whole, &[pointer, scope, relaxed]),
            op::ATOMIC_STORE => {
                let value = bits(self, atomic.value)?;
                self.builder.effect(op::ATOMIC_STORE, &[pointer, scope, relaxed, value]);
                return Ok(None);
            }
            op::ATOMIC_COMPARE_EXCHANGE => {
                let value = bits(self, atomic.value)?;
                let expected = bits(self, atomic.expected)?;
                let operands = [pointer, scope, relaxed, relaxed, value, expected];
                self.builder.value(op::ATOMIC_COMPARE_EXCHANGE, whole, &operands)
            }
            code => {
                let value = bits(self, atomic.value)?;
                self.builder.value(code, whole, &[pointer, scope, relaxed, value])
            }
        };
        Ok(Some(match atomic.float {
            true => self.bitcast(float, old),
            false => old,
        }))
    }

    /// Adds by exchanging until no other thread came between; gives the old bits.
    fn float_add(&mut self, pointer: u32, scope: u32, added: u32) -> u32 {
        let word = self.builder.type_u32();
        let float = self.builder.type_f32();
        let boolean = self.builder.type_bool();
        let scope = self.builder.constant_u32(scope);
        let relaxed = self.builder.constant_u32(0);
        let (header, body, again, merge) = (
            self.builder.id(),
            self.builder.id(),
            self.builder.id(),
            self.builder.id(),
        );
        self.builder.branch(header);
        self.builder.label(header);
        self.builder.effect(op::LOOP_MERGE, &[merge, again, 0]);
        self.builder.branch(body);
        self.builder.label(body);
        let old = self.builder.value(op::ATOMIC_LOAD, word, &[pointer, scope, relaxed]);
        let number = self.bitcast(float, old);
        let sum = self.builder.value(op::FLOAT_ADD, float, &[number, added]);
        let sum = self.bitcast(word, sum);
        let operands = [pointer, scope, relaxed, relaxed, sum, old];
        let found = self.builder.value(op::ATOMIC_COMPARE_EXCHANGE, word, &operands);
        let done = self.builder.value(op::INTEGER_EQUAL, boolean, &[found, old]);
        self.builder.terminate(op::BRANCH_CONDITIONAL, &[done, merge, again]);
        self.builder.label(again);
        self.builder.branch(header);
        self.builder.label(merge);
        old
    }

    /// What a set of Metal's memory flags orders.
    fn memory_semantics(&self, flags: i64) -> u32 {
        let mut semantics = 0;
        for (flag, bits) in [
            (FLAG_DEVICE, SEMANTICS_BUFFERS),
            (FLAG_THREADGROUP, SEMANTICS_WORKGROUP),
            (FLAG_TEXTURE, SEMANTICS_IMAGES),
            (FLAG_IMAGEBLOCK, SEMANTICS_IMAGES),
        ] {
            if flags & flag != 0 {
                semantics |= bits;
            }
        }
        match semantics {
            0 => 0,
            _ => semantics | SEMANTICS_ACQUIRE_RELEASE,
        }
    }

    /// `air.wg.barrier` and `air.simdgroup.barrier`: all wait, and what the flags name is seen.
    pub(super) fn barrier(&mut self, arguments: &[usize], subgroup: bool) -> Result<(), String> {
        let flags = arguments
            .first()
            .and_then(|&flags| self.constant_integer(flags))
            .unwrap_or(FLAG_DEVICE | FLAG_THREADGROUP | FLAG_TEXTURE);
        let semantics = self.memory_semantics(flags);
        let memory = match flags & !FLAG_THREADGROUP {
            0 => SCOPE_WORKGROUP,
            _ => SCOPE_DEVICE,
        };
        if subgroup {
            self.builder.capability(capability::GROUP_NON_UNIFORM);
            self.needs.insert(SpirvNeeds::SUBGROUP_BASIC);
        } else if !matches!(self.kind, Kind::Kernel | Kind::Object | Kind::Mesh) {
            return Err("a threadgroup barrier outside a kernel".to_string());
        }
        let execution = self
            .builder
            .constant_u32(if subgroup { SCOPE_SUBGROUP } else { SCOPE_WORKGROUP });
        let memory = self.builder.constant_u32(memory);
        let semantics = self.builder.constant_u32(semantics);
        self.builder
            .effect(op::CONTROL_BARRIER, &[execution, memory, semantics]);
        Ok(())
    }

    /// `air.atomic.fence` and `air.fence_texture_*`: order without waiting.
    pub(super) fn fence(&mut self, flags: Option<i64>) {
        let semantics = self.memory_semantics(flags.unwrap_or(FLAG_TEXTURE));
        if semantics == 0 {
            return;
        }
        let scope = self.builder.constant_u32(SCOPE_DEVICE);
        let semantics = self.builder.constant_u32(semantics);
        self.builder.effect(op::MEMORY_BARRIER, &[scope, semantics]);
    }
}
