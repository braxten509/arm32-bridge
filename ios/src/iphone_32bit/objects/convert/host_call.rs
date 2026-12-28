//! Guest-to-host message conversion: preparing AAPCS64 calls and writing back results.
//!
//! Used by `objects::bridge` and `objects::classes` (via `objects::convert`) to convert 32-bit
//! guest messages and C calls into 64-bit host calls, including cached [`CallPlan`]s, out-params,
//! counted object/`CGFloat` arrays, `va_list`/variadic arguments, and `NSNotFound` adjustment.
//! Uses `objects::{encoding, selectors}`, `super::Boundary`, sibling `convert` modules and `apple_objects::runtime`.
//!
//! Main parts, in order: array limit constants, public plan/option/call types (`HostCallOptions`,
//! `CallPlan`, `PreparedHostCall`), public prepare/finish functions, and private out-parameter
//! temporary-mapping helpers.

use crate::apple_objects::runtime;

use super::super::encoding::{align_up, Signature, Ty};
use super::super::selectors::{IdArrays, Varargs};
use super::format::{format_kinds, format_slots, format_text, FormatArg};
use super::registers::{
    guest_bytes, guest_ret_from_bytes, host_result_bytes, is_float_scalar, needs_indirect_result, words_of, Bytes,
    GuestRet, HostArgs, HostRet,
};
use super::values::{guest_u32, host_ty, host_ty_nested, not_found_to_guest, to_guest, to_host, HostTy};
use super::Boundary;
use std::sync::Arc;

/// Room given to the host for a `counted-out` array (matches `apple/graphics/bezier.rs`).
pub const COUNTED_OUT_MOST: u32 = 4096;

/// Maximum elements allowed in one counted array so a bad count errors instead of exhausting heap.
const MAX_ID_ARRAY: u32 = 1 << 20;
/// Stack-allocated scratch threshold in bytes for one converted host argument.
const INLINE_ARGUMENT_BYTES: usize = 64;

/// Selector-table metadata describing message behavior beyond its raw Objective-C type encoding.
#[derive(Clone, Copy, Debug, Default)]
pub struct HostCallOptions {
    /// Whether a scalar `f` argument is a C `float` rather than `CGFloat`.
    pub real_float: bool,
    /// Whether a scalar `f` result is a C `float` rather than `CGFloat`.
    pub real_float_result: bool,
    pub varargs: Varargs,
    pub arrays: IdArrays,
    /// Whether the result points to host bytes sized by an integer out-parameter.
    pub host_bytes: bool,
    /// Whether an integer result is an index that may equal `NSNotFound`.
    pub not_found: bool,
    /// Explicit `signature.args` index of the format string when not adjacent to varargs/`va_list`.
    pub format_arg: Option<usize>,
}

/// Precomputed argument word offsets and host types for a cached guest-to-host send.
#[derive(Debug)]
pub struct CallPlan {
    words: Vec<u32>,
    total: u32,
    /// Precomputed host type per argument (`None` when deferred until call time).
    host_types: Vec<Option<HostTy>>,
    /// Precomputed out-parameter host type for each pointer argument that needs a temporary.
    out_types: Vec<Option<HostTy>>,
    return_type: Ty,
    return_host_type: HostTy,
}

impl CallPlan {
    /// Builds a reusable call plan from `signature` and `options`.
    pub fn new(signature: &Signature, options: HostCallOptions) -> Result<CallPlan, String> {
        Ok(CallPlan {
            words: signature.guest_arg_words(),
            total: signature.guest_total_words(),
            host_types: signature
                .args
                .iter()
                .map(|argument_type| host_ty(argument_type, options.real_float).ok())
                .collect(),
            out_types: signature
                .args
                .iter()
                .map(|argument_type| {
                    if let Ty::Pointer(pointee) = argument_type {
                        out_param_type(pointee, options.real_float)
                    } else {
                        None
                    }
                })
                .collect(),
            return_type: signature.ret.clone(),
            return_host_type: host_ty(&signature.ret, options.real_float_result)?,
        })
    }
}

/// A 32-bit guest message prepared as AAPCS64 host registers and temporary buffers.
pub struct PreparedHostCall {
    pub args: HostArgs,
    plan: Arc<CallPlan>,
    indirect: Option<Box<[u64]>>,
    stret: Option<u32>,
    out_parameters: Vec<OutParam>,
    not_found: bool,
    /// Host memory owned for the call's duration (such as converted `va_list` arrays).
    _kept: Vec<Box<[u64]>>,
}

impl PreparedHostCall {
    /// Returns the first host word written to the call's first out-parameter, if any.
    pub fn first_out_value(&self) -> Option<u64> {
        self.out_parameters.first().map(|out| out.temporary[0])
    }

    /// Returns the element count of each allocated out-parameter buffer for unit tests.
    #[cfg(feature = "own_tests")]
    pub fn out_counts(&self) -> Vec<u32> {
        self.out_parameters.iter().map(|out| out.count).collect()
    }
}

/// Pointer argument whose pointee has a different host layout and needs a host temporary.
struct OutParam {
    guest: u32,
    pointee: Ty,
    host_type: HostTy,
    /// Element count (greater than 1 for counted arrays).
    count: u32,
    write_back: bool,
    /// Whether write-back stops at the count written into the call's integer out-parameter.
    counted: bool,
    temporary: Box<[u64]>,
}

impl OutParam {
    /// Maps a host pointer inside this temporary back to its corresponding guest address.
    fn guest_address(&self, host: usize) -> Option<u32> {
        let (start, step) = (self.temporary.as_ptr() as usize, self.host_type.size() as usize);
        let offset = host
            .checked_sub(start)
            .filter(|delta| *delta < step * self.count as usize)?;
        let inner = guest_offset(&self.pointee, &self.host_type, (offset % step) as u32)?;
        Some(self.guest + (offset / step) as u32 * self.pointee.guest_size() + inner)
    }
}

/// Boundary wrapper that maps host pointers inside out-parameter temporaries back to guest memory.
///
/// Needed by fast enumeration (`itemsPtr` and `mutationsPtr` point into temporary host storage).
struct TempMap<'a> {
    boundary: &'a mut dyn Boundary,
    out_parameters: &'a [OutParam],
}

impl Boundary for TempMap<'_> {
    fn read(&self, address: u32, length: u32) -> Vec<u8> {
        self.boundary.read(address, length)
    }
    fn write(&mut self, address: u32, data: &[u8]) {
        self.boundary.write(address, data)
    }
    fn alloc(&mut self, size: u32) -> u32 {
        self.boundary.alloc(size)
    }
    fn free(&mut self, address: u32) {
        self.boundary.free(address)
    }
    fn host_address(&self, address: u32) -> usize {
        self.boundary.host_address(address)
    }
    fn guest_address(&self, host: usize) -> Option<u32> {
        self.out_parameters
            .iter()
            .find_map(|out| out.guest_address(host))
            .or_else(|| self.boundary.guest_address(host))
    }
    fn id_to_host(&mut self, guest: u32) -> Result<usize, String> {
        self.boundary.id_to_host(guest)
    }
    fn id_to_guest(&mut self, host: usize) -> Result<u32, String> {
        self.boundary.id_to_guest(host)
    }
    fn sel_to_host(&mut self, guest: u32) -> Result<usize, String> {
        self.boundary.sel_to_host(guest)
    }
    fn sel_to_guest(&mut self, host: usize) -> Result<u32, String> {
        self.boundary.sel_to_guest(host)
    }
    fn object_text(&mut self, guest: u32) -> Option<String> {
        self.boundary.object_text(guest)
    }
    fn opaque_to_guest(&mut self, host: usize) -> Result<u32, String> {
        self.boundary.opaque_to_guest(host)
    }
    fn opaque_to_host(&mut self, guest: u32) -> Option<usize> {
        self.boundary.opaque_to_host(guest)
    }
}

/// Converts a guest message (`words`: `r0`-`r3` then guest stack) into host call registers.
pub fn prepare_host_call(
    signature: &Signature,
    options: HostCallOptions,
    words: &dyn Fn(u32) -> u32,
    boundary: &mut dyn Boundary,
) -> Result<PreparedHostCall, String> {
    prepare_planned(
        signature,
        &Arc::new(CallPlan::new(signature, options)?),
        options,
        words,
        boundary,
    )
}

/// Converts a guest message into host registers using a precomputed [`CallPlan`].
pub fn prepare_planned(
    signature: &Signature,
    plan: &Arc<CallPlan>,
    options: HostCallOptions,
    words: &dyn Fn(u32) -> u32,
    boundary: &mut dyn Boundary,
) -> Result<PreparedHostCall, String> {
    let mut args = HostArgs::default();
    let mut out_parameters = Vec::new();
    let array_count = match options.arrays {
        IdArrays::None => None,
        IdArrays::AllOut => Some(held_by(boundary.id_to_host(words(plan.words[0]))?)),
        // Use the last integer argument, or the length field of the last NSRange (getObjects:range:).
        _ => signature
            .args
            .iter()
            .zip(plan.words.iter().copied())
            .filter_map(|(argument_type, offset)| match argument_type {
                Ty::Int { .. } => Some(words(offset)),
                Ty::Struct { name, .. } if name == "_NSRange" => Some(words(offset + 1)),
                _ => None,
            })
            .last(),
    };
    let mut kept = Vec::new();
    let last_word = plan.words.last().copied();
    for (index, (argument_type, offset)) in signature.args.iter().zip(plan.words.iter().copied()).enumerate() {
        if options.varargs == Varargs::VaList && Some(offset) == last_word && index >= 1 {
            // Convert the guest 32-bit va_list into an arm64 8-byte-slot va_list.
            let format_index = options.format_arg.unwrap_or(index - 1);
            let format_offset = plan.words[format_index];
            let text = format_text(&signature.args[format_index], words(format_offset), boundary)?;
            let needed: u32 = format_kinds(&text)
                .iter()
                .map(|kind| if matches!(kind, FormatArg::Long) { 2 } else { 1 })
                .sum();
            let place = words(offset);
            let raw = if place == 0 || needed == 0 {
                Vec::new()
            } else {
                boundary.read(place, needed * 4)
            };
            let mut next = raw
                .chunks_exact(4)
                .map(|chunk| u32::from_le_bytes(chunk.try_into().unwrap()));
            let slots = format_slots(&text, || next.next().unwrap_or(0), boundary)?.into_boxed_slice();
            args.push(&HostTy::Ptr, &(slots.as_ptr() as u64).to_le_bytes());
            kept.push(slots);
            continue;
        }
        let guest = guest_bytes(words, offset, argument_type.guest_size());
        if let Ty::Pointer(pointee) = argument_type {
            let address = guest_u32(&guest);
            if let (Some(host_type), true) = (plan.out_types[index].clone(), address != 0) {
                // Counted arrays hold ids, CGFloats or indexes; other pointers hold one value.
                let holds_whole = matches!(**pointee, Ty::Int { .. });
                let is_array_element = matches!(**pointee, Ty::Object | Ty::Float)
                    || (holds_whole && options.arrays != IdArrays::CountedOut);
                let counted = options.arrays == IdArrays::CountedOut && is_array_element;
                let (count, read_in, write_back) = match (array_count, is_array_element) {
                    _ if counted => (COUNTED_OUT_MOST, false, true),
                    (Some(limit), true) if limit > MAX_ID_ARRAY => return Err(format!("an array of {limit} elements")),
                    (Some(limit), true) => (
                        limit.max(1),
                        // The host may fill fewer indexes than there is room for: the others stay.
                        options.arrays == IdArrays::In || holds_whole,
                        options.arrays != IdArrays::In,
                    ),
                    // A lone CGFloat * is read in and written back.
                    (None, true) if **pointee != Ty::Object => (1, true, true),
                    // id * (such as NSError **) is output-only: guest slots may be uninitialized.
                    (None, true) => (1, false, true),
                    _ => (1, true, true),
                };
                let (step, guest_step) = (host_type.size() as usize, pointee.guest_size() as usize);
                let mut host = vec![0u8; (step * count as usize).div_ceil(8) * 8];
                if read_in {
                    let current = boundary.read(address, (guest_step * count as usize) as u32);
                    for i in 0..count as usize {
                        let element = &current[i * guest_step..(i + 1) * guest_step];
                        to_host(
                            pointee,
                            &host_type,
                            element,
                            &mut host[i * step..(i + 1) * step],
                            boundary,
                        )?;
                    }
                }
                let mut temporary = words_of(&host).into_boxed_slice();
                if (array_count, **pointee == Ty::Object) == (None, true) {
                    temporary[0] = untouched_out();
                }
                args.push(&HostTy::Ptr, &(temporary.as_ptr() as u64).to_le_bytes());
                out_parameters.push(OutParam {
                    guest: address,
                    pointee: (**pointee).clone(),
                    host_type,
                    count,
                    write_back,
                    counted,
                    temporary,
                });
                continue;
            }
        }
        let computed_type;
        let host_type = match &plan.host_types[index] {
            Some(cached) => cached,
            None => {
                computed_type = host_ty(argument_type, options.real_float)?;
                &computed_type
            }
        };
        let size = host_type.size() as usize;
        let (mut small, mut large) = ([0u8; INLINE_ARGUMENT_BYTES], Vec::new());
        let host: &mut [u8] = if size <= INLINE_ARGUMENT_BYTES {
            &mut small[..size.max(8)]
        } else {
            large.resize(size, 0);
            &mut large
        };
        to_host(argument_type, host_type, &guest, &mut host[..size], boundary)?;
        args.push(host_type, host);
    }
    let next_word = plan.total;
    match options.varargs {
        Varargs::None | Varargs::VaList => {}
        // Nil first object terminates the list immediately so caller stack words are not read.
        Varargs::NilList if plan.words.last().is_some_and(|&offset| words(offset) == 0) => {}
        Varargs::NilList => {
            for i in next_word.. {
                let object = words(i);
                args.stack.push(boundary.id_to_host(object)? as u64);
                if object == 0 {
                    break;
                }
            }
        }
        Varargs::Format => {
            let format_index = options.format_arg.unwrap_or(signature.args.len() - 1);
            let offset = plan.words[format_index];
            let text = format_text(&signature.args[format_index], words(offset), boundary)?;
            let mut cursor = next_word;
            let slots = format_slots(
                &text,
                || {
                    cursor += 1;
                    words(cursor - 1)
                },
                boundary,
            )?;
            args.stack.extend(slots);
        }
    }
    let indirect = needs_indirect_result(&plan.return_host_type)
        .then(|| vec![0u64; (plan.return_host_type.size() as usize).div_ceil(8)].into_boxed_slice());
    if let Some(buffer) = &indirect {
        args.x[8] = buffer.as_ptr() as u64;
    }
    let stret = signature.ret.guest_returns_in_memory().then(|| words(0));
    Ok(PreparedHostCall {
        args,
        plan: plan.clone(),
        indirect,
        stret,
        out_parameters,
        not_found: options.not_found,
        _kept: kept,
    })
}

/// Copies host out-parameters and the return value back into 32-bit guest memory and registers.
pub fn finish_host_call(
    call: PreparedHostCall,
    result: &HostRet,
    boundary: &mut dyn Boundary,
) -> Result<GuestRet, String> {
    let mut mapped = TempMap {
        boundary,
        out_parameters: &call.out_parameters,
    };
    // Count written by the host for counted-out arrays (from the integer out-parameter).
    let written = call
        .out_parameters
        .iter()
        .find(|out| matches!(out.pointee, Ty::Int { .. }))
        .map_or(0, |out| out.temporary[0] as i64);
    for out in call.out_parameters.iter().filter(|out| out.write_back) {
        if out.count == 1 && out.pointee == Ty::Object && out.temporary[0] == untouched_out() {
            // Host left the out-parameter untouched: preserve the guest's existing value.
            continue;
        }
        let count = if out.counted {
            written.clamp(0, out.count as i64) as usize
        } else {
            out.count as usize
        };
        let host: Vec<u8> = out.temporary.iter().flat_map(|word| word.to_le_bytes()).collect();
        let (step, guest_step) = (out.host_type.size() as usize, out.pointee.guest_size() as usize);
        let mut guest = vec![0u8; guest_step * count];
        for i in 0..count {
            let element = &host[i * step..(i + 1) * step];
            to_guest(
                &out.pointee,
                &out.host_type,
                element,
                &mut guest[i * guest_step..(i + 1) * guest_step],
                &mut mapped,
            )?;
        }
        mapped.write(out.guest, &guest);
    }
    let boundary = mapped.boundary;
    if call.plan.return_type == Ty::Void {
        return Ok(GuestRet { r0: 0, r1: 0 });
    }
    let host = host_result_bytes(
        &call.plan.return_host_type,
        result,
        is_float_scalar(&call.plan.return_type),
        call.indirect.as_deref(),
    );
    // A scalar float returned through float_register_as_double as f64 bits.
    let result_host_type = if is_float_scalar(&call.plan.return_type) {
        &HostTy::F64
    } else {
        &call.plan.return_host_type
    };
    let mut guest = Bytes::zeroed(call.plan.return_type.guest_size() as usize);
    to_guest(&call.plan.return_type, result_host_type, &host, &mut guest, boundary)?;
    if call.not_found && matches!(call.plan.return_type, Ty::Int { .. }) {
        not_found_to_guest(&host, &mut guest);
    }
    match call.stret {
        Some(address) => {
            boundary.write(address, &guest);
            Ok(GuestRet { r0: address, r1: 0 })
        }
        None => Ok(guest_ret_from_bytes(&call.plan.return_type, &guest)),
    }
}

/// Sentinel address placed in an `id *` temporary before a call so untouched slots stay untouched.
fn untouched_out() -> u64 {
    static MARK: u64 = 0;
    &MARK as *const u64 as u64
}

/// Computes the guest byte offset corresponding to a field starting at host `offset`.
fn guest_offset(guest_type: &Ty, host_type: &HostTy, offset: u32) -> Option<u32> {
    let (guest_fields, host_fields): (Vec<&Ty>, _) = match (guest_type, host_type) {
        (
            Ty::Struct { fields, .. },
            HostTy::Struct {
                fields: host_fields, ..
            },
        ) => (fields.iter().collect(), host_fields),
        (
            Ty::Array { element, count },
            HostTy::Struct {
                fields: host_fields, ..
            },
        ) => (std::iter::repeat_n(&**element, *count as usize).collect(), host_fields),
        _ => return (offset == 0).then_some(0),
    };
    let mut guest = 0;
    for (field, (host_start, host_field)) in guest_fields.into_iter().zip(host_fields) {
        guest = align_up(guest, field.guest_align());
        if (*host_start..host_start + host_field.size()).contains(&offset) {
            return Some(guest + guest_offset(field, host_field, offset - host_start)?);
        }
        guest += field.guest_size();
    }
    None
}

/// How many things `receiver`, a list, a table or an index path, writes out when asked for all of them.
fn held_by(receiver: usize) -> u32 {
    let is_path = {
        let state = runtime::lock();
        let paths = state.by_name.get("NSIndexPath").copied().unwrap_or(0);
        receiver != 0 && paths != 0 && state.is_subclass(state.class_of(receiver), paths)
    };
    runtime::send(receiver, if is_path { "length" } else { "count" }, &[]) as u32
}

/// Returns the temporary host type when a pointer's pointee differs across the ABI boundary.
fn out_param_type(pointee: &Ty, real_float: bool) -> Option<HostTy> {
    match pointee {
        Ty::Object | Ty::Block | Ty::Class | Ty::Selector | Ty::CString | Ty::Pointer(_) => Some(HostTy::Ptr),
        Ty::Int { signed } => Some(HostTy::Int {
            size: 8,
            signed: *signed,
        }),
        // CGFloat * widens to double on the host; C float * stays 4 bytes in place.
        Ty::Float if !real_float => Some(HostTy::F64),
        Ty::Struct { .. } => {
            let host_type = host_ty_nested(pointee).ok()?;
            let differs = host_type.size() != pointee.guest_size() || contains_pointer(&host_type);
            differs.then_some(host_type)
        }
        _ => None,
    }
}

fn contains_pointer(host_type: &HostTy) -> bool {
    match host_type {
        HostTy::Ptr => true,
        HostTy::Struct { fields, .. } => fields.iter().any(|(_, field)| contains_pointer(field)),
        _ => false,
    }
}
