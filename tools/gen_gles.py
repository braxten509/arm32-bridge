#!/usr/bin/env python3
"""Generates src/android/system_calls/gles_generated.rs from the NDK's OpenGL ES 1, 2 and 3.x headers.

Every compatible core and extension prototype becomes a handler that reads the 32-bit caller's
arguments, turns guest pointers into host pointers, and calls the real (64-bit) GL function.

Functions needing special treatment are listed in SPECIAL and written by hand under
src/android/system_calls/gles/. Extensions with any skipped prototype are emitted in
`UNSUPPORTED_EXTENSIONS` so `glGetString`/`glGetStringi` never advertise unbridged entry points.

Main parts, in order: the tables (hand-written calls, pointer kinds, types), header parsers,
`convert()` (one prototype to one handler arm), and the loop that writes `gles_generated.rs`.

usage: tools/gen_gles.py <ndk sysroot include dir> <output.rs>
"""

import re
import sys

INCLUDE, OUTPUT = sys.argv[1], sys.argv[2]

# Hand-written in src/android/system_calls/gles/{dispatch,extensions,textures}.rs.
SPECIAL = {
    "glVertexAttribPointer",
    "glDrawElements",
    "glShaderSource",
    "glGetString",
    "glGetIntegerv",
    "glGetInteger64v",
    "glGetFloatv",
    "glGetBooleanv",
    "glMapBufferOES",
    "glUnmapBufferOES",
    "glBindBuffer",
    "glBindVertexArrayOES",
    "glDeleteBuffers",
    "glDeleteVertexArraysOES",
    "glGetVertexAttribPointerv",
    "glGetBufferPointervOES",
    "glVertexPointer",
    "glColorPointer",
    "glTexCoordPointer",
    "glNormalPointer",
    "glPointSizePointerOES",
    "glMatrixIndexPointerOES",
    "glWeightPointerOES",
    "glGetPointerv",
    "glMultiDrawElementsEXT",
    "glMultiDrawElementsBaseVertexEXT",
    "glExtGetBufferPointervQCOM",
    "glBindVertexArray",
    "glDeleteVertexArrays",
    "glMapBufferRange",
    "glMapBufferRangeEXT",
    "glFlushMappedBufferRange",
    "glFlushMappedBufferRangeEXT",
    "glUnmapBuffer",
    "glGetBufferPointerv",
    "glGetStringi",
    "glTransformFeedbackVaryings",
    "glGetUniformIndices",
    "glCreateShaderProgramv",
    "glCreateShaderProgramvEXT",
    "glFenceSync",
    "glFenceSyncAPPLE",
    "glDeleteSync",
    "glDeleteSyncAPPLE",
    "glDebugMessageCallback",
    "glDebugMessageCallbackKHR",
    "glGetPointervKHR",
    "glObjectPtrLabel",
    "glObjectPtrLabelKHR",
    "glGetObjectPtrLabel",
    "glGetObjectPtrLabelKHR",
    "glEGLImageTargetTexture2DOES",
    "glEGLImageTargetRenderbufferStorageOES",
    "glBufferStorageExternalEXT",
    "glEGLImageTargetTexStorageEXT",
    "glEGLImageTargetTextureStorageEXT",
    "glTexStorage2D",
    "glTexStorage2DEXT",
    "glTexImage3DOES",
    "glTexSubImage3DOES",
    "glCompressedTexImage3DOES",
    "glCompressedTexSubImage3DOES",
    "glTexImage2D",
    "glTexSubImage2D",
    "glCompressedTexImage2D",
    "glCompressedTexSubImage2D",
    "glCopyTexImage2D",
    "glDeleteTextures",
}

# Platform-specific Win32 handles that do not apply on Android.
SKIPPED_PLATFORM = {
    "glImportMemoryWin32HandleEXT",
    "glImportSemaphoreWin32HandleEXT",
}

# Extensions whose entry points are stubbed or cannot uphold their full guest contract.
STUBBED_EXTENSIONS = {
    "GL_EXT_buffer_storage",
    "GL_KHR_debug",
    "GL_QCOM_extended_get",
}

# Pointer arguments that are an offset into a bound buffer when one is bound
# (else a guest address); the helper in gles.rs decides which.
BUFFER_POINTERS = {
    "indices": "index_pointer",
    "indirect": "indirect_pointer",
}
PIXEL_UNPACK = {
    "glTexImage2D",
    "glTexSubImage2D",
    "glCompressedTexImage2D",
    "glCompressedTexSubImage2D",
    "glTexImage3D",
    "glTexSubImage3D",
    "glCompressedTexImage3D",
    "glCompressedTexSubImage3D",
}
PIXEL_PACK = {"glReadPixels", "glReadnPixels", "glReadnPixelsEXT", "glReadnPixelsKHR"}
ARRAY_POINTERS = {"glVertexAttribIPointer"}

INTEGER = {
    "GLenum": ("u32", "a.u32()"),
    "GLuint": ("u32", "a.u32()"),
    "GLbitfield": ("u32", "a.u32()"),
    "GLint": ("i32", "a.i32()"),
    "GLclampx": ("i32", "a.i32()"),
    "GLsizei": ("i32", "a.i32()"),
    "GLfixed": ("i32", "a.i32()"),
    "GLboolean": ("u8", "a.u32() as u8"),
    "GLubyte": ("u8", "a.u32() as u8"),
    "GLshort": ("i16", "a.u32() as i16"),
    "GLushort": ("u16", "a.u32() as u16"),
    "GLfloat": ("f32", "a.f32()"),
    "GLclampf": ("f32", "a.f32()"),
    "GLdouble": ("f64", "a.f64()"),
    "GLintptr": ("isize", "a.i32() as isize"),
    "GLsizeiptr": ("isize", "a.i32() as isize"),
    "GLint64": ("i64", "a.i64()"),
    "GLuint64": ("u64", "a.u64()"),
    "GLint64EXT": ("i64", "a.i64()"),
    "GLuint64EXT": ("u64", "a.u64()"),
    "GLsync": ("*mut c_void", "sync_host(a.u32())"),
}
RETURNS = {
    "void": None,
    "GLenum": "u32",
    "GLuint": "u32",
    "GLint": "i32",
    "GLsizei": "i32",
    "GLboolean": "u8",
    "GLbitfield": "u32",
    "GLfloat": "f32",
    "GLuint64": "u64",
    "GLint64": "i64",
}

PROTOTYPE = re.compile(r"GL_API(?:CALL)?\s+(.+?)\s*GL_APIENTRY\s+(\w+)\s*\((.*?)\);", re.S)
EXTENSION_GUARD = re.compile(r"^#ifndef (GL_[A-Za-z0-9_]+)\s*$", re.M)


def parse(path, track_extensions=False):
    """Yields `(extension_name, result, name, parameters)` for every GL prototype in `path`."""
    text = open(path).read()
    guards = [(match.start(), match.group(1)) for match in EXTENSION_GUARD.finditer(text)] if track_extensions else []
    guard_index = 0
    current_extension = None
    for match in PROTOTYPE.finditer(text):
        while guard_index < len(guards) and guards[guard_index][0] < match.start():
            current_extension = guards[guard_index][1]
            guard_index += 1
        result, name, parameters = match.group(1).strip(), match.group(2), match.group(3).strip()
        yield current_extension, result, name, parameters


def convert(result, name, parameters):
    """Builds one Rust dispatch match arm for a GL prototype, or None if types need hand-written code."""
    if result not in RETURNS:
        return None
    params = [] if parameters in ("", "void") else [piece.strip() for piece in parameters.split(",")]
    rust_types, reads = [], []
    for param in params:
        has_array = "[" in param
        if param.count("*") > 1 or (has_array and "*" in param):
            # Arrays of pointers hold 32-bit guest pointers; write these by hand.
            return None
        if "*" in param or has_array:
            cleaned = re.sub(r"\[[^\]]*\]", "", param)
            parameter_name = cleaned.replace("*", " ").split()[-1]
            is_draw = name.startswith("glDraw") or name.startswith("glMultiDraw")
            if parameter_name in BUFFER_POINTERS and is_draw and "void" in cleaned:
                read = BUFFER_POINTERS[parameter_name]
            elif name in PIXEL_UNPACK and parameter_name in ("pixels", "data"):
                read = "unpack_pointer"
            elif name in PIXEL_PACK and parameter_name in ("pixels", "data"):
                read = "pack_pointer"
            elif name in ARRAY_POINTERS and parameter_name == "pointer":
                read = "array_pointer"
            else:
                read = "guest_pointer"
            rust_types.append("*mut c_void")
            reads.append(f"{read}(a.u32())")
            continue
        words = param.replace("const ", "").split()
        kind = words[0]
        if kind not in INTEGER:
            return None
        rust_types.append(INTEGER[kind][0])
        reads.append(INTEGER[kind][1])
    returned = RETURNS[result]
    signature = f'unsafe extern "C" fn({", ".join(rust_types)})' + (f" -> {returned}" if returned else "")
    lets = "".join(f"let p{i} = {read}; " for i, read in enumerate(reads))
    call = f"function({', '.join(f'p{i}' for i in range(len(reads)))})"
    body = (
        f"{lets}static ADDRESS: AtomicUsize = AtomicUsize::new(0); "
        f'let function: {signature} = unsafe {{ std::mem::transmute(host_function(&ADDRESS, "{name}")) }}; '
    )
    if returned is None:
        body += f"unsafe {{ {call} }}; Ret::Void"
    elif returned == "f32":
        body += f"Ret::F32(unsafe {{ {call} }})"
    elif returned in ("u64", "i64"):
        body += f"Ret::U64(unsafe {{ {call} }} as u64)"
    else:
        body += f"Ret::U32(unsafe {{ {call} }} as u32)"
    return f'        "{name}" => handler!(|uc, a| {{ {body} }}),'


lines = []
seen = set()
unsupported_extensions = set(STUBBED_EXTENSIONS)
sources = (
    list(parse(f"{INCLUDE}/GLES2/gl2.h"))
    + list(parse(f"{INCLUDE}/GLES2/gl2ext.h", track_extensions=True))
    + list(parse(f"{INCLUDE}/GLES3/gl3.h"))
    + list(parse(f"{INCLUDE}/GLES3/gl31.h"))
    + list(parse(f"{INCLUDE}/GLES3/gl32.h"))
    + list(parse(f"{INCLUDE}/GLES/gl.h"))
    + list(parse(f"{INCLUDE}/GLES/glext.h", track_extensions=True))
)
for extension, result, name, parameters in sources:
    if name in SKIPPED_PLATFORM:
        if extension:
            unsupported_extensions.add(extension)
        continue
    if name in SPECIAL or name in seen:
        continue
    arm = convert(result, name, parameters)
    if arm is None:
        print(f"skipped {name} ({extension}): unsupported types", file=sys.stderr)
        if extension:
            unsupported_extensions.add(extension)
        continue
    lines.append(arm)
    seen.add(name)

with open(OUTPUT, "w") as out:
    out.write("// Generated by tools/gen_gles.py from the NDK's GLES1, GLES2 and GLES3.x headers. Do not edit.\n")
    out.write("#![allow(clippy::all)]\n\n")
    out.write("use std::ffi::c_void;\nuse std::sync::atomic::AtomicUsize;\n\n")
    out.write(
        "use super::gles::{\n    array_pointer, guest_pointer, host_function, index_pointer, indirect_pointer, "
        "pack_pointer, sync_host,\n    unpack_pointer,\n};\n"
    )
    out.write("use crate::engine::runtime::{ArgSource, Handler, Ret};\nuse crate::handler;\n\n")
    out.write("/// GL extensions whose headers contain entry points that are not bridged.\n")
    out.write("pub const UNSUPPORTED_EXTENSIONS: &[&str] = &[\n")
    for extension in sorted(unsupported_extensions):
        out.write(f'    "{extension}",\n')
    out.write("];\n\n")
    out.write("pub fn handler(name: &str) -> Option<Handler> {\n    match name {\n")
    out.write("\n".join(lines))
    out.write("\n        _ => None,\n    }\n}\n")
print(f"generated {len(seen)} GL handlers; {len(unsupported_extensions)} filtered extensions", file=sys.stderr)
