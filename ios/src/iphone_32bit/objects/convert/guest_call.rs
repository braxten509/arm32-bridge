//! Host-to-guest message conversion: unpacking AAPCS64 frames into armv7 call words.
//!
//! Used by `objects::bridge` (via `objects::convert`) when host code invokes a 32-bit guest
//! method or block. Uses `objects::encoding`, `super::Boundary`, `super::registers`, and
//! `super::values`.
//!
//! Converts incoming host registers and typed pointer out-parameters into armv7 word slices
//! and guest temporaries, then copies mutated out-parameters and the guest result back into
//! host memory and return registers.
//!
//! Main parts, in order: `PreparedGuestCall` and `GuestOut` types, public prepare/finish
//! functions, and the `typed_pointee` predicate.

use super::super::encoding::{Signature, Ty};
use super::registers::{is_float_scalar, set_host_result, ArgReader, HostFrame};
use super::values::{guest_u32, host_ty, host_ty_nested, host_u64, to_guest, to_host, HostTy};
use super::Boundary;

/// A host message converted into 32-bit guest argument words and temporary out-buffers.
pub struct PreparedGuestCall {
    /// `r0`-`r3` followed by guest stack words in order.
    pub words: Vec<u32>,
    return_type: Ty,
    stret: Option<u32>,
    out_parameters: Vec<GuestOut>,
}

/// A typed host pointer argument (`NSError **`, `BOOL *`, `CGPoint *`, ...) staged in guest memory.
struct GuestOut {
    host: usize,
    temporary: u32,
    pointee: Ty,
    host_type: HostTy,
    /// Original host bytes (8 bytes for integers in case the caller passed an `NSInteger`).
    before: Vec<u8>,
    /// Initial guest bytes written to `temporary` so untouched values avoid float rounding.
    guest_before: Vec<u8>,
    is_given: bool,
}

impl GuestOut {
    /// `is_given`: the caller put a value there for the game to read.
    fn new(pointee: &Ty, host: usize, is_given: bool, boundary: &mut dyn Boundary) -> Result<GuestOut, String> {
        let host_type = host_ty_nested(pointee)?;
        let size = if matches!(pointee, Ty::Int { .. }) {
            8
        } else {
            host_type.size() as usize
        };
        let before = unsafe { std::slice::from_raw_parts(host as *const u8, size) }.to_vec();
        let mut guest = vec![0u8; pointee.guest_size() as usize];
        // Object out-slots start nil because host callers often pass uninitialized locals.
        if (is_given || !pointee.is_object()) && to_guest(pointee, &host_type, &before, &mut guest, boundary).is_err() {
            guest.fill(0);
        }
        let temporary = boundary.alloc(guest.len() as u32);
        boundary.write(temporary, &guest);
        Ok(GuestOut {
            host,
            temporary,
            pointee: pointee.clone(),
            host_type,
            before,
            guest_before: guest,
            is_given,
        })
    }

    fn copy_back(&self, boundary: &mut dyn Boundary) -> Result<(), String> {
        let guest = boundary.read(self.temporary, self.pointee.guest_size());
        boundary.free(self.temporary);
        // Leave host bytes exact when untouched (prevents rounding a host CGFloat through f32).
        if (self.is_given || !self.pointee.is_object()) && guest == self.guest_before {
            return Ok(());
        }
        let mut host = vec![0u8; (self.host_type.size() as usize).max(8)];
        to_host(
            &self.pointee,
            &self.host_type,
            &guest,
            &mut host[..self.host_type.size() as usize],
            boundary,
        )?;
        let mut output = host[..self.host_type.size() as usize].to_vec();
        if matches!(self.pointee, Ty::Int { .. }) {
            // Extend into the upper 32 bits only when the caller passed a sign-extended NSInteger.
            let low = |bytes: &[u8]| i32::from_le_bytes(bytes[..4].try_into().unwrap());
            let extended = |value: i32| (i64::from(value) as u64 >> 32) as u32;
            let upper_before = u32::from_le_bytes(self.before[4..8].try_into().unwrap());
            if upper_before == extended(low(&self.before)) {
                output.extend_from_slice(&extended(low(&output)).to_le_bytes());
            }
        }
        unsafe { std::ptr::copy_nonoverlapping(output.as_ptr(), self.host as *mut u8, output.len()) };
        Ok(())
    }
}

/// Converts a host call in `frame` into guest words using the guest method's `signature`.
pub fn prepare_guest_call(
    signature: &Signature,
    frame: &HostFrame,
    boundary: &mut dyn Boundary,
) -> Result<PreparedGuestCall, String> {
    let host_types = signature
        .args
        .iter()
        .map(|argument_type| host_ty(argument_type, false))
        .collect::<Result<Vec<_>, _>>()?;
    prepare_guest_call_typed(signature, &host_types, None, frame, boundary)
}

/// Converts a host call in `frame` into guest words using precomputed `host_types`. `given_argument` is the place
/// of an object the game gets and may change.
pub fn prepare_guest_call_typed(
    signature: &Signature,
    host_types: &[HostTy],
    given_argument: Option<usize>,
    frame: &HostFrame,
    boundary: &mut dyn Boundary,
) -> Result<PreparedGuestCall, String> {
    let mut words = vec![0u32; signature.guest_total_words() as usize];
    let mut reader = ArgReader::new(frame);
    let mut out_parameters = Vec::new();
    for (index, ((argument_type, offset), host_type)) in signature
        .args
        .iter()
        .zip(signature.guest_arg_words())
        .zip(host_types)
        .enumerate()
    {
        let host = reader.take(host_type, is_float_scalar(argument_type));
        if let Ty::Pointer(pointee) = argument_type {
            let host_pointer = host_u64(&host) as usize;
            if host_pointer != 0 && boundary.guest_address(host_pointer).is_none() && typed_pointee(pointee) {
                let out = GuestOut::new(pointee, host_pointer, given_argument == Some(index), boundary)?;
                words[offset as usize] = out.temporary;
                out_parameters.push(out);
                continue;
            }
        }
        let mut guest = vec![0u8; (argument_type.guest_size() as usize).div_ceil(4).max(1) * 4];
        let size = argument_type.guest_size() as usize;
        // Include argument index and value in conversion errors for diagnostics (0 is self).
        to_guest(argument_type, host_type, &host, &mut guest[..size], boundary).map_err(|error| {
            format!(
                "{error} (argument {index}, {argument_type:?}, value {:#x})",
                host_u64(&host)
            )
        })?;
        for (i, chunk) in guest.chunks(4).enumerate() {
            words[offset as usize + i] = guest_u32(chunk);
        }
    }
    let stret = signature
        .ret
        .guest_returns_in_memory()
        .then(|| boundary.alloc(signature.ret.guest_size()));
    if let Some(address) = stret {
        words[0] = address;
    }
    Ok(PreparedGuestCall {
        words,
        return_type: signature.ret.clone(),
        stret,
        out_parameters,
    })
}

/// Writes a guest method's result (`low_word`/`high_word` or `stret` buffer) into `frame`.
pub fn finish_guest_call(
    call: PreparedGuestCall,
    low_word: u32,
    high_word: u32,
    frame: &mut HostFrame,
    boundary: &mut dyn Boundary,
) -> Result<(), String> {
    for out in &call.out_parameters {
        out.copy_back(boundary)?;
    }
    if call.return_type == Ty::Void {
        return Ok(());
    }
    let size = call.return_type.guest_size();
    let guest = match call.stret {
        Some(address) => {
            let bytes = boundary.read(address, size);
            boundary.free(address);
            bytes
        }
        None => [low_word.to_le_bytes(), high_word.to_le_bytes()].concat()[..size as usize].to_vec(),
    };
    let host_type = host_ty(&call.return_type, false)?;
    let mut host = vec![0u8; (host_type.size() as usize).div_ceil(8).max(1) * 8];
    to_host(
        &call.return_type,
        &host_type,
        &guest,
        &mut host[..host_type.size() as usize],
        boundary,
    )?;
    set_host_result(&host_type, &host, frame);
    Ok(())
}

/// Whether a pointer's pointee has a known layout; opaque types stay opaque handles.
fn typed_pointee(pointee: &Ty) -> bool {
    match pointee {
        Ty::Struct { fields, .. } => !fields.is_empty(),
        Ty::Void | Ty::Unknown | Ty::Union { .. } => false,
        _ => true,
    }
}
