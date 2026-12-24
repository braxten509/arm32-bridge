//! Host AAPCS64 type layouts and byte-level value conversion between armv7 and arm64.
//!
//! Used by sibling modules in `objects::convert` (`registers`, `host_call`, `guest_call`) and
//! re-exported as `objects::convert::{HostTy, host_ty}`. Uses `objects::encoding` and
//! `super::Boundary`.
//!
//! Translates parsed armv7 [`Ty`] nodes into 64-bit [`HostTy`] layouts (widening `CGFloat` and
//! `NSInteger` where Apple's 64-bit ABI widens them) and converts raw value bytes in both
//! directions, including `NSNotFound` and pointer/object identity mapping.
//!
//! Main parts, in order: `CGFloat`/`NSInteger` struct lists, `HostTy` and `TypeContext` types,
//! `host_ty` and byte conversion entry points, and private scalar/layout helpers.

use super::super::encoding::{align_up, Ty};
use super::Boundary;

/// Struct names whose `f` fields are `CGFloat` (`double` on the 64-bit host).
const CGFLOAT_STRUCTS: &[&str] = &[
    "CGPoint",
    "CGSize",
    "CGRect",
    "CGAffineTransform",
    "UIEdgeInsets",
    "UIOffset",
    "CGVector",
    "CATransform3D",
];

/// Struct names whose `int` fields are `NSInteger`/`NSUInteger`/`CFIndex` (8 bytes on the host).
const WIDE_INT_STRUCTS: &[&str] = &[
    "_NSRange",
    "CFRange",
    "NSFastEnumerationState",
    "NSOperatingSystemVersion",
];

/// Maximum member count of an AAPCS64 homogeneous floating-point aggregate (HFA).
const MAX_HFA_MEMBERS: usize = 4;

/// A type's representation in the 64-bit AAPCS64 host ABI.
#[derive(Clone, Debug, PartialEq)]
pub enum HostTy {
    Int {
        size: u32,
        signed: bool,
    },
    F32,
    F64,
    Ptr,
    Struct {
        fields: Vec<(u32, HostTy)>,
        size: u32,
        align: u32,
    },
}

#[derive(Clone, Copy, Default)]
struct TypeContext {
    cgfloat: bool,
    wide: bool,
    scalar: bool,
    real_float: bool,
}

impl HostTy {
    /// Size of this host type in bytes.
    pub fn size(&self) -> u32 {
        match self {
            HostTy::Int { size, .. } => *size,
            HostTy::F32 => 4,
            HostTy::F64 | HostTy::Ptr => 8,
            HostTy::Struct { size, .. } => *size,
        }
    }

    /// Alignment of this host type in bytes.
    pub fn align(&self) -> u32 {
        match self {
            HostTy::Struct { align, .. } => *align,
            other => other.size().max(1),
        }
    }

    /// Returns `(element, count)` when this struct is a homogeneous floating-point aggregate.
    pub(super) fn hfa(&self) -> Option<(HostTy, u32)> {
        let HostTy::Struct { fields, .. } = self else {
            return None;
        };
        let mut leaves = Vec::new();
        fn flatten(host_type: &HostTy, output: &mut Vec<HostTy>) {
            match host_type {
                HostTy::Struct { fields, .. } => fields.iter().for_each(|(_, field)| flatten(field, output)),
                other => output.push(other.clone()),
            }
        }
        fields.iter().for_each(|(_, field)| flatten(field, &mut leaves));
        let first = leaves.first()?.clone();
        let uniform = matches!(first, HostTy::F32 | HostTy::F64) && leaves.iter().all(|leaf| *leaf == first);
        (uniform && (1..=MAX_HFA_MEMBERS).contains(&leaves.len())).then_some((first, leaves.len() as u32))
    }
}

/// Computes the host type of a scalar argument or return value.
///
/// When `real_float` is true, a scalar `f` stays C `float` (`f32`) instead of widening to
/// `CGFloat` (`f64`).
pub fn host_ty(guest_type: &Ty, real_float: bool) -> Result<HostTy, String> {
    host_ty_in(
        guest_type,
        TypeContext {
            scalar: true,
            real_float,
            ..TypeContext::default()
        },
    )
}

/// Computes the host type of a pointee or struct member (non-scalar context).
pub(super) fn host_ty_nested(guest_type: &Ty) -> Result<HostTy, String> {
    host_ty_in(guest_type, TypeContext::default())
}

/// Reads the leading 32-bit little-endian word from a guest byte slice.
pub(super) fn guest_u32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}

/// Reads the leading 64-bit little-endian word from a host byte slice.
pub(super) fn host_u64(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().unwrap())
}

/// Translates 64-bit `NSNotFound` (`i64::MAX`) back to 32-bit `0x7fffffff` inside `guest`.
pub(super) fn not_found_to_guest(host: &[u8], guest: &mut [u8]) {
    if host_u64(host) == i64::MAX as u64 {
        guest[..4].copy_from_slice(&(i32::MAX as u32).to_le_bytes());
    }
}

/// Normalizes a `d` register value holding either a C `float` (upper 32 bits zero) or `double`.
///
/// Writing an `s` register clears the upper half, whereas a normal `double` has non-zero high
/// bits unless it is `0.0` or a tiny denormal no `CGFloat` holds. Returns `f64` bits.
pub(super) fn float_register_as_double(raw: u64) -> u64 {
    if raw >> 32 == 0 {
        f64::from(f32::from_bits(raw as u32)).to_bits()
    } else {
        raw
    }
}

/// Converts guest bytes of `guest_type` into host bytes of `host_type`.
pub(super) fn to_host(
    guest_type: &Ty,
    host_type: &HostTy,
    guest: &[u8],
    output: &mut [u8],
    boundary: &mut dyn Boundary,
) -> Result<(), String> {
    match (guest_type, host_type) {
        (
            Ty::Char { .. } | Ty::Short { .. } | Ty::Int { .. } | Ty::LongLong { .. } | Ty::Bool,
            HostTy::Int { size, .. },
        ) => {
            let signed = matches!(
                guest_type,
                Ty::Char { signed: true }
                    | Ty::Short { signed: true }
                    | Ty::Int { signed: true }
                    | Ty::LongLong { signed: true }
            );
            let value = read_int(guest, guest_type.guest_size() as usize, signed);
            output[..*size as usize].copy_from_slice(&(value as u128).to_le_bytes()[..*size as usize]);
        }
        (Ty::Float, HostTy::F64) => put(
            output,
            f64::from(f32::from_le_bytes(guest[..4].try_into().unwrap())).to_bits(),
        ),
        (Ty::Float, HostTy::F32) | (Ty::Double, HostTy::F64) => output.copy_from_slice(&guest[..output.len()]),
        (Ty::Object | Ty::Block | Ty::Class, HostTy::Ptr) => put(output, boundary.id_to_host(guest_u32(guest))? as u64),
        (Ty::Selector, HostTy::Ptr) => {
            let guest_selector = guest_u32(guest);
            put(
                output,
                if guest_selector == 0 {
                    0
                } else {
                    boundary.sel_to_host(guest_selector)? as u64
                },
            )
        }
        (Ty::CString, HostTy::Ptr) => {
            let guest_string = guest_u32(guest);
            put(
                output,
                if guest_string == 0 {
                    0
                } else {
                    boundary.host_address(guest_string) as u64
                },
            )
        }
        // A guest address, or the guest handle word of an opaque host pointer.
        (Ty::Pointer(_) | Ty::Unknown, HostTy::Ptr) => {
            let guest_pointer = guest_u32(guest);
            let host = match guest_pointer {
                0 => 0,
                _ => boundary
                    .opaque_to_host(guest_pointer)
                    .unwrap_or_else(|| boundary.host_address(guest_pointer)),
            };
            put(output, host as u64)
        }
        (
            Ty::Struct { name, fields },
            HostTy::Struct {
                fields: host_fields, ..
            },
        ) => {
            let mut offset = 0;
            for (i, (field, (host_offset, host_field))) in fields.iter().zip(host_fields).enumerate() {
                offset = align_up(offset, field.guest_align());
                let size = field.guest_size() as usize;
                let host_start = *host_offset as usize;
                to_host(
                    field,
                    host_field,
                    &guest[offset as usize..offset as usize + size],
                    &mut output[host_start..host_start + host_field.size() as usize],
                    boundary,
                )?;
                if i == 0 && name == "_NSRange" {
                    not_found_to_host(&mut output[host_start..host_start + 8]);
                }
                offset += size as u32;
            }
        }
        (Ty::Array { element, .. }, HostTy::Struct { fields, .. }) => {
            let step = element.guest_size() as usize;
            for (i, (host_offset, host_field)) in fields.iter().enumerate() {
                let host_start = *host_offset as usize;
                to_host(
                    element,
                    host_field,
                    &guest[i * step..(i + 1) * step],
                    &mut output[host_start..host_start + host_field.size() as usize],
                    boundary,
                )?;
            }
        }
        (guest_type, host_type) => return Err(format!("cannot pass {guest_type:?} as {host_type:?}")),
    }
    Ok(())
}

/// Converts host bytes of `host_type` back into guest bytes of `guest_type`.
pub(super) fn to_guest(
    guest_type: &Ty,
    host_type: &HostTy,
    host: &[u8],
    output: &mut [u8],
    boundary: &mut dyn Boundary,
) -> Result<(), String> {
    match (guest_type, host_type) {
        (Ty::Char { .. } | Ty::Short { .. } | Ty::Int { .. } | Ty::LongLong { .. } | Ty::Bool, HostTy::Int { .. }) => {
            output.copy_from_slice(&host[..output.len()])
        }
        (Ty::Float, HostTy::F64) => {
            output.copy_from_slice(&(f64::from_bits(host_u64(host)) as f32).to_le_bytes());
        }
        (Ty::Float, HostTy::F32) | (Ty::Double, HostTy::F64) => output.copy_from_slice(&host[..output.len()]),
        (Ty::Object | Ty::Block | Ty::Class, HostTy::Ptr) => {
            let host_value = host_u64(host) as usize;
            // A pointer into guest memory (such as +beginAnimations:context:'s void *) passed
            // back where a game method declares id stays the game's own word.
            let guest_word = match boundary.guest_address(host_value) {
                Some(existing) if host_value != 0 && matches!(guest_type, Ty::Object) => existing,
                _ => boundary.id_to_guest(host_value)?,
            };
            output.copy_from_slice(&guest_word.to_le_bytes())
        }
        (Ty::Selector, HostTy::Ptr) => {
            let host_selector = host_u64(host) as usize;
            let guest_selector = if host_selector == 0 {
                0
            } else {
                boundary.sel_to_guest(host_selector)?
            };
            output.copy_from_slice(&guest_selector.to_le_bytes())
        }
        (Ty::CString, HostTy::Ptr) => {
            let host_pointer = host_u64(host) as usize;
            let guest_address = match (host_pointer, boundary.guest_address(host_pointer)) {
                (0, _) => 0,
                (_, Some(existing)) => existing,
                _ => {
                    let text = unsafe { std::ffi::CStr::from_ptr(host_pointer as *const libc::c_char) }
                        .to_bytes_with_nul()
                        .to_vec();
                    let allocated = boundary.alloc(text.len() as u32);
                    boundary.write(allocated, &text);
                    allocated
                }
            };
            output.copy_from_slice(&guest_address.to_le_bytes())
        }
        (Ty::Pointer(_) | Ty::Unknown, HostTy::Ptr) => {
            let host_pointer = host_u64(host) as usize;
            let guest_word = match (host_pointer, boundary.guest_address(host_pointer)) {
                (0, _) => 0,
                (_, Some(existing)) => existing,
                // CGImage, CGColor, etc.: allocate or reuse an opaque guest handle word.
                _ => boundary.opaque_to_guest(host_pointer)?,
            };
            output.copy_from_slice(&guest_word.to_le_bytes())
        }
        (
            Ty::Struct { name, fields },
            HostTy::Struct {
                fields: host_fields, ..
            },
        ) => {
            let mut offset = 0;
            for (i, (field, (host_offset, host_field))) in fields.iter().zip(host_fields).enumerate() {
                offset = align_up(offset, field.guest_align());
                let size = field.guest_size() as usize;
                let host_start = *host_offset as usize;
                let guest_slice = &mut output[offset as usize..offset as usize + size];
                to_guest(
                    field,
                    host_field,
                    &host[host_start..host_start + host_field.size() as usize],
                    guest_slice,
                    boundary,
                )?;
                if i == 0 && name == "_NSRange" {
                    not_found_to_guest(&host[host_start..host_start + 8], guest_slice);
                }
                offset += size as u32;
            }
        }
        (Ty::Array { element, .. }, HostTy::Struct { fields, .. }) => {
            let step = element.guest_size() as usize;
            for (i, (host_offset, host_field)) in fields.iter().enumerate() {
                let host_start = *host_offset as usize;
                to_guest(
                    element,
                    host_field,
                    &host[host_start..host_start + host_field.size() as usize],
                    &mut output[i * step..(i + 1) * step],
                    boundary,
                )?;
            }
        }
        (guest_type, host_type) => return Err(format!("cannot return {guest_type:?} from {host_type:?}")),
    }
    Ok(())
}

fn host_ty_in(guest_type: &Ty, context: TypeContext) -> Result<HostTy, String> {
    Ok(match guest_type {
        Ty::Void => HostTy::Int { size: 0, signed: false },
        Ty::Char { signed } => HostTy::Int {
            size: 1,
            signed: *signed,
        },
        Ty::Bool => HostTy::Int { size: 1, signed: false },
        Ty::Short { signed } => HostTy::Int {
            size: 2,
            signed: *signed,
        },
        // Scalars travel in 64-bit registers; widening suits both int and NSInteger.
        Ty::Int { signed } => HostTy::Int {
            size: if context.scalar || context.wide { 8 } else { 4 },
            signed: *signed,
        },
        Ty::LongLong { signed } => HostTy::Int {
            size: 8,
            signed: *signed,
        },
        Ty::Float if context.scalar => {
            if context.real_float {
                HostTy::F32
            } else {
                HostTy::F64
            }
        }
        Ty::Float => {
            if context.cgfloat {
                HostTy::F64
            } else {
                HostTy::F32
            }
        }
        Ty::Double => HostTy::F64,
        Ty::Object | Ty::Block | Ty::Class | Ty::Selector | Ty::CString | Ty::Pointer(_) | Ty::Unknown => HostTy::Ptr,
        Ty::Struct { name, fields } => {
            let inner = TypeContext {
                cgfloat: context.cgfloat || CGFLOAT_STRUCTS.contains(&name.as_str()),
                wide: context.wide || WIDE_INT_STRUCTS.contains(&name.as_str()),
                scalar: false,
                real_float: false,
            };
            let field_types = fields
                .iter()
                .map(|field| host_ty_in(field, inner))
                .collect::<Result<Vec<_>, _>>()?;
            layout(field_types)
        }
        Ty::Array { count, element } => {
            let element_type = host_ty_in(
                element,
                TypeContext {
                    scalar: false,
                    ..context
                },
            )?;
            layout(vec![element_type; *count as usize])
        }
        Ty::Union { name, .. } => return Err(format!("union {name} cannot cross the boundary")),
    })
}

fn layout(field_types: Vec<HostTy>) -> HostTy {
    let mut offset = 0;
    let mut align = 1;
    let mut fields = Vec::with_capacity(field_types.len());
    for field_type in field_types {
        offset = align_up(offset, field_type.align());
        align = align.max(field_type.align());
        let size = field_type.size();
        fields.push((offset, field_type));
        offset += size;
    }
    HostTy::Struct {
        fields,
        size: align_up(offset, align),
        align,
    }
}

fn read_int(bytes: &[u8], size: usize, signed: bool) -> i128 {
    let mut raw = [0u8; 16];
    raw[..size].copy_from_slice(&bytes[..size]);
    let value = u128::from_le_bytes(raw);
    if signed && size > 0 && size < 16 && bytes[size - 1] & 0x80 != 0 {
        (value | (!0u128 << (size * 8))) as i128
    } else {
        value as i128
    }
}

fn put(output: &mut [u8], value: u64) {
    let count = output.len().min(8);
    output[..count].copy_from_slice(&value.to_le_bytes()[..count]);
}

/// Translates 32-bit `NSNotFound` (`0x7fffffff`) to 64-bit `NSIntegerMax` inside `host`.
///
/// Applied only where `NSNotFound` is semantically meaningful (`NSRange` locations and rows
/// marked `not-found`); ordinary integers convert unchanged.
fn not_found_to_host(host: &mut [u8]) {
    if host_u64(host) == i32::MAX as u64 {
        put(host, i64::MAX as u64);
    }
}
