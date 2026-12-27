//! Packing and unpacking vertex numbers by format.
//!
//! Used by `super` (`buffers`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

/// Returns the byte size of one vertex attribute value for an `MDLVertexFormat`.
pub(crate) fn vertex_format_bytes(format: usize) -> usize {
    if format == VERTEX_FORMAT_INVALID {
        return 0;
    }
    if format & VERTEX_FORMAT_PACKED_BIT != 0 {
        return 4;
    }
    let count = format & 0xF;
    let component_bytes = match format & VERTEX_FORMAT_TYPE_MASK {
        VERTEX_FORMAT_CHAR_BITS | VERTEX_FORMAT_UCHAR_BITS => 1,
        VERTEX_FORMAT_SHORT_BITS | VERTEX_FORMAT_USHORT_BITS | VERTEX_FORMAT_HALF_BITS => 2,
        VERTEX_FORMAT_INT_BITS | VERTEX_FORMAT_UINT_BITS | VERTEX_FORMAT_FLOAT_BITS => 4,
        _ => 0,
    };
    count * component_bytes
}

/// Reads up to 4 float components from `bytes` according to `format`.
pub(crate) fn unpack_vertex_element(bytes: &[u8], format: usize) -> [f32; 4] {
    let mut output = [0.0f32, 0.0, 0.0, 1.0];
    if format == VERTEX_FORMAT_INVALID {
        return output;
    }
    if format & VERTEX_FORMAT_PACKED_BIT != 0 {
        if bytes.len() < 4 {
            return output;
        }
        let packed = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let normalized = format & VERTEX_FORMAT_NORMALIZED_BIT != 0;
        let signed = (format & VERTEX_FORMAT_TYPE_MASK) == VERTEX_FORMAT_INT_BITS;
        for (lane, number) in output.iter_mut().take(3).enumerate() {
            let bits = (packed >> (lane * 10)) & 0x3FF;
            *number = if signed {
                let extended = ((bits as i32) << 22) >> 22;
                if normalized {
                    (extended as f32 / 511.0).clamp(-1.0, 1.0)
                } else {
                    extended as f32
                }
            } else if normalized {
                bits as f32 / 1023.0
            } else {
                bits as f32
            };
        }
        let alpha_bits = (packed >> 30) & 0x3;
        output[3] = if signed {
            let extended = ((alpha_bits as i32) << 30) >> 30;
            if normalized {
                (extended as f32).clamp(-1.0, 1.0)
            } else {
                extended as f32
            }
        } else if normalized {
            alpha_bits as f32 / 3.0
        } else {
            alpha_bits as f32
        };
        return output;
    }
    let count = (format & 0xF).min(4);
    let normalized = format & VERTEX_FORMAT_NORMALIZED_BIT != 0;
    let family = format & VERTEX_FORMAT_TYPE_MASK;
    for (lane, number) in output.iter_mut().take(count).enumerate() {
        *number = match family {
            VERTEX_FORMAT_FLOAT_BITS => read_f32(bytes, lane * 4),
            VERTEX_FORMAT_HALF_BITS => half_to_f32(read_u16(bytes, lane * 2)),
            VERTEX_FORMAT_CHAR_BITS => {
                let raw = bytes.get(lane).copied().unwrap_or(0) as i8 as f32;
                if normalized {
                    (raw / 127.0).clamp(-1.0, 1.0)
                } else {
                    raw
                }
            }
            VERTEX_FORMAT_UCHAR_BITS => {
                let raw = f32::from(bytes.get(lane).copied().unwrap_or(0));
                if normalized {
                    raw / 255.0
                } else {
                    raw
                }
            }
            VERTEX_FORMAT_SHORT_BITS => {
                let raw = read_u16(bytes, lane * 2) as i16 as f32;
                if normalized {
                    (raw / 32767.0).clamp(-1.0, 1.0)
                } else {
                    raw
                }
            }
            VERTEX_FORMAT_USHORT_BITS => {
                let raw = f32::from(read_u16(bytes, lane * 2));
                if normalized {
                    raw / 65535.0
                } else {
                    raw
                }
            }
            VERTEX_FORMAT_INT_BITS => read_u32(bytes, lane * 4) as i32 as f32,
            VERTEX_FORMAT_UINT_BITS => read_u32(bytes, lane * 4) as f32,
            _ => 0.0,
        };
    }
    output
}

/// Writes up to 4 float components into `target` according to `format`.
pub(crate) fn pack_vertex_element(target: &mut [u8], format: usize, values: [f32; 4]) {
    if format == VERTEX_FORMAT_INVALID {
        return;
    }
    if format & VERTEX_FORMAT_PACKED_BIT != 0 {
        if target.len() < 4 {
            return;
        }
        let normalized = format & VERTEX_FORMAT_NORMALIZED_BIT != 0;
        let signed = (format & VERTEX_FORMAT_TYPE_MASK) == VERTEX_FORMAT_INT_BITS;
        let mut packed = 0u32;
        for (lane, &component) in values.iter().take(3).enumerate() {
            let bits = if signed {
                let scaled = if normalized {
                    (component.clamp(-1.0, 1.0) * 511.0).round()
                } else {
                    component
                };
                (scaled as i32 as u32) & 0x3FF
            } else {
                let scaled = if normalized {
                    (component.clamp(0.0, 1.0) * 1023.0).round()
                } else {
                    component.max(0.0)
                };
                (scaled as u32) & 0x3FF
            };
            packed |= bits << (lane * 10);
        }
        let alpha = if normalized {
            (values[3].clamp(0.0, 1.0) * 3.0).round() as u32
        } else {
            values[3] as u32
        };
        packed |= (alpha & 0x3) << 30;
        target[..4].copy_from_slice(&packed.to_le_bytes());
        return;
    }
    let count = (format & 0xF).min(4);
    let normalized = format & VERTEX_FORMAT_NORMALIZED_BIT != 0;
    let family = format & VERTEX_FORMAT_TYPE_MASK;
    for (lane, &component) in values.iter().take(count).enumerate() {
        match family {
            VERTEX_FORMAT_FLOAT_BITS => write_slice(target, lane * 4, &component.to_le_bytes()),
            VERTEX_FORMAT_HALF_BITS => write_slice(target, lane * 2, &f32_to_half(component).to_le_bytes()),
            VERTEX_FORMAT_CHAR_BITS => {
                let scaled = if normalized {
                    (component.clamp(-1.0, 1.0) * 127.0).round()
                } else {
                    component
                };
                write_slice(target, lane, &[(scaled as i8) as u8]);
            }
            VERTEX_FORMAT_UCHAR_BITS => {
                let scaled = if normalized {
                    (component.clamp(0.0, 1.0) * 255.0).round()
                } else {
                    component
                };
                write_slice(target, lane, &[scaled.clamp(0.0, 255.0) as u8]);
            }
            VERTEX_FORMAT_SHORT_BITS => {
                let scaled = if normalized {
                    (component.clamp(-1.0, 1.0) * 32767.0).round()
                } else {
                    component
                };
                write_slice(target, lane * 2, &(scaled as i16).to_le_bytes());
            }
            VERTEX_FORMAT_USHORT_BITS => {
                let scaled = if normalized {
                    (component.clamp(0.0, 1.0) * 65535.0).round()
                } else {
                    component
                };
                write_slice(target, lane * 2, &(scaled.clamp(0.0, 65535.0) as u16).to_le_bytes());
            }
            VERTEX_FORMAT_INT_BITS => write_slice(target, lane * 4, &(component as i32).to_le_bytes()),
            VERTEX_FORMAT_UINT_BITS => write_slice(target, lane * 4, &(component.max(0.0) as u32).to_le_bytes()),
            _ => {}
        }
    }
}

/// Converts IEEE 754 binary16 bits to `f32`.
pub(crate) fn half_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exponent = u32::from((bits >> 10) & 0x1F);
    let mantissa = u32::from(bits & 0x3FF);
    let result_bits = if exponent == 0 {
        if mantissa == 0 {
            sign
        } else {
            let mut shift = 0u32;
            let mut fraction = mantissa;
            while (fraction & 0x400) == 0 {
                fraction <<= 1;
                shift += 1;
            }
            sign | ((127 - 14 - shift) << 23) | ((fraction & 0x3FF) << 13)
        }
    } else if exponent == 31 {
        sign | (0xFF << 23) | (mantissa << 13)
    } else {
        sign | ((exponent + 112) << 23) | (mantissa << 13)
    };
    f32::from_bits(result_bits)
}

/// Converts `f32` to IEEE 754 binary16 bits.
pub(crate) fn f32_to_half(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
    let mantissa = bits & 0x007F_FFFF;
    if exponent <= 0 {
        if exponent < -10 {
            return sign;
        }
        let shifted = (mantissa | 0x0080_0000) >> (14 - exponent);
        sign | shifted as u16
    } else if exponent >= 31 {
        sign | 0x7C00
    } else {
        sign | ((exponent as u16) << 10) | ((mantissa >> 13) as u16)
    }
}
