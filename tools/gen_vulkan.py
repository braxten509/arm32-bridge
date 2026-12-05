#!/usr/bin/env python3
"""Generates src/android/system_calls/vulkan_generated.rs from Khronos vk.xml.

Used offline when updating Vulkan API 28 coverage. Uses tools/vulkan_schema.py for XML parsing,
layout computation, and NDK Clang _Static_assert verification, and tools/vulkan_emit.py for struct
and pNext chain marshalers.

Emits all 133 non-special Android API 28 libvulkan.so command handlers (the remaining 49 live in
src/android/system_calls/vulkan/special*.rs), including extension proc-address fallback for KHR and
ANDROID commands.

Main parts, in order: command handler emitter, symbol lookup selector, generate_rust(), and main().
"""

import argparse
from pathlib import Path

from vulkan_emit import emit_struct_readers_and_writers
from vulkan_schema import (
    DEFAULT_NDK,
    DEFAULT_OUTPUT,
    DEFAULT_VK_XML,
    DISPATCHABLE_HANDLES,
    PROMOTED_KHR_COMMANDS,
    SPECIAL_COMMANDS,
    CommandSpec,
    Registry,
    rust_snake,
    verify_layouts_with_clang,
)


def lookup_call_expression(command: CommandSpec) -> str:
    """Chooses cached dlsym lookup or dlsym + instance/device/KHR proc-address fallback."""
    needs_fallback = command.name.endswith(("KHR", "ANDROID")) or command.name in PROMOTED_KHR_COMMANDS
    if not needs_fallback or not command.parameters:
        return f'host_symbol(&ADDRESS, "{command.name}")'
    first_type = command.parameters[0].base_type
    if first_type == "VkInstance":
        return f'host_symbol_for_instance(&ADDRESS, h0, "{command.name}")'
    if first_type == "VkPhysicalDevice":
        return f'host_symbol_for_physical(&ADDRESS, h0, "{command.name}")'
    if first_type == "VkDevice":
        return f'host_symbol_for_device(&ADDRESS, h0, "{command.name}")'
    if first_type == "VkQueue":
        return f'host_symbol_for_queue(&ADDRESS, h0, "{command.name}")'
    if first_type == "VkCommandBuffer":
        return f'host_symbol_for_command_buffer(&ADDRESS, h0, "{command.name}")'
    return f'host_symbol(&ADDRESS, "{command.name}")'


def emit_command_handler(registry: Registry, command: CommandSpec) -> list[str]:
    """Emits one match arm inside vulkan_generated::handler() for a single Vulkan command."""
    lines = [f'        "{command.name}" => handler!(|uc, args| {{']
    lines.append("            let mut arena = MarshalArena::new();")
    lines.append("            let mut outputs: Vec<OutputLink> = Vec::new();")
    lines.append("            let memory = mem();")
    parameter_map = {parameter.name: parameter for parameter in command.parameters}
    argument_variables: list[str] = []
    ffi_types: list[str] = []
    post_writebacks: list[str] = []
    guest_variables: dict[str, str] = {}

    for index, parameter in enumerate(command.parameters):
        guest_slot = f"g{index}"
        guest_variables[parameter.name] = guest_slot
        if parameter.pointer_depth > 0 or parameter.array_length is not None:
            lines.append(f"            let {guest_slot} = args.u32();")
        elif parameter.base_type in DISPATCHABLE_HANDLES:
            lines.append(f"            let {guest_slot} = args.u32();")
        else:
            if parameter.base_type in ("float", "double"):
                raise ValueError(f"{command.name} takes scalar {parameter.base_type}; must be in SPECIAL_COMMANDS")
            size32, _ = registry.scalar_layout(parameter.base_type, 0, False)
            if size32 == 8:
                lines.append(f"            let {guest_slot} = args.u64();")
            else:
                lines.append(f"            let {guest_slot} = args.u32();")

    for index, parameter in enumerate(command.parameters):
        guest_slot = guest_variables[parameter.name]
        host_slot = f"h{index}"
        if parameter.pointer_depth == 0 and parameter.array_length is None:
            if parameter.base_type in DISPATCHABLE_HANDLES:
                lines.append(f"            let {host_slot} = handles::host_handle({guest_slot});")
                ffi_types.append("usize")
            elif parameter.base_type == "size_t":
                lines.append(f"            let {host_slot} = {guest_slot} as usize;")
                ffi_types.append("usize")
            else:
                size64, _ = registry.scalar_layout(parameter.base_type, 0, True)
                lines.append(f"            let {host_slot} = {guest_slot};")
                ffi_types.append("u64" if size64 == 8 else "u32")
            argument_variables.append(host_slot)
            continue

        if parameter.base_type == "VkAllocationCallbacks":
            lines.append(f"            let {host_slot}: *const c_void = std::ptr::null();")
            ffi_types.append("*const c_void")
            argument_variables.append(host_slot)
            continue

        if parameter.base_type == "char" and parameter.is_const:
            lines.append(f"            let {host_slot} = memory.host_or_null({guest_slot}) as *const c_void;")
            ffi_types.append("*const c_void")
            argument_variables.append(host_slot)
            continue

        if parameter.array_length is not None:
            lines.append(
                f"            let {host_slot} = if {guest_slot} != 0 {{ memory.host({guest_slot}) as *const c_void }} "
                "else { std::ptr::null() };"
            )
            ffi_types.append("*const c_void")
            argument_variables.append(host_slot)
            continue

        length_expression = parameter.length_expression
        if parameter.is_const:
            ffi_types.append("*const c_void")
            argument_variables.append(host_slot)
            lines.extend(
                emit_const_pointer_argument(
                    registry, parameter, parameter_map, guest_variables, guest_slot, host_slot, length_expression
                )
            )
            continue

        ffi_types.append("*mut c_void")
        argument_variables.append(host_slot)
        setup_lines, writeback_lines = emit_output_pointer_argument(
            registry, index, parameter, parameter_map, guest_variables, guest_slot, host_slot, length_expression
        )
        lines.extend(setup_lines)
        post_writebacks.extend(writeback_lines)

    return_ffi = "i32" if command.return_type == "VkResult" else "()"
    signature_types = ", ".join(ffi_types)
    call_arguments = ", ".join(argument_variables)
    lines.append("            static ADDRESS: AtomicUsize = AtomicUsize::new(0);")
    lines.append(f"            let raw = {lookup_call_expression(command)};")
    if command.return_type == "VkResult":
        lines.append("            if raw == 0 { return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32); }")
    else:
        lines.append("            if raw == 0 { return Ret::Void; }")
    lines.append(
        f'            let function: unsafe extern "C" fn({signature_types}) -> {return_ffi} = '
        "unsafe { std::mem::transmute(raw) };"
    )
    if command.return_type == "VkResult":
        lines.append(f"            let result = unsafe {{ function({call_arguments}) }};")
        if post_writebacks:
            lines.append("            if result >= 0 {")
            lines.extend(f"    {line}" for line in post_writebacks)
            lines.append("                write_pnext_outputs(&outputs);")
            lines.append("            }")
        else:
            lines.append("            if result >= 0 { write_pnext_outputs(&outputs); }")
        lines.append("            Ret::U32(result as u32)")
    else:
        lines.append(f"            unsafe {{ function({call_arguments}) }};")
        lines.extend(post_writebacks)
        lines.append("            write_pnext_outputs(&outputs);")
        lines.append("            Ret::Void")
    lines.append("        }),")
    return lines


def emit_const_pointer_argument(
    registry: Registry,
    parameter,
    parameter_map: dict,
    guest_variables: dict[str, str],
    guest_slot: str,
    host_slot: str,
    length_expression: str | None,
) -> list[str]:
    """Emits marshaling code for a const pointer or const array command parameter."""
    lines: list[str] = []
    if length_expression and length_expression in parameter_map:
        count_slot = guest_variables[length_expression]
        if parameter.base_type in DISPATCHABLE_HANDLES:
            lines.append(
                f"            let {host_slot} = if guest_range_mapped({guest_slot}, {count_slot} as usize, 4) {{"
            )
            lines.append(f"                let table = arena.alloc({count_slot} as usize * 8, 8) as *mut usize;")
            lines.append(f"                for i in 0..{count_slot} as usize {{")
            lines.append(
                f"                    let value = handles::host_handle(memory.read_u32({guest_slot} + (i * 4) as u32));"
            )
            lines.append("                    unsafe { *table.add(i) = value };")
            lines.append("                }")
            lines.append("                table as *const c_void")
            lines.append("            } else { std::ptr::null() };")
        elif parameter.base_type in registry.structs:
            nested = registry.structs[parameter.base_type]
            snake = rust_snake(nested.name)
            lines.append(
                f"            let {host_slot} = if guest_range_mapped("
                f"{guest_slot}, {count_slot} as usize, {nested.size32}) {{"
            )
            lines.append(
                f"                let table = arena.alloc({count_slot} as usize * {nested.size64}, {nested.align64});"
            )
            lines.append(f"                for i in 0..{count_slot} as usize {{")
            lines.append(
                f"                    write_{snake}_to_host(&mut arena, {guest_slot} + (i * {nested.size32}) as u32, "
                f"unsafe {{ table.add(i * {nested.size64}) }});"
            )
            lines.append("                }")
            lines.append("                table as *const c_void")
            lines.append("            } else { std::ptr::null() };")
        else:
            item_size, item_align = registry.scalar_layout(parameter.base_type, 0, True)
            lines.append(
                f"            let {host_slot} = if guest_range_mapped("
                f"{guest_slot}, {count_slot} as usize, {item_size}) {{"
            )
            lines.append(f"                let table = arena.alloc({count_slot} as usize * {item_size}, {item_align});")
            lines.append(
                f"                unsafe {{ std::ptr::copy_nonoverlapping(memory.host({guest_slot}), "
                f"table, {count_slot} as usize * {item_size}) }};"
            )
            lines.append("                table as *const c_void")
            lines.append("            } else { std::ptr::null() };")
    elif parameter.base_type in registry.structs:
        snake = rust_snake(parameter.base_type)
        lines.append(f"            let {host_slot} = marshal_{snake}_in(&mut arena, {guest_slot}) as *const c_void;")
    else:
        item_size, item_align = registry.scalar_layout(parameter.base_type, 0, True)
        lines.append(f"            let {host_slot} = if {guest_slot} != 0 {{")
        lines.append(f"                let slot = arena.alloc({item_size}, {item_align});")
        lines.append(
            f"                unsafe {{ std::ptr::copy_nonoverlapping(memory.host({guest_slot}), slot, {item_size}) }};"
        )
        lines.append("                slot as *const c_void")
        lines.append("            } else { std::ptr::null() };")
    return lines


def emit_output_pointer_argument(
    registry: Registry,
    index: int,
    parameter,
    parameter_map: dict,
    guest_variables: dict[str, str],
    guest_slot: str,
    host_slot: str,
    length_expression: str | None,
) -> tuple[list[str], list[str]]:
    """Emits setup and post-call writeback lines for an output or in-out command parameter."""
    lines: list[str] = []
    writebacks: list[str] = []
    count_is_pointer = False
    count_parameter_name = None
    count_expression_code = ""
    if length_expression and length_expression in parameter_map:
        count_parameter_name = length_expression
        count_is_pointer = parameter_map[length_expression].pointer_depth > 0
    elif length_expression and "->" in length_expression:
        struct_parameter, field_name = length_expression.split("->", 1)
        struct_type = parameter_map[struct_parameter].base_type
        field_offset = next(
            field.offset32 for field in registry.structs[struct_type].fields if field.name == field_name
        )
        count_expression_code = f"memory.read_u32({guest_variables[struct_parameter]} + {field_offset}) as usize"
        count_parameter_name = "__expr__"

    if count_parameter_name is not None:
        if count_parameter_name == "__expr__":
            count_read = count_expression_code
            written_read = count_expression_code
        elif count_is_pointer:
            count_guest = guest_variables[count_parameter_name]
            count_read = f"if {count_guest} != 0 {{ memory.read_u32({count_guest}) as usize }} else {{ 0 }}"
            written_read = (
                f"if {count_guest} != 0 {{ (memory.read_u32({count_guest}) as usize).min(cap_{index}) }} else {{ 0 }}"
            )
        else:
            count_guest = guest_variables[count_parameter_name]
            count_read = f"{count_guest} as usize"
            written_read = f"cap_{index}"

        lines.append(f"            let requested_{index} = if {guest_slot} != 0 {{ {count_read} }} else {{ 0 }};")
        if parameter.base_type in registry.structs:
            nested = registry.structs[parameter.base_type]
            snake = rust_snake(nested.name)
            lines.append(
                f"            let cap_{index} = if guest_range_mapped({guest_slot}, requested_{index}, "
                f"{nested.size32}) {{ requested_{index} }} else {{ 0 }};"
            )
            if nested.has_pnext:
                lines.append(f"            let mut array_outputs_{index}: Vec<OutputLink> = Vec::new();")
                lines.append(f"            let mut slot_ends_{index}: Vec<usize> = Vec::new();")
            lines.append(f"            let {host_slot} = if {guest_slot} == 0 {{")
            lines.append("                std::ptr::null_mut()")
            lines.append(f"            }} else if cap_{index} > 0 {{")
            lines.append(f"                let table = arena.alloc(cap_{index} * {nested.size64}, {nested.align64});")
            if nested.has_pnext:
                lines.append(f"                slot_ends_{index}.reserve(cap_{index});")
                lines.append(f"                for i in 0..cap_{index} {{")
                lines.append(
                    f"                    init_{snake}_out(&mut arena, {guest_slot} + (i * {nested.size32}) as u32, "
                    f"unsafe {{ table.add(i * {nested.size64}) }}, &mut array_outputs_{index});"
                )
                lines.append(f"                    slot_ends_{index}.push(array_outputs_{index}.len());")
                lines.append("                }")
            lines.append("                table as *mut c_void")
            lines.append("            } else {")
            lines.append(f"                arena.alloc({nested.size64}, {nested.align64}) as *mut c_void")
            lines.append("            };")
            writebacks.append(f"            if !{host_slot}.is_null() && cap_{index} > 0 {{")
            writebacks.append(f"                let written = {written_read};")
            writebacks.append("                for i in 0..written {")
            writebacks.append(
                f"                    write_{snake}_from_host("
                f"unsafe {{ ({host_slot} as *const u8).add(i * {nested.size64}) }}, "
                f"{guest_slot} + (i * {nested.size32}) as u32);"
            )
            writebacks.append("                }")
            if nested.has_pnext:
                writebacks.append(
                    f"                let valid_links = "
                    f"if written == 0 {{ 0 }} else {{ slot_ends_{index}[written - 1] }};"
                )
                writebacks.append(f"                write_pnext_outputs(&array_outputs_{index}[..valid_links]);")
            writebacks.append("            }")
        else:
            item_size, item_align = registry.scalar_layout(parameter.base_type, 0, True)
            lines.append(
                f"            let cap_{index} = if guest_range_mapped({guest_slot}, requested_{index}, "
                f"{item_size}) {{ requested_{index} }} else {{ 0 }};"
            )
            lines.append(f"            let {host_slot} = if {guest_slot} == 0 {{")
            lines.append("                std::ptr::null_mut()")
            lines.append(f"            }} else if cap_{index} > 0 {{")
            lines.append(f"                arena.alloc(cap_{index} * {item_size}, {item_align}) as *mut c_void")
            lines.append("            } else {")
            lines.append(f"                arena.alloc({item_size}, {item_align}) as *mut c_void")
            lines.append("            };")
            writebacks.append(f"            if !{host_slot}.is_null() && cap_{index} > 0 {{")
            writebacks.append(f"                let written = {written_read};")
            writebacks.append(
                f"                unsafe {{ std::ptr::copy_nonoverlapping({host_slot} as *const u8, "
                f"memory.host({guest_slot}), written * {item_size}) }};"
            )
            writebacks.append("            }")
        return lines, writebacks

    if parameter.base_type in registry.structs:
        snake = rust_snake(parameter.base_type)
        lines.append(
            f"            let {host_slot} = prepare_{snake}_out(&mut arena, {guest_slot}, &mut outputs) as *mut c_void;"
        )
        writebacks.append(f"            if !{host_slot}.is_null() {{")
        writebacks.append(f"                write_{snake}_from_host({host_slot} as *const u8, {guest_slot});")
        writebacks.append("            }")
        return lines, writebacks

    if parameter.base_type in DISPATCHABLE_HANDLES:
        lines.append(f"            let mut out_{index}: usize = 0;")
        lines.append(
            f"            let {host_slot} = if {guest_slot} != 0 {{ (&mut out_{index} as *mut usize).cast() }} "
            "else { std::ptr::null_mut() };"
        )
        writebacks.append(
            f"            if {guest_slot} != 0 {{ "
            f"memory.write_u32({guest_slot}, handles::guest_handle(out_{index})); }}"
        )
        return lines, writebacks

    item_size, item_align = registry.scalar_layout(parameter.base_type, 0, True)
    if item_size == 4 and parameter.base_type == "uint32_t":
        lines.append(f"            let {host_slot} = memory.host_or_null({guest_slot}) as *mut c_void;")
    else:
        lines.append(f"            let {host_slot} = if {guest_slot} != 0 {{")
        lines.append(f"                let slot = arena.alloc({item_size}, {item_align});")
        lines.append(
            f"                unsafe {{ std::ptr::copy_nonoverlapping(memory.host({guest_slot}), slot, {item_size}) }};"
        )
        lines.append("                slot as *mut c_void")
        lines.append("            } else { std::ptr::null_mut() };")
        writebacks.append(f"            if !{host_slot}.is_null() {{")
        writebacks.append(
            f"                unsafe {{ std::ptr::copy_nonoverlapping({host_slot} as *const u8, "
            f"memory.host({guest_slot}), {item_size}) }};"
        )
        writebacks.append("            }")
    return lines, writebacks


def generate_rust(registry: Registry) -> str:
    """Assembles the full src/android/system_calls/vulkan_generated.rs source text."""
    lines = [
        "// Generated by tools/gen_vulkan.py from Khronos vk.xml. Do not edit.",
        "#![allow(clippy::all, dead_code, unused_variables, unused_mut)]",
        "",
        "use std::ffi::c_void;",
        "use std::sync::atomic::AtomicUsize;",
        "",
        "use super::vulkan::{",
        "    guest_range_mapped, handles, host_symbol, host_symbol_for_command_buffer, host_symbol_for_device,",
        "    host_symbol_for_instance, host_symbol_for_physical, MarshalArena, VK_ERROR_EXTENSION_NOT_PRESENT,",
        "};",
        "use crate::engine::runtime::{mem, ArgSource, Handler, Ret};",
        "use crate::handler;",
        "",
    ]
    lines.extend(emit_struct_readers_and_writers(registry))
    lines.append("pub fn handler(name: &str) -> Option<Handler> {")
    lines.append("    match name {")
    for name in registry.api28_functions:
        if name in SPECIAL_COMMANDS:
            continue
        lines.extend(emit_command_handler(registry, registry.commands[name]))
    lines.append("        _ => None,")
    lines.append("    }")
    lines.append("}")
    lines.append("")
    return "\n".join(lines)


def main() -> None:
    """Parses CLI flags, optionally verifies layouts with Clang, and writes vulkan_generated.rs."""
    parser = argparse.ArgumentParser(description="Generate ARM32<->ARM64 Vulkan bridge code from vk.xml.")
    parser.add_argument("--vk-xml", type=Path, default=DEFAULT_VK_XML)
    parser.add_argument("--ndk", type=Path, default=DEFAULT_NDK)
    parser.add_argument("--output", type=Path, default=DEFAULT_OUTPUT)
    parser.add_argument("--verify", action="store_true", help="Verify all struct layouts with NDK Clang.")
    options = parser.parse_args()
    registry = Registry(options.vk_xml, options.ndk)
    if options.verify:
        verify_layouts_with_clang(registry, options.ndk)
        print(f"Verified {len(registry.structs)} Vulkan struct layouts on ARM32 and ARM64 Clang.")
    code = generate_rust(registry)
    options.output.write_text(code)
    print(f"Wrote {options.output} ({len(code.splitlines())} lines, {len(registry.api28_functions)} API 28 commands).")


if __name__ == "__main__":
    main()
