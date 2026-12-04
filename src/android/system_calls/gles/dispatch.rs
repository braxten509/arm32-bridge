//! Hand-written OpenGL ES handlers for buffers, vertex arrays, shaders, strings, and sync fences.
//!
//! Used by `super::handler` (and scanned by `super::names`). Uses `super` context/binding/mapping
//! helpers and `crate::engine::{log, runtime}`.
//!
//! Main parts, in order: `handler` dispatch for buffer bindings, VAOs, vertex pointers, draws,
//! buffer mapping, string/pointer arrays, sync fences, and pointer queries, plus `string_array`.

use std::ffi::c_void;

use super::{
    array_pointer, bind_vertex_array, buffer_bound_to, element_buffer, forget_vertex_arrays, guest_pointer,
    guest_pointer_or_offset, index_pointer, map_into_copy, remember_mapping, unmap, upload, with_bindings, with_group,
    Mapped, Syncs, GL_BUFFER_SIZE, GL_ELEMENT_ARRAY_BUFFER, GL_MAP_FLUSH_EXPLICIT_BIT, GL_MAP_WRITE_BIT, SYNCS,
};
use crate::engine::log;
use crate::engine::runtime::{self, mem, shared, ArgSource, Handler, Ret};
use crate::handler;

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "glBindBuffer" => handler!(|uc, args| {
            let (target, buffer) = (args.u32(), args.u32());
            with_bindings(|bindings| {
                if target == GL_ELEMENT_ARRAY_BUFFER {
                    let vertex_array = bindings.vertex_array;
                    bindings.element_buffers.insert(vertex_array, buffer);
                } else {
                    bindings.buffers.insert(target, buffer);
                }
            });
            unsafe { host!("glBindBuffer", fn(u32, u32))(target, buffer) };
            Ret::Void
        }),
        "glDeleteBuffers" => handler!(|uc, args| {
            let (count, buffers) = (args.i32(), args.u32());
            let names: Vec<u32> = (0..count.max(0) as u32)
                .map(|i| mem().read_u32(buffers + i * 4))
                .collect();
            with_group(|group| {
                for buffer in &names {
                    // Deleting a mapped buffer unmaps it; its copy is no longer valid.
                    if let Some(mapped) = group.mapped.remove(buffer) {
                        runtime::heap().free(mapped.copy);
                    }
                }
            });
            with_bindings(|bindings| {
                for &buffer in &names {
                    for bound in bindings
                        .buffers
                        .values_mut()
                        .chain(bindings.element_buffers.values_mut())
                    {
                        if *bound == buffer {
                            *bound = 0;
                        }
                    }
                }
            });
            unsafe { host!("glDeleteBuffers", fn(i32, *mut c_void))(count, guest_pointer(buffers)) };
            Ret::Void
        }),
        "glBindVertexArrayOES" => handler!(|uc, args| {
            let array = args.u32();
            bind_vertex_array(array);
            unsafe { host!("glBindVertexArrayOES", fn(u32))(array) };
            Ret::Void
        }),
        "glBindVertexArray" => handler!(|uc, args| {
            let array = args.u32();
            bind_vertex_array(array);
            unsafe { host!("glBindVertexArray", fn(u32))(array) };
            Ret::Void
        }),
        "glDeleteVertexArraysOES" => handler!(|uc, args| {
            let (count, arrays) = (args.i32(), args.u32());
            forget_vertex_arrays(count, arrays);
            unsafe { host!("glDeleteVertexArraysOES", fn(i32, *mut c_void))(count, guest_pointer(arrays)) };
            Ret::Void
        }),
        "glDeleteVertexArrays" => handler!(|uc, args| {
            let (count, arrays) = (args.i32(), args.u32());
            forget_vertex_arrays(count, arrays);
            unsafe { host!("glDeleteVertexArrays", fn(i32, *mut c_void))(count, guest_pointer(arrays)) };
            Ret::Void
        }),
        "glVertexAttribPointer" => handler!(|uc, args| {
            let (index, size, kind, normalized, stride, pointer) = (
                args.u32(),
                args.i32(),
                args.u32(),
                args.u32() as u8,
                args.i32(),
                args.u32(),
            );
            let host_pointer = array_pointer(pointer);
            unsafe {
                host!("glVertexAttribPointer", fn(u32, i32, u32, u8, i32, *mut c_void))(
                    index,
                    size,
                    kind,
                    normalized,
                    stride,
                    host_pointer,
                )
            };
            Ret::Void
        }),
        // GLES1 arrays: (size, type, stride, pointer) or (type, stride, pointer).
        "glVertexPointer" => handler!(|uc, args| {
            let (size, kind, stride, pointer) = (args.i32(), args.u32(), args.i32(), array_pointer(args.u32()));
            unsafe { host!("glVertexPointer", fn(i32, u32, i32, *mut c_void))(size, kind, stride, pointer) };
            Ret::Void
        }),
        "glColorPointer" => handler!(|uc, args| {
            let (size, kind, stride, pointer) = (args.i32(), args.u32(), args.i32(), array_pointer(args.u32()));
            unsafe { host!("glColorPointer", fn(i32, u32, i32, *mut c_void))(size, kind, stride, pointer) };
            Ret::Void
        }),
        "glTexCoordPointer" => handler!(|uc, args| {
            let (size, kind, stride, pointer) = (args.i32(), args.u32(), args.i32(), array_pointer(args.u32()));
            unsafe { host!("glTexCoordPointer", fn(i32, u32, i32, *mut c_void))(size, kind, stride, pointer) };
            Ret::Void
        }),
        "glMatrixIndexPointerOES" => handler!(|uc, args| {
            let (size, kind, stride, pointer) = (args.i32(), args.u32(), args.i32(), array_pointer(args.u32()));
            unsafe { host!("glMatrixIndexPointerOES", fn(i32, u32, i32, *mut c_void))(size, kind, stride, pointer) };
            Ret::Void
        }),
        "glWeightPointerOES" => handler!(|uc, args| {
            let (size, kind, stride, pointer) = (args.i32(), args.u32(), args.i32(), array_pointer(args.u32()));
            unsafe { host!("glWeightPointerOES", fn(i32, u32, i32, *mut c_void))(size, kind, stride, pointer) };
            Ret::Void
        }),
        "glNormalPointer" => handler!(|uc, args| {
            let (kind, stride, pointer) = (args.u32(), args.i32(), array_pointer(args.u32()));
            unsafe { host!("glNormalPointer", fn(u32, i32, *mut c_void))(kind, stride, pointer) };
            Ret::Void
        }),
        "glPointSizePointerOES" => handler!(|uc, args| {
            let (kind, stride, pointer) = (args.u32(), args.i32(), array_pointer(args.u32()));
            unsafe { host!("glPointSizePointerOES", fn(u32, i32, *mut c_void))(kind, stride, pointer) };
            Ret::Void
        }),
        "glDrawElements" => handler!(|uc, args| {
            let (mode, count, kind, indices) = (args.u32(), args.i32(), args.u32(), args.u32());
            let host_indices = index_pointer(indices);
            unsafe { host!("glDrawElements", fn(u32, i32, u32, *mut c_void))(mode, count, kind, host_indices) };
            Ret::Void
        }),
        "glShaderSource" => handler!(|uc, args| {
            let (shader, count, strings, lengths) = (args.u32(), args.i32(), args.u32(), args.u32());
            let pointers = string_array(strings, count);
            unsafe {
                host!("glShaderSource", fn(u32, i32, *const *mut c_void, *mut c_void))(
                    shader,
                    count,
                    pointers.as_ptr(),
                    guest_pointer(lengths),
                )
            };
            Ret::Void
        }),
        // One guest copy per text: contexts of different kinds (OpenGL ES 1
        // and 2 in one game) give different versions and extension lists.
        "glGetString" => handler!(|uc, args| {
            let which = args.u32();
            let text = unsafe { host!("glGetString", fn(u32) -> *const libc::c_char)(which) };
            if text.is_null() {
                return Ret::U32(0);
            }
            let text = unsafe { std::ffi::CStr::from_ptr(text) }.to_string_lossy().into_owned();
            let key = format!("glGetString:{which:#x}:{text}");
            if let Some(&address) = shared().state.data_imports.get(&key) {
                return Ret::U32(address);
            }
            Ret::U32(shared().cached_cstr(key, &text))
        }),
        "glMapBufferOES" => handler!(|uc, args| {
            let (target, _access) = (args.u32(), args.u32());
            let mut size = 0i32;
            unsafe { host!("glGetBufferParameteriv", fn(u32, u32, *mut i32))(target, GL_BUFFER_SIZE, &mut size) };
            if size <= 0 {
                return Ret::U32(0);
            }
            let copy = map_into_copy(target, 0, size as u32, 0);
            remember_mapping(Mapped {
                target,
                copy,
                offset: 0,
                length: size as u32,
                upload_on_unmap: true,
            });
            Ret::U32(copy)
        }),
        "glMapBufferRange" => handler!(|uc, args| {
            let (target, offset, length, access) = (args.u32(), args.u32(), args.u32(), args.u32());
            if length == 0 {
                return Ret::U32(0);
            }
            let copy = map_into_copy(target, offset, length, access);
            let upload_on_unmap = access & GL_MAP_WRITE_BIT != 0 && access & GL_MAP_FLUSH_EXPLICIT_BIT == 0;
            if access & 0x40 != 0 {
                static PERSISTENT_REPORTED: std::sync::Once = std::sync::Once::new();
                PERSISTENT_REPORTED.call_once(|| {
                    log::line("[gles] game maps buffers persistently; writes reach GL only on flush or unmap")
                });
            }
            remember_mapping(Mapped {
                target,
                copy,
                offset,
                length,
                upload_on_unmap,
            });
            Ret::U32(copy)
        }),
        "glFlushMappedBufferRange" | "glFlushMappedBufferRangeEXT" => handler!(|uc, args| {
            let (target, offset, length) = (args.u32(), args.u32(), args.u32());
            let buffer = buffer_bound_to(target);
            let found = with_group(|group| group.mapped.get(&buffer).map(|entry| (entry.copy, entry.offset)));
            if let Some((copy, start)) = found {
                upload(target, start + offset, length, copy + offset);
            }
            Ret::Void
        }),
        "glUnmapBufferOES" => handler!(|uc, args| Ret::U32(unmap(args.u32()))),
        "glUnmapBuffer" => handler!(|uc, args| Ret::U32(unmap(args.u32()))),
        "glGetStringi" => handler!(|uc, args| {
            let (which, index) = (args.u32(), args.u32());
            let key = format!("glGetStringi:{which:#x}:{index}");
            if let Some(&address) = shared().state.data_imports.get(&key) {
                return Ret::U32(address);
            }
            let text = unsafe { host!("glGetStringi", fn(u32, u32) -> *const libc::c_char)(which, index) };
            if text.is_null() {
                return Ret::U32(0);
            }
            let text = unsafe { std::ffi::CStr::from_ptr(text) }.to_string_lossy().into_owned();
            Ret::U32(shared().cached_cstr(key, &text))
        }),
        "glTransformFeedbackVaryings" => handler!(|uc, args| {
            let (program, count, varyings, mode) = (args.u32(), args.i32(), args.u32(), args.u32());
            let pointers = string_array(varyings, count);
            unsafe {
                host!("glTransformFeedbackVaryings", fn(u32, i32, *const *mut c_void, u32))(
                    program,
                    count,
                    pointers.as_ptr(),
                    mode,
                )
            };
            Ret::Void
        }),
        "glGetUniformIndices" => handler!(|uc, args| {
            let (program, count, names, indices) = (args.u32(), args.i32(), args.u32(), args.u32());
            let pointers = string_array(names, count);
            unsafe {
                host!("glGetUniformIndices", fn(u32, i32, *const *mut c_void, *mut c_void))(
                    program,
                    count,
                    pointers.as_ptr(),
                    guest_pointer(indices),
                )
            };
            Ret::Void
        }),
        "glCreateShaderProgramv" => handler!(|uc, args| {
            let (kind, count, strings) = (args.u32(), args.i32(), args.u32());
            let pointers = string_array(strings, count);
            Ret::U32(unsafe {
                host!("glCreateShaderProgramv", fn(u32, i32, *const *mut c_void) -> u32)(kind, count, pointers.as_ptr())
            })
        }),
        "glFenceSync" => handler!(|uc, args| {
            let (condition, flags) = (args.u32(), args.u32());
            let sync = unsafe { host!("glFenceSync", fn(u32, u32) -> *mut c_void)(condition, flags) };
            if sync.is_null() {
                return Ret::U32(0);
            }
            let mut syncs = SYNCS.lock().unwrap();
            let syncs = syncs.get_or_insert_with(Syncs::default);
            syncs.next = syncs.next.wrapping_add(1).max(1);
            syncs.objects.insert(syncs.next, sync as usize);
            Ret::U32(syncs.next)
        }),
        "glDeleteSync" => handler!(|uc, args| {
            let handle = args.u32();
            let sync = SYNCS
                .lock()
                .unwrap()
                .as_mut()
                .and_then(|table| table.objects.remove(&handle));
            if let Some(sync) = sync {
                unsafe { host!("glDeleteSync", fn(*mut c_void))(sync as *mut c_void) };
            }
            Ret::Void
        }),
        "glDeleteSyncAPPLE" => handler!(|uc, args| {
            let handle = args.u32();
            let sync = SYNCS
                .lock()
                .unwrap()
                .as_mut()
                .and_then(|table| table.objects.remove(&handle));
            if let Some(sync) = sync {
                unsafe { host!("glDeleteSyncAPPLE", fn(*mut c_void))(sync as *mut c_void) };
            }
            Ret::Void
        }),
        // The callback is guest code; the driver would call it as host code.
        "glDebugMessageCallback" => handler!(|uc, args| {
            log::line("[bridge] the game set a GL debug callback; ignored");
            Ret::Void
        }),
        // The array pointers the game set: a guest pointer (it was made a host
        // one) or a buffer offset. Anything else (the debug callback, which is
        // never passed on) reads as NULL.
        "glGetPointerv" => handler!(|uc, args| {
            let (name, out) = (args.u32(), args.u32());
            let mut pointer: *mut c_void = std::ptr::null_mut();
            unsafe { host!("glGetPointerv", fn(u32, *mut *mut c_void))(name, &mut pointer) };
            if out != 0 {
                mem().write_u32(out, guest_pointer_or_offset(pointer));
            }
            Ret::Void
        }),
        // The indices argument is a list of 32-bit guest pointers (or offsets
        // into the bound element buffer); the 64-bit driver reads 8-byte ones.
        "glMultiDrawElementsEXT" => handler!(|uc, args| {
            let (mode, counts, kind, indices, draw_count) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.i32());
            let has_buffer = element_buffer() != 0;
            let host_indices: Vec<*mut c_void> = (0..draw_count.max(0) as u32)
                .map(|i| {
                    let entry = mem().read_u32(indices + i * 4);
                    if has_buffer {
                        entry as usize as *mut c_void
                    } else {
                        guest_pointer(entry)
                    }
                })
                .collect();
            unsafe {
                host!(
                    "glMultiDrawElementsEXT",
                    fn(u32, *mut c_void, u32, *const *mut c_void, i32)
                )(mode, guest_pointer(counts), kind, host_indices.as_ptr(), draw_count)
            };
            Ret::Void
        }),
        // Driver memory sits outside the guest's 4 GiB, so the game can't use it.
        "glExtGetBufferPointervQCOM" => handler!(|uc, args| {
            log::line("[bridge] the game asked GL for a pointer; returning NULL");
            let (_target, out) = (args.u32(), args.u32());
            if out != 0 {
                mem().write_u32(out, 0);
            }
            Ret::Void
        }),
        "glGetVertexAttribPointerv" | "glGetBufferPointervOES" | "glGetBufferPointerv" => handler!(|uc, args| {
            log::line("[bridge] the game asked GL for a pointer; returning NULL");
            let (_x, _y, out) = (args.u32(), args.u32(), args.u32());
            if out != 0 {
                mem().write_u32(out, 0);
            }
            Ret::Void
        }),
        _ => None,
    }
}

/// Copies guest string pointers into a host pointer array.
fn string_array(strings: u32, count: i32) -> Vec<*mut c_void> {
    (0..count.max(0) as u32)
        .map(|i| guest_pointer(mem().read_u32(strings + i * 4)))
        .collect()
}
