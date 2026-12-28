//! Barriers, atomics on memory and the functions threads of a SIMD or quad group share.
//!
//! Used by `library`. Uses `value`, `operators` and `convert`. Each becomes the builtin Apple's
//! compiler calls, with its memory order, scope and volatile mark after the values.
//!
//! Main parts, in order: barriers and fences, atomics, then the group functions.

use super::calls::Argument;
use super::convert::builtin_type;
use super::library::float_suffix;
use super::types::{Scalar, Type, THREADGROUP};
use super::value::{Lowerer, Operand, Place, Value};

/// AIR's memory scopes.
const SCOPE_GROUP: i64 = 1;
const SCOPE_DEVICE: i64 = 2;

impl Lowerer<'_> {
    /// A barrier, a fence or an atomic; `None` for anything else.
    pub(super) fn synchronisation(&mut self, name: &str, arguments: &[Argument]) -> Result<Option<Value>, String> {
        let nothing = Value::new(0, Type::Void);
        match name {
            "threadgroup_barrier" | "simdgroup_barrier" | "threadgroup_barrier_with_flags" => {
                let flags = match arguments.first() {
                    Some(argument) => self.argument_value(argument)?,
                    None => self.int_constant(Scalar::Int, 1),
                };
                let flags = self.convert(flags, &Type::Scalar(Scalar::Int))?;
                let scope = self.int_constant(Scalar::Int, SCOPE_GROUP);
                let call = match name {
                    "simdgroup_barrier" => "air.simdgroup.barrier",
                    _ => "air.wg.barrier",
                };
                self.body.call(None, call, vec![flags.id, scope.id]);
                Ok(Some(nothing))
            }
            "atomic_thread_fence" => {
                let flags = match arguments.first() {
                    Some(argument) => self.argument_value(argument)?,
                    None => self.int_constant(Scalar::Int, 1),
                };
                let flags = self.convert(flags, &Type::Scalar(Scalar::Int))?;
                let order = self.int_constant(Scalar::Int, 0);
                let scope = self.int_constant(Scalar::Int, SCOPE_DEVICE);
                self.body
                    .call(None, "air.atomic.fence", vec![flags.id, order.id, scope.id]);
                Ok(Some(nothing))
            }
            _ => match name
                .strip_prefix("atomic_")
                .and_then(|rest| rest.strip_suffix("_explicit"))
            {
                Some(operation) => self.atomic(operation, arguments).map(Some),
                None => Ok(None),
            },
        }
    }

    fn argument_value(&mut self, argument: &Argument) -> Result<Value, String> {
        let operand = argument.operand.clone().ok_or("a braced list is no value here")?;
        self.read(operand)
    }

    /// The atomic a pointer or reference leads to.
    fn atomic_place(&mut self, argument: &Argument) -> Result<Place, String> {
        match argument.operand.clone().ok_or("an atomic is wanted")? {
            Operand::Value(pointer) => match &pointer.kind {
                Type::Pointer(..) => self.dereference(&pointer),
                other => Err(format!("an atomic operation on a '{}'", other.metal_name())),
            },
            Operand::Place(place) => match &place.kind {
                Type::Pointer(..) | Type::Array(..) => {
                    let pointer = self.load_place(&place)?;
                    self.dereference(&pointer)
                }
                _ => Ok(place),
            },
        }
    }

    fn atomic(&mut self, operation: &str, arguments: &[Argument]) -> Result<Value, String> {
        let first = arguments.first().ok_or("an atomic is wanted")?;
        let place = self.atomic_place(first)?;
        let (Type::Atomic(scalar) | Type::Scalar(scalar)) = place.kind else {
            return Err(format!("an atomic operation on a '{}'", place.kind.metal_name()));
        };
        let where_kept = if place.space == THREADGROUP { "local" } else { "global" };
        let scope = if place.space == THREADGROUP {
            SCOPE_GROUP
        } else {
            SCOPE_DEVICE
        };
        let value_kind = match scalar {
            Scalar::Bool => Type::Scalar(Scalar::Uint),
            scalar => Type::Scalar(scalar),
        };
        let (operation, name) = match operation {
            "load" => ("load", "load"),
            "store" => ("store", "store"),
            "exchange" => ("xchg", "xchg"),
            "compare_exchange_weak" | "compare_exchange_strong" => ("cmpxchg", "cmpxchg.weak"),
            other => match other.strip_prefix("fetch_").and_then(|rest| {
                ["add", "sub", "min", "max", "and", "or", "xor"]
                    .into_iter()
                    .find(|known| *known == rest)
            }) {
                Some(known) => (known, known),
                None => return Err(format!("the atomic '{other}' is not supported")),
            },
        };
        let suffix = match (scalar, operation) {
            (Scalar::Float, _) => "f32".to_string(),
            (_, "load" | "store" | "xchg" | "cmpxchg") => format!("i{}", value_kind.size() * 8),
            _ => builtin_type(scalar, 1),
        };
        let call = format!("air.atomic.{where_kept}.{name}.{suffix}");
        let pointer = Value::new(place.address, Type::pointer(place.kind.clone(), place.space));
        let order = self.int_constant(Scalar::Int, 0);
        let scope = self.int_constant(Scalar::Int, scope);
        let volatile = self.int_constant(Scalar::Bool, 1);
        let mut given = vec![pointer.id];
        let mut expected = None;
        match operation {
            "load" => {}
            "cmpxchg" => {
                let second = arguments.get(1).ok_or("the expected value is wanted")?;
                let room = match second.operand.clone().ok_or("the expected value is wanted")? {
                    Operand::Value(pointer) => self.dereference(&pointer)?,
                    Operand::Place(place) => match &place.kind {
                        Type::Pointer(..) => {
                            let pointer = self.load_place(&place)?;
                            self.dereference(&pointer)?
                        }
                        _ => place,
                    },
                };
                let before = self.load_place(&room)?;
                let desired = self.argument_value(arguments.get(2).ok_or("a new value is wanted")?)?;
                let desired = self.convert(desired, &value_kind)?;
                given.extend([room.address, desired.id]);
                given.push(order.id);
                expected = Some(before);
            }
            _ => {
                let value = self.argument_value(arguments.get(1).ok_or("a value is wanted")?)?;
                let value = self.convert(value, &value_kind)?;
                given.push(value.id);
            }
        }
        given.extend([order.id, scope.id, volatile.id]);
        if operation == "store" {
            self.body.call(None, &call, given);
            return Ok(Value::new(0, Type::Void));
        }
        let type_index = self.builder.value_type(&value_kind);
        let old = self.body.call(Some(type_index), &call, given).unwrap_or_default();
        let old = Value::new(old, value_kind);
        match expected {
            // Metal answers whether the value was the expected one.
            Some(before) => {
                let before = self.convert(before, &old.kind)?;
                self.compare_values("==", old, before)
            }
            None => self.convert(old, &Type::Scalar(scalar)),
        }
    }

    /// `simd_sum`, `quad_shuffle_xor` and their kin.
    pub(super) fn group_function(&mut self, name: &str, values: &[Value]) -> Result<Value, String> {
        let operation = name.split_once('_').map_or(name, |(_, rest)| rest);
        let truth = Type::Scalar(Scalar::Bool);
        if matches!(operation, "is_first" | "is_helper_thread") {
            let call = format!("air.{name}");
            return Ok(self.builtin(&call, &truth, &[]));
        }
        if operation == "active_threads_mask" {
            let call = format!("air.{name}.i64");
            return Ok(self.group_mask(&call, &[]));
        }
        let first = values
            .first()
            .ok_or_else(|| format!("'{name}' is given nothing"))?
            .clone();
        match operation {
            "all" | "any" => {
                let first = self.convert(first, &truth)?;
                let call = format!("air.{name}");
                Ok(self.builtin(&call, &truth, &[&first]))
            }
            "ballot" => {
                let first = self.convert(first, &truth)?;
                let call = format!("air.{name}.i64");
                Ok(self.group_mask(&call, &[&first]))
            }
            _ => {
                let Some((scalar, count)) = first.kind.numbers() else {
                    return Err(format!("'{name}' of what is no number"));
                };
                let suffix = match scalar.is_float() {
                    true => float_suffix(scalar, count),
                    false => builtin_type(scalar, count),
                };
                let call = format!("air.{name}.{suffix}");
                let kind = first.kind.loaded();
                let mut given = vec![first];
                // A fill's second value is data like the first; what else follows counts lanes.
                let data = if operation.starts_with("shuffle_and_fill") {
                    2
                } else {
                    1
                };
                for (at, value) in values.iter().enumerate().skip(1) {
                    let wanted = match at < data {
                        true => kind.clone(),
                        false => Type::Scalar(Scalar::Ushort),
                    };
                    given.push(self.convert(value.clone(), &wanted)?);
                }
                let parts: Vec<&Value> = given.iter().collect();
                Ok(self.builtin(&call, &kind, &parts))
            }
        }
    }

    /// A `simd_vote`, which is a 64-bit mask in AIR.
    fn group_mask(&mut self, call: &str, given: &[&Value]) -> Value {
        self.builtin(call, &Type::Scalar(Scalar::Ulong), given)
    }
}
