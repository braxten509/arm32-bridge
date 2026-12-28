//! `air.simd_*` and `air.quad_*`: what the threads of a SIMD group or a quad group share.
//!
//! Used by `calls`. Uses `stage_inputs` for the thread's place and `translator`. A quad group is
//! the four lanes of a SIMD group that agree but for their lowest two bits. Narrow numbers are
//! widened to 32 bits around each instruction, so no extended subgroup types are needed.
//!
//! Main parts, in order: `shared_operation`, ballots and votes, shuffles, then reductions.

use super::opcodes::{builtin, capability, op};
use super::translator::Translator;
use super::types::{lanes_of, Number};
use super::{Kind, SpirvNeeds};

const SCOPE: u32 = 3;
const REDUCE: u32 = 0;
const INCLUSIVE: u32 = 1;
const EXCLUSIVE: u32 = 2;
const CLUSTERED: u32 = 3;
const QUAD: u32 = 4;

impl Translator<'_> {
    /// A function of the thread's group. `name` is what follows `air.`.
    pub(super) fn shared_operation(
        &mut self,
        result: Option<usize>,
        name: &str,
        arguments: &[usize],
    ) -> Result<(), String> {
        let head = name.split('.').next().unwrap_or(name);
        let signed = name.split('.').nth(1) == Some("s");
        let (quad, operation) = match head.strip_prefix("quad_") {
            Some(rest) => (true, rest),
            None => (false, head.strip_prefix("simd_").unwrap_or(head)),
        };
        let Some(result) = result else {
            return Ok(());
        };
        self.builder.capability(capability::GROUP_NON_UNIFORM);
        self.needs.insert(SpirvNeeds::SUBGROUP_BASIC);
        let value = match operation {
            "is_helper_thread" => self.helper_thread(),
            "is_first" if !quad => {
                let boolean = self.builder.type_bool();
                let scope = self.builder.constant_u32(SCOPE);
                self.builder.value(op::GROUP_NON_UNIFORM_ELECT, boolean, &[scope])
            }
            "is_first" => {
                let lane = self.quad_lane();
                let first = self.first_of_quad();
                let boolean = self.builder.type_bool();
                self.builder.value(op::INTEGER_EQUAL, boolean, &[lane, first])
            }
            "ballot" | "active_threads_mask" => {
                let predicate = match arguments.first() {
                    Some(&argument) => self.value(argument)?,
                    None => self.builder.constant_bool(true),
                };
                self.ballot(predicate, quad, result)?
            }
            "all" | "any" => {
                let &argument = arguments.first().ok_or("a vote without a voter")?;
                let predicate = self.value(argument)?;
                self.vote(predicate, operation == "all", quad)
            }
            _ => self.group_value(operation, signed, quad, arguments)?,
        };
        self.define(result, value);
        Ok(())
    }

    fn helper_thread(&mut self) -> u32 {
        let boolean = self.builder.type_bool();
        if self.kind != Kind::Fragment {
            return self.builder.constant_bool(false);
        }
        self.builtin_input(builtin::HELPER_INVOCATION, boolean)
    }

    /// The thread's number in its SIMD group.
    pub(super) fn lane_number(&mut self) -> u32 {
        let word = self.builder.type_u32();
        self.builtin_input(builtin::SUBGROUP_LOCAL_INVOCATION_ID, word)
    }

    fn group_size(&mut self) -> u32 {
        let word = self.builder.type_u32();
        self.builtin_input(builtin::SUBGROUP_SIZE, word)
    }

    fn quad_lane(&mut self) -> u32 {
        let word = self.builder.type_u32();
        let lane = self.lane_number();
        let three = self.builder.constant_u32(QUAD - 1);
        self.builder.value(op::BITWISE_AND, word, &[lane, three])
    }

    /// The first lane of the thread's quad group.
    fn quad_base(&mut self) -> u32 {
        let word = self.builder.type_u32();
        let lane = self.lane_number();
        let keep = self.builder.constant_u32(!(QUAD - 1));
        self.builder.value(op::BITWISE_AND, word, &[lane, keep])
    }

    fn ballot_words(&mut self, predicate: u32) -> u32 {
        self.builder.capability(capability::GROUP_NON_UNIFORM_BALLOT);
        self.needs.insert(SpirvNeeds::SUBGROUP_BALLOT);
        let word = self.builder.type_u32();
        let four = self.builder.type_vector(word, 4);
        let scope = self.builder.constant_u32(SCOPE);
        self.builder
            .value(op::GROUP_NON_UNIFORM_BALLOT, four, &[scope, predicate])
    }

    /// The four bits of a ballot that are the thread's quad.
    fn quad_bits(&mut self, predicate: u32) -> u32 {
        let word = self.builder.type_u32();
        let words = self.ballot_words(predicate);
        let low = self.extract(word, words, 0);
        let base = self.quad_base();
        let four = self.builder.constant_u32(QUAD);
        self.builder
            .value(op::BIT_FIELD_UNSIGNED_EXTRACT, word, &[low, base, four])
    }

    fn first_of_quad(&mut self) -> u32 {
        let always = self.builder.constant_bool(true);
        let bits = self.quad_bits(always);
        let word = self.builder.type_u32();
        self.builder.glsl(super::opcodes::glsl::FIND_INTEGER_LSB, word, &[bits])
    }

    fn ballot(&mut self, predicate: u32, quad: bool, result: usize) -> Result<u32, String> {
        let kind = self.air_type(result)?;
        let (number, _) = lanes_of(self.module, kind).ok_or("a mask of odd type")?;
        let type_id = self.number_type(number);
        let width = self.builder.width_of(type_id);
        let mask = if quad {
            self.quad_bits(predicate)
        } else {
            let word = self.builder.type_u32();
            let words = self.ballot_words(predicate);
            let low = self.extract(word, words, 0);
            if number.bits() > 32 {
                let high = self.extract(word, words, 1);
                let (low, high) = (self.resized(low, 64), self.resized(high, 64));
                let long = self.builder.type_of(low);
                let by = self.builder.constant_number(long, 32);
                let raised = self.builder.value(op::SHIFT_LEFT_LOGICAL, long, &[high, by]);
                self.builder.value(op::BITWISE_OR, long, &[low, raised])
            } else {
                low
            }
        };
        let moved = self.resized(mask, width);
        Ok(self.cut(moved, number.bits()))
    }

    fn vote(&mut self, predicate: u32, all: bool, quad: bool) -> u32 {
        let boolean = self.builder.type_bool();
        let scope = self.builder.constant_u32(SCOPE);
        if quad {
            let code = match all {
                true => op::GROUP_NON_UNIFORM_LOGICAL_AND,
                false => op::GROUP_NON_UNIFORM_LOGICAL_OR,
            };
            return self.clustered(code, boolean, predicate);
        }
        self.builder.capability(capability::GROUP_NON_UNIFORM_VOTE);
        self.needs.insert(SpirvNeeds::SUBGROUP_VOTE);
        let code = match all {
            true => op::GROUP_NON_UNIFORM_ALL,
            false => op::GROUP_NON_UNIFORM_ANY,
        };
        self.builder.value(code, boolean, &[scope, predicate])
    }

    fn clustered(&mut self, code: u16, type_id: u32, value: u32) -> u32 {
        self.builder.capability(capability::GROUP_NON_UNIFORM_CLUSTERED);
        self.needs.insert(SpirvNeeds::SUBGROUP_QUAD);
        let scope = self.builder.constant_u32(SCOPE);
        let four = self.builder.constant_u32(QUAD);
        self.builder.value(code, type_id, &[scope, CLUSTERED, value, four])
    }

    fn shuffled(&mut self, type_id: u32, value: u32, from: u32) -> u32 {
        self.builder.capability(capability::GROUP_NON_UNIFORM_SHUFFLE);
        self.needs.insert(SpirvNeeds::SUBGROUP_SHUFFLE);
        let scope = self.builder.constant_u32(SCOPE);
        self.builder
            .value(op::GROUP_NON_UNIFORM_SHUFFLE, type_id, &[scope, value, from])
    }

    /// An operation whose answer has the type of its first argument.
    fn group_value(&mut self, operation: &str, signed: bool, quad: bool, arguments: &[usize]) -> Result<u32, String> {
        let &first = arguments.first().ok_or("a group operation without a value")?;
        let type_index = self.air_type(first)?;
        let (number, _) = lanes_of(self.module, type_index).ok_or("a group value of odd type")?;
        let given = self.value(first)?;
        let narrow_type = self.builder.type_of(given);
        let wide = self.widened_for_group(given, number, signed);
        let type_id = self.builder.type_of(wide);
        let second = match arguments.get(1) {
            // The other vector of a fill, or the lane or distance.
            Some(&argument) if operation.starts_with("shuffle_and_fill") => {
                let value = self.value(argument)?;
                Some(self.widened_for_group(value, number, signed))
            }
            Some(&argument) => Some(self.index_value(argument)?),
            None => None,
        };
        let need_second = || second.ok_or_else(|| format!("'{operation}' needs a lane"));
        let made = match operation {
            "broadcast_first" if !quad => {
                self.builder.capability(capability::GROUP_NON_UNIFORM_BALLOT);
                self.needs.insert(SpirvNeeds::SUBGROUP_BALLOT);
                let scope = self.builder.constant_u32(SCOPE);
                self.builder
                    .value(op::GROUP_NON_UNIFORM_BROADCAST_FIRST, type_id, &[scope, wide])
            }
            "broadcast_first" => {
                let base = self.quad_base();
                let place = self.first_of_quad();
                let word = self.builder.type_u32();
                let from = self.builder.value(op::INTEGER_ADD, word, &[base, place]);
                self.shuffled(type_id, wide, from)
            }
            "broadcast" if quad => {
                self.builder.capability(capability::GROUP_NON_UNIFORM_QUAD);
                self.needs.insert(SpirvNeeds::SUBGROUP_QUAD);
                let scope = self.builder.constant_u32(SCOPE);
                let lane = need_second()?;
                self.builder
                    .value(op::GROUP_NON_UNIFORM_QUAD_BROADCAST, type_id, &[scope, wide, lane])
            }
            "broadcast" => {
                let lane = need_second()?;
                self.shuffled(type_id, wide, lane)
            }
            "shuffle" | "shuffle_xor" | "shuffle_up" | "shuffle_down" | "shuffle_rotate_up" | "shuffle_rotate_down" => {
                let by = need_second()?;
                let from = self.source_lane(operation, quad, by);
                self.shuffled(type_id, wide, from)
            }
            "shuffle_and_fill_up" | "shuffle_and_fill_down" => {
                let by = *arguments.get(2).ok_or("a fill without a distance")?;
                let by = self.index_value(by)?;
                let block = match arguments.get(3) {
                    Some(&block) => Some(self.index_value(block)?),
                    None => None,
                };
                let down = operation.ends_with("down");
                self.filled(type_id, wide, need_second()?, by, block, quad, down)
            }
            _ => self.reduction(operation, signed, quad, number, wide)?,
        };
        Ok(self.narrowed_from_group(made, narrow_type, number))
    }

    /// Where a shuffle takes a thread's value from.
    fn source_lane(&mut self, operation: &str, quad: bool, by: u32) -> u32 {
        let word = self.builder.type_u32();
        let boolean = self.builder.type_bool();
        let lane = self.lane_number();
        // The place in the group the move stays inside, and where that group starts.
        let (within, base, size) = if quad {
            let size = self.builder.constant_u32(QUAD);
            (self.quad_lane(), self.quad_base(), size)
        } else {
            (lane, self.builder.constant_u32(0), self.group_size())
        };
        match operation {
            "shuffle" if !quad => by,
            "shuffle" => {
                let three = self.builder.constant_u32(QUAD - 1);
                let held = self.builder.value(op::BITWISE_AND, word, &[by, three]);
                self.builder.value(op::INTEGER_ADD, word, &[base, held])
            }
            "shuffle_xor" => self.builder.value(op::BITWISE_XOR, word, &[lane, by]),
            "shuffle_up" => {
                // Lanes that would take from below the group keep their own.
                let moved = self.builder.value(op::INTEGER_SUB, word, &[lane, by]);
                let stays = self.builder.value(op::UNSIGNED_LESS_THAN, boolean, &[within, by]);
                self.builder.value(op::SELECT, word, &[stays, lane, moved])
            }
            "shuffle_down" => {
                let moved = self.builder.value(op::INTEGER_ADD, word, &[lane, by]);
                let reached = self.builder.value(op::INTEGER_ADD, word, &[within, by]);
                let fits = self.builder.value(op::UNSIGNED_LESS_THAN, boolean, &[reached, size]);
                self.builder.value(op::SELECT, word, &[fits, moved, lane])
            }
            _ => {
                let turned = match operation {
                    "shuffle_rotate_up" => {
                        let back = self.builder.value(op::UNSIGNED_MOD, word, &[by, size]);
                        self.builder.value(op::INTEGER_SUB, word, &[size, back])
                    }
                    _ => by,
                };
                let sum = self.builder.value(op::INTEGER_ADD, word, &[within, turned]);
                let place = self.builder.value(op::UNSIGNED_MOD, word, &[sum, size]);
                self.builder.value(op::INTEGER_ADD, word, &[base, place])
            }
        }
    }

    /// A shuffle whose gap is filled from a second value.
    #[allow(clippy::too_many_arguments)]
    fn filled(
        &mut self,
        type_id: u32,
        data: u32,
        filling: u32,
        by: u32,
        block: Option<u32>,
        quad: bool,
        down: bool,
    ) -> u32 {
        let word = self.builder.type_u32();
        let boolean = self.builder.type_bool();
        let lane = self.lane_number();
        let size = match (block, quad) {
            (Some(block), _) => block,
            (None, true) => self.builder.constant_u32(QUAD),
            (None, false) => self.group_size(),
        };
        let within = self.builder.value(op::UNSIGNED_MOD, word, &[lane, size]);
        let base = self.builder.value(op::INTEGER_SUB, word, &[lane, within]);
        let (target, inside) = if down {
            let target = self.builder.value(op::INTEGER_ADD, word, &[within, by]);
            let inside = self.builder.value(op::UNSIGNED_LESS_THAN, boolean, &[target, size]);
            (target, inside)
        } else {
            let target = self.builder.value(op::INTEGER_SUB, word, &[within, by]);
            let inside = self
                .builder
                .value(op::UNSIGNED_GREATER_THAN_EQUAL, boolean, &[within, by]);
            (target, inside)
        };
        // Past an end, the place wraps into the filling.
        let wrap = if down { op::INTEGER_SUB } else { op::INTEGER_ADD };
        let other = self.builder.value(wrap, word, &[target, size]);
        let place = self.builder.value(op::SELECT, word, &[inside, target, other]);
        let from = self.builder.value(op::INTEGER_ADD, word, &[base, place]);
        let first = self.shuffled(type_id, data, from);
        let second = self.shuffled(type_id, filling, from);
        let condition = match self.builder.lanes_of(type_id) {
            1 => inside,
            lanes => {
                let truths = self.builder.type_vector(boolean, lanes);
                self.splat(truths, inside)
            }
        };
        self.builder.value(op::SELECT, type_id, &[condition, first, second])
    }

    /// `sum`, `product`, `min`, `max`, `and`, `or`, `xor` and the running sums and products.
    fn reduction(
        &mut self,
        operation: &str,
        signed: bool,
        quad: bool,
        number: Number,
        value: u32,
    ) -> Result<u32, String> {
        let (kind, what) = if let Some(rest) = operation.strip_prefix("prefix_inclusive_") {
            (INCLUSIVE, rest)
        } else if let Some(rest) = operation.strip_prefix("prefix_exclusive_") {
            (EXCLUSIVE, rest)
        } else {
            (REDUCE, operation)
        };
        let float = number.is_float();
        let truth = number == Number::Bool;
        let code = match what {
            "sum" if float => op::GROUP_NON_UNIFORM_FLOAT_ADD,
            "sum" => op::GROUP_NON_UNIFORM_INTEGER_ADD,
            "product" if float => op::GROUP_NON_UNIFORM_FLOAT_MUL,
            "product" => op::GROUP_NON_UNIFORM_INTEGER_MUL,
            "min" if float => op::GROUP_NON_UNIFORM_FLOAT_MIN,
            "min" if signed => op::GROUP_NON_UNIFORM_SIGNED_MIN,
            "min" => op::GROUP_NON_UNIFORM_UNSIGNED_MIN,
            "max" if float => op::GROUP_NON_UNIFORM_FLOAT_MAX,
            "max" if signed => op::GROUP_NON_UNIFORM_SIGNED_MAX,
            "max" => op::GROUP_NON_UNIFORM_UNSIGNED_MAX,
            "and" if truth => op::GROUP_NON_UNIFORM_LOGICAL_AND,
            "and" => op::GROUP_NON_UNIFORM_BITWISE_AND,
            "or" if truth => op::GROUP_NON_UNIFORM_LOGICAL_OR,
            "or" => op::GROUP_NON_UNIFORM_BITWISE_OR,
            "xor" => op::GROUP_NON_UNIFORM_BITWISE_XOR,
            _ => return Err(format!("group operation '{operation}' is not supported")),
        };
        let type_id = self.builder.type_of(value);
        self.builder.capability(capability::GROUP_NON_UNIFORM_ARITHMETIC);
        self.needs.insert(SpirvNeeds::SUBGROUP_ARITHMETIC);
        let scope = self.builder.constant_u32(SCOPE);
        if !quad {
            return Ok(self.builder.value(code, type_id, &[scope, kind, value]));
        }
        if kind == REDUCE {
            return Ok(self.clustered(code, type_id, value));
        }
        // No running total stops at a quad's end, so it is added up from the quad's lanes.
        let base = self.quad_base();
        let lane = self.quad_lane();
        let word = self.builder.type_u32();
        let boolean = self.builder.type_bool();
        let combine = match what {
            "sum" if float => op::FLOAT_ADD,
            "sum" => op::INTEGER_ADD,
            "product" if float => op::FLOAT_MUL,
            "product" => op::INTEGER_MUL,
            _ => return Err(format!("group operation '{operation}' is not supported")),
        };
        let start = u64::from(what == "product");
        let mut total = match float {
            true => self.every_float(type_id, start as f64),
            false => self.every_lane(type_id, start),
        };
        for place in 0..QUAD {
            let offset = self.builder.constant_u32(place);
            let from = self.builder.value(op::INTEGER_ADD, word, &[base, offset]);
            let theirs = self.shuffled(type_id, value, from);
            let code = match kind {
                INCLUSIVE => op::UNSIGNED_LESS_THAN_EQUAL,
                _ => op::UNSIGNED_LESS_THAN,
            };
            let counts = self.builder.value(code, boolean, &[offset, lane]);
            let next = self.builder.value(combine, type_id, &[total, theirs]);
            let counts = match self.builder.lanes_of(type_id) {
                1 => counts,
                lanes => {
                    let truths = self.builder.type_vector(boolean, lanes);
                    self.splat(truths, counts)
                }
            };
            total = self.builder.value(op::SELECT, type_id, &[counts, next, total]);
        }
        Ok(total)
    }

    fn widened_for_group(&mut self, value: u32, number: Number, signed: bool) -> u32 {
        let type_id = self.builder.type_of(value);
        if number.is_float() {
            return self.as_f32(value);
        }
        if number == Number::Bool || number.bits() >= 32 {
            return value;
        }
        let value = match signed {
            true => self.signed(value, number.bits()),
            false => value,
        };
        if self.builder.width_of(type_id) == 32 {
            return value;
        }
        let word = self.builder.type_u32();
        let wide = self.builder.like(type_id, word);
        let code = if signed {
            op::SIGNED_CONVERT
        } else {
            op::UNSIGNED_CONVERT
        };
        self.builder.value(code, wide, &[value])
    }

    fn narrowed_from_group(&mut self, value: u32, type_id: u32, number: Number) -> u32 {
        if self.builder.type_of(value) == type_id {
            return self.cut(value, if number.is_float() { 0 } else { number.bits() });
        }
        if number.is_float() {
            return self.builder.value(op::FLOAT_CONVERT, type_id, &[value]);
        }
        let made = self.builder.value(op::UNSIGNED_CONVERT, type_id, &[value]);
        self.cut(made, number.bits())
    }
}
