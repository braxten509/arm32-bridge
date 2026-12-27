//! Reading a part of an MSL value: `value.member`, `value.xyz` and `value[index]`.
//!
//! Used by `msl_expressions`. Uses `msl_scope`, `msl_argument_buffers` and `glsl_shapes`. A part of a value in a
//! buffer stays a place in that buffer, so that it can be written to as well.
//!
//! Main parts, in order: `member`, `index`, and the helpers that find an element and the lanes of a swizzle.

use super::glsl_shapes::{identifier, Shape};
use super::msl_scope::{Term, Translator};

impl Translator<'_> {
    /// Reads `receiver.field`: a member of a struct, or parts of a vector such as `xyz`.
    pub(crate) fn member(&mut self, receiver: Term, field: &str) -> Result<Term, String> {
        match receiver {
            Term::ArgumentBuffer {
                buffer_index,
                buffer_slot,
                struct_name,
                base_offset,
            } => self.argument_member(buffer_index, buffer_slot, &struct_name, base_offset, field),
            Term::Pointer {
                buffer,
                offset,
                element,
            } => {
                let first = Term::Place {
                    buffer,
                    offset,
                    shape: element,
                };
                self.member(first, field)
            }
            Term::Place { buffer, offset, shape } => match &shape {
                Shape::Struct(fields) => {
                    let wanted = identifier(field);
                    let (position, (_, inner)) = fields
                        .fields
                        .iter()
                        .enumerate()
                        .find(|(_, (name, _))| *name == wanted)
                        .ok_or_else(|| format!("no member '{field}' in {}", fields.name))?;
                    Ok(Term::Place {
                        buffer,
                        offset: offset.add(Shape::field_offsets(fields)[position]),
                        shape: inner.clone(),
                    })
                }
                Shape::Vector(base, lanes) | Shape::Packed(base, lanes) => {
                    let picked = swizzle(field, *lanes)?;
                    if let [lane] = picked[..] {
                        return Ok(Term::Place {
                            buffer,
                            offset: offset.add(u64::from(lane) * base.size()),
                            shape: Shape::Scalar(*base),
                        });
                    }
                    Ok(Term::SwizzledPlace {
                        buffer,
                        offset,
                        base: *base,
                        lanes: picked,
                    })
                }
                Shape::Matrix(base, columns, rows) if field == "columns" => {
                    let column = Shape::Vector(*base, *rows);
                    let shape = Shape::Array(Box::new(column), *columns);
                    Ok(Term::Place { buffer, offset, shape })
                }
                _ => Err(format!("'{field}' used on a value without members")),
            },
            // `position.xyzx.xyz`: the second choice counts within the first.
            Term::SwizzledPlace {
                buffer,
                offset,
                base,
                lanes,
            } => {
                let picked: Vec<u32> = swizzle(field, lanes.len() as u32)?
                    .into_iter()
                    .map(|lane| lanes[lane as usize])
                    .collect();
                if let [lane] = picked[..] {
                    return Ok(Term::Place {
                        buffer,
                        offset: offset.add(u64::from(lane) * base.size()),
                        shape: Shape::Scalar(base),
                    });
                }
                Ok(Term::SwizzledPlace {
                    buffer,
                    offset,
                    base,
                    lanes: picked,
                })
            }
            Term::Value {
                text,
                shape: Shape::Matrix(base, columns, rows),
                assignable,
            } if field == "columns" => Ok(Term::Value {
                text,
                shape: Shape::Array(Box::new(Shape::Vector(base, rows)), columns),
                assignable,
            }),
            Term::Value {
                text,
                shape,
                assignable,
            } => {
                let (suffix, shape) = match &shape {
                    Shape::Struct(fields) => {
                        let wanted = identifier(field);
                        let (_, inner) = fields
                            .fields
                            .iter()
                            .find(|(name, _)| *name == wanted)
                            .ok_or_else(|| format!("no member '{field}' in {}", fields.name))?;
                        (wanted, inner.clone())
                    }
                    Shape::Vector(base, lanes) | Shape::Packed(base, lanes) => {
                        let picked = swizzle(field, *lanes)?;
                        (field.to_string(), Shape::of(*base, picked.len() as u32))
                    }
                    _ => return Err(format!("'{field}' used on a value without members")),
                };
                Ok(Term::Value {
                    text: format!("{text}.{suffix}"),
                    shape,
                    assignable,
                })
            }
            _ => Err(format!("'{field}' used on a value without members")),
        }
    }

    /// Reads `receiver[index]`.
    pub(crate) fn index(&mut self, receiver: Term, index: &str) -> Result<Term, String> {
        match receiver {
            Term::Pointer {
                buffer,
                offset,
                element,
            } => Ok(Term::Place {
                buffer,
                offset: offset.add_scaled(index, element.stride()),
                shape: element,
            }),
            Term::Place { buffer, offset, shape } => {
                let (inner, stride) = element_of(&shape)?;
                Ok(Term::Place {
                    buffer,
                    offset: offset.add_scaled(index, stride),
                    shape: inner,
                })
            }
            Term::LocalPointer {
                array,
                array_element,
                byte_offset,
                view_element,
                assignable,
            } => {
                if view_element.glsl() != array_element.glsl() || view_element.stride() != array_element.stride() {
                    return Err(format!(
                        "indexing a local {} array through a {} pointer is not supported",
                        array_element.glsl(),
                        view_element.glsl()
                    ));
                }
                let stride = array_element.stride();
                let total_bytes = byte_offset.add_scaled(index, stride);
                let element_index = if total_bytes.dynamic.is_none() {
                    (total_bytes.constant / stride).to_string()
                } else {
                    format!("(({}) / {stride})", total_bytes.render())
                };
                Ok(Term::Value {
                    text: format!("{array}[{element_index}]"),
                    shape: array_element,
                    assignable,
                })
            }
            Term::Value {
                text,
                shape,
                assignable,
            } => match element_of(&shape) {
                Ok((inner, _)) => Ok(Term::Value {
                    text: format!("{text}[{index}]"),
                    shape: inner,
                    assignable,
                }),
                // `&values[k]` kept as a pointer: indexing it counts on from that element.
                Err(reason) => match last_element(&text) {
                    Some((array, start)) => Ok(Term::Value {
                        text: format!("{array}[int({start}) + int({index})]"),
                        shape,
                        assignable,
                    }),
                    None => Err(reason),
                },
            },
            swizzled @ Term::SwizzledPlace { .. } => {
                let (text, shape) = self.read(swizzled)?;
                self.index(Term::value(text, shape), index)
            }
            _ => Err("this value cannot be indexed".to_string()),
        }
    }
}

/// Splits `values[start]` into the array and the place in it.
fn last_element(text: &str) -> Option<(&str, &str)> {
    let inner = text.strip_suffix(']')?;
    let mut depth = 0;
    let (open, _) = inner.char_indices().rev().find(|(_, letter)| {
        depth += i32::from(*letter == ']') - i32::from(*letter == '[');
        depth < 0
    })?;
    Some((&inner[..open], &inner[open + 1..]))
}

/// The element shape and stride behind `value[index]`.
fn element_of(shape: &Shape) -> Result<(Shape, u64), String> {
    Ok(match shape {
        Shape::Array(element, _) => ((**element).clone(), element.stride()),
        Shape::Vector(base, _) | Shape::Packed(base, _) => (Shape::Scalar(*base), base.size()),
        Shape::Matrix(base, _, rows) => (Shape::Vector(*base, *rows), shape.alignment()),
        _ => return Err("this value cannot be indexed".to_string()),
    })
}

/// The lanes a swizzle such as `xyz` or `rgb` picks.
fn swizzle(field: &str, lanes: u32) -> Result<Vec<u32>, String> {
    let picked: Option<Vec<u32>> = field
        .chars()
        .map(|letter| match letter {
            'x' | 'r' => Some(0),
            'y' | 'g' => Some(1),
            'z' | 'b' => Some(2),
            'w' | 'a' => Some(3),
            _ => None,
        })
        .collect();
    picked
        .filter(|picked| (1..=4).contains(&picked.len()) && picked.iter().all(|&lane| lane < lanes))
        .ok_or_else(|| format!("'{field}' is not a swizzle of a {lanes}-lane vector"))
}
