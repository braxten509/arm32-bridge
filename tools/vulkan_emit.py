"""Rust code emitters for Vulkan LP32<->LP64 struct marshalers and pNext chain walkers.

Used by tools/gen_vulkan.py to emit size/alignment constants, marshal_*_in, write_*_to_host,
prepare_*_out, init_*_out, write_*_from_host, and pNext dispatch functions.

Uses tools/vulkan_schema.py for Registry, FieldSpec, StructSpec, DISPATCHABLE_HANDLES, and
rust_snake.

Main parts, in order: descriptor discriminant constants, struct marshaling emitters, field input
translators, output writers, and pNext chain dispatch emitters.
"""

from vulkan_schema import DISPATCHABLE_HANDLES, FieldSpec, Registry, StructSpec, rust_snake

# Structs with fields whose pointers may be uninitialized unless a sibling discriminant selects them.
DESCRIPTOR_WRITE_IMAGE_TYPES = "0 | 1 | 2 | 3 | 10"
DESCRIPTOR_WRITE_TEXEL_TYPES = "4 | 5"
DESCRIPTOR_WRITE_BUFFER_TYPES = "6 | 7 | 8 | 9"


def emit_struct_readers_and_writers(registry: Registry) -> list[str]:
    """Emits layout constants, struct marshalers, output writers, and pNext dispatchers."""
    lines: list[str] = []
    for name, spec in sorted(registry.structs.items()):
        snake = rust_snake(name)
        lines.append(f"pub const SIZE32_{snake.upper()}: usize = {spec.size32};")
        lines.append(f"pub const SIZE64_{snake.upper()}: usize = {spec.size64};")
        lines.append(f"pub const ALIGN64_{snake.upper()}: usize = {spec.align64};")
    lines.append("")

    for name, spec in sorted(registry.structs.items()):
        snake = rust_snake(name)
        lines.extend(emit_marshal_in_function(registry, spec, snake))
        lines.extend(emit_prepare_out_function(spec, snake))
        lines.extend(emit_write_out_function(registry, spec, snake))

    lines.extend(emit_pnext_dispatch(registry))
    return lines


def emit_marshal_in_function(registry: Registry, spec: StructSpec, snake: str) -> list[str]:
    """Emits marshal_<struct>_in and write_<struct>_to_host for one Vulkan struct."""
    lines = [
        f"pub fn marshal_{snake}_in(arena: &mut MarshalArena, guest: u32) -> *mut u8 {{",
        "    if guest == 0 {",
        "        return std::ptr::null_mut();",
        "    }",
        f"    let host = arena.alloc({spec.size64}, {spec.align64});",
        f"    write_{snake}_to_host(arena, guest, host);",
        "    host",
        "}",
        "",
        f"pub fn write_{snake}_to_host(arena: &mut MarshalArena, guest: u32, host: *mut u8) {{",
        "    let memory = mem();",
    ]
    if spec.is_identical_pod:
        lines.append(f"    unsafe {{ std::ptr::copy_nonoverlapping(memory.host(guest), host, {spec.size64}) }};")
        lines.append("}")
        lines.append("")
        return lines

    field_by_name = {field.name: field for field in spec.fields}
    if spec.name == "VkGraphicsPipelineCreateInfo":
        raster_offset = field_by_name["pRasterizationState"].offset32
        raster_spec = registry.structs["VkPipelineRasterizationStateCreateInfo"]
        discard_offset = next(item.offset32 for item in raster_spec.fields if item.name == "rasterizerDiscardEnable")
        dynamic_offset = field_by_name["pDynamicState"].offset32
        dynamic_spec = registry.structs["VkPipelineDynamicStateCreateInfo"]
        lines.append(f"    let raster_guest = memory.read_u32(guest + {raster_offset});")
        lines.append(
            f"    let rasterizer_discard = guest_range_mapped(raster_guest, 1, {raster_spec.size32}) "
            f"&& memory.read_u32(raster_guest + {discard_offset}) != 0;"
        )
        lines.append(f"    let dynamic_guest = memory.read_u32(guest + {dynamic_offset});")
        lines.append("    let mut dynamic_viewport = false;")
        lines.append("    let mut dynamic_scissor = false;")
        lines.append(
            f"    if guest_range_mapped(dynamic_guest, 1, {dynamic_spec.size32}) "
            f"&& memory.read_u32(dynamic_guest) == {dynamic_spec.stype_value} {{"
        )
        lines.append("        let dynamic_count = memory.read_u32(dynamic_guest + 12) as usize;")
        lines.append("        let dynamic_list = memory.read_u32(dynamic_guest + 16);")
        lines.append("        if guest_range_mapped(dynamic_list, dynamic_count, 4) {")
        lines.append("            for i in 0..dynamic_count {")
        lines.append("                match memory.read_u32(dynamic_list + (i * 4) as u32) {")
        lines.append("                    0 => dynamic_viewport = true,")
        lines.append("                    1 => dynamic_scissor = true,")
        lines.append("                    _ => {}")
        lines.append("                }")
        lines.append("            }")
        lines.append("        }")
        lines.append("    }")

    for field in spec.fields:
        lines.extend(emit_field_in(registry, spec, field, field_by_name))
    lines.append("}")
    lines.append("")
    return lines


def read_count_expression(field_by_name: dict[str, FieldSpec], expression: str) -> str:
    """Translates a vk.xml len/altlen expression into a Rust usize read from guest memory."""
    if expression in field_by_name:
        target = field_by_name[expression]
        return f"memory.read_u32(guest + {target.offset32}) as usize"
    if expression == "(rasterizationSamples + 31) / 32":
        target = field_by_name["rasterizationSamples"]
        return f"(memory.read_u32(guest + {target.offset32}) as usize).div_ceil(32)"
    if expression == "codeSize / 4":
        target = field_by_name["codeSize"]
        return f"(memory.read_u32(guest + {target.offset32}) as usize) / 4"
    return "1"


def emit_field_in(
    registry: Registry,
    spec: StructSpec,
    field: FieldSpec,
    field_by_name: dict[str, FieldSpec],
) -> list[str]:
    """Emits LP32->LP64 marshaling code for one field inside write_<struct>_to_host."""
    guest_offset = field.offset32
    host_offset = field.offset64
    output: list[str] = []

    if field.name == "pNext":
        output.append(
            f"    let pnext_host = marshal_pnext_in(arena, memory.read_u32(guest + {guest_offset})) as usize;"
        )
        output.append(f"    unsafe {{ *(host.add({host_offset}) as *mut usize) = pnext_host }};")
        return output

    if spec.name == "VkAllocationCallbacks":
        return output

    if field.pointer_depth == 0:
        return emit_inline_field_in(registry, field, guest_offset, host_offset)

    if field.base_type == "ANativeWindow":
        output.append(
            f"    unsafe {{ *(host.add({host_offset}) as *mut usize) = "
            f"handles::native_window_host(memory.read_u32(guest + {guest_offset})) }};"
        )
        return output
    if field.base_type == "AHardwareBuffer":
        output.append(
            f"    unsafe {{ *(host.add({host_offset}) as *mut usize) = "
            f"handles::hardware_buffer_host(memory.read_u32(guest + {guest_offset})) }};"
        )
        return output

    guard = pointer_field_guard(spec, field, field_by_name)
    field_snake = rust_snake(field.name)
    pointer_name = f"guest_{field_snake}"
    output.append(f"    let {pointer_name} = memory.read_u32(guest + {guest_offset});")

    if field.pointer_depth == 2 and field.base_type == "char":
        count_code = read_count_expression(field_by_name, (field.length_expression or "").split(",")[0])
        output.append(f"    let host_{field_snake} = if {pointer_name} != 0 {{")
        output.append(f"        let count = {count_code};")
        output.append(f"        if guest_range_mapped({pointer_name}, count, 4) {{")
        output.append("            let table = arena.alloc(count * 8, 8) as *mut usize;")
        output.append("            for i in 0..count {")
        output.append(f"                let item = memory.read_u32({pointer_name} + (i * 4) as u32);")
        output.append("                unsafe { *table.add(i) = memory.host_or_null(item) as usize };")
        output.append("            }")
        output.append("            table as usize")
        output.append("        } else { 0 }")
        output.append("    } else { 0 };")
        output.append(f"    unsafe {{ *(host.add({host_offset}) as *mut usize) = host_{field_snake} }};")
        return output

    if field.base_type in ("void", "char"):
        output.append(
            f"    unsafe {{ *(host.add({host_offset}) as *mut usize) = memory.host_or_null({pointer_name}) as usize }};"
        )
        return output

    raw_length = field.alternate_length_expression or field.length_expression
    is_array = raw_length is not None and raw_length != "null-terminated"
    count_code = read_count_expression(field_by_name, raw_length) if is_array else "1"
    prefix = f"{guard} && " if guard else ""

    if field.base_type in DISPATCHABLE_HANDLES:
        output.append(f"    let host_{field_snake} = if {prefix}{pointer_name} != 0 {{")
        output.append(f"        let count = {count_code};")
        output.append(f"        if guest_range_mapped({pointer_name}, count, 4) {{")
        output.append("            let table = arena.alloc(count * 8, 8) as *mut usize;")
        output.append("            for i in 0..count {")
        output.append(
            f"                let item = handles::host_handle(memory.read_u32({pointer_name} + (i * 4) as u32));"
        )
        output.append("                unsafe { *table.add(i) = item };")
        output.append("            }")
        output.append("            table as usize")
        output.append("        } else { 0 }")
        output.append("    } else { 0 };")
        output.append(f"    unsafe {{ *(host.add({host_offset}) as *mut usize) = host_{field_snake} }};")
        return output

    if field.base_type in registry.structs:
        return output + emit_struct_pointer_in(
            registry, spec, field, field_snake, pointer_name, prefix, count_code, host_offset
        )

    return output + emit_scalar_pointer_in(
        registry, spec, field, field_snake, pointer_name, prefix, count_code, host_offset
    )


def emit_inline_field_in(
    registry: Registry,
    field: FieldSpec,
    guest_offset: int,
    host_offset: int,
) -> list[str]:
    """Emits marshaling code for a non-pointer struct field (inline struct, handle, or scalar)."""
    output: list[str] = []
    count = 1
    for dimension in field.array_dimensions:
        count *= dimension
    if field.base_type in registry.structs:
        nested = registry.structs[field.base_type]
        nested_snake = rust_snake(nested.name)
        if nested.is_identical_pod:
            output.append(
                f"    unsafe {{ std::ptr::copy_nonoverlapping(memory.host(guest + {guest_offset}), "
                f"host.add({host_offset}), {field.size64}) }};"
            )
        elif count == 1:
            output.append(
                f"    write_{nested_snake}_to_host("
                f"arena, guest + {guest_offset}, unsafe {{ host.add({host_offset}) }});"
            )
        else:
            output.append(f"    for i in 0..{count}usize {{")
            output.append(
                f"        write_{nested_snake}_to_host(arena, guest + {guest_offset} + (i * {nested.size32}) as u32, "
                f"unsafe {{ host.add({host_offset} + i * {nested.size64}) }});"
            )
            output.append("    }")
    elif field.base_type in DISPATCHABLE_HANDLES:
        if count == 1:
            output.append(
                f"    unsafe {{ *(host.add({host_offset}) as *mut usize) = "
                f"handles::host_handle(memory.read_u32(guest + {guest_offset})) }};"
            )
        else:
            output.append(f"    for i in 0..{count}usize {{")
            output.append(
                f"        let value = handles::host_handle(memory.read_u32(guest + {guest_offset} + (i * 4) as u32));"
            )
            output.append(f"        unsafe {{ *(host.add({host_offset} + i * 8) as *mut usize) = value }};")
            output.append("    }")
    elif field.base_type == "size_t":
        output.append(
            f"    unsafe {{ *(host.add({host_offset}) as *mut usize) = "
            f"memory.read_u32(guest + {guest_offset}) as usize }};"
        )
    elif field.base_type.startswith("PFN_"):
        output.append(f"    unsafe {{ *(host.add({host_offset}) as *mut usize) = 0 }};")
    else:
        output.append(
            f"    unsafe {{ std::ptr::copy_nonoverlapping(memory.host(guest + {guest_offset}), "
            f"host.add({host_offset}), {field.size64}) }};"
        )
    return output


def pointer_field_guard(
    spec: StructSpec,
    field: FieldSpec,
    field_by_name: dict[str, FieldSpec],
) -> str | None:
    """Returns a Rust condition expression gating pointers that Vulkan allows to be uninitialized."""
    if spec.name == "VkWriteDescriptorSet":
        type_offset = field_by_name["descriptorType"].offset32
        if field.name == "pImageInfo":
            return f"matches!(memory.read_u32(guest + {type_offset}), {DESCRIPTOR_WRITE_IMAGE_TYPES})"
        if field.name == "pTexelBufferView":
            return f"matches!(memory.read_u32(guest + {type_offset}), {DESCRIPTOR_WRITE_TEXEL_TYPES})"
        if field.name == "pBufferInfo":
            return f"matches!(memory.read_u32(guest + {type_offset}), {DESCRIPTOR_WRITE_BUFFER_TYPES})"
    if spec.name == "VkDescriptorSetLayoutBinding" and field.name == "pImmutableSamplers":
        type_offset = field_by_name["descriptorType"].offset32
        return f"matches!(memory.read_u32(guest + {type_offset}), 0 | 1)"
    if (
        spec.name in ("VkBufferCreateInfo", "VkImageCreateInfo", "VkSwapchainCreateInfoKHR")
        and field.name == "pQueueFamilyIndices"
    ):
        sharing_field = "imageSharingMode" if spec.name == "VkSwapchainCreateInfoKHR" else "sharingMode"
        sharing_offset = field_by_name[sharing_field].offset32
        return f"memory.read_u32(guest + {sharing_offset}) == 1"
    if spec.name == "VkGraphicsPipelineCreateInfo" and field.name in (
        "pViewportState",
        "pMultisampleState",
        "pDepthStencilState",
        "pColorBlendState",
    ):
        return "!rasterizer_discard"
    return None


def emit_struct_pointer_in(
    registry: Registry,
    spec: StructSpec,
    field: FieldSpec,
    field_snake: str,
    pointer_name: str,
    prefix: str,
    count_code: str,
    host_offset: int,
) -> list[str]:
    """Emits marshaling code for a pointer-to-struct or pointer-to-struct-array field."""
    nested = registry.structs[field.base_type]
    nested_snake = rust_snake(nested.name)
    mapped_check = f"guest_range_mapped({pointer_name}, count, {nested.size32})"
    if (
        spec.name == "VkGraphicsPipelineCreateInfo"
        and field.name
        in (
            "pTessellationState",
            "pViewportState",
            "pMultisampleState",
            "pDepthStencilState",
            "pColorBlendState",
            "pDynamicState",
        )
        and nested.stype_value is not None
    ):
        mapped_check = f"{mapped_check} && memory.read_u32({pointer_name}) == {nested.stype_value}"
    output: list[str] = []
    if spec.name == "VkPipelineViewportStateCreateInfo" and field.name in ("pViewports", "pScissors"):
        output.append(f"    let host_{field_snake} = if {pointer_name} != 0 {{")
        output.append(f"        let count = {count_code};")
        output.append(f"        if {mapped_check} {{")
        output.append(f"            memory.host({pointer_name}) as usize")
        output.append("        } else { 0 }")
        output.append("    } else { 0 };")
        output.append(f"    unsafe {{ *(host.add({host_offset}) as *mut usize) = host_{field_snake} }};")
        return output
    if nested.is_identical_pod and nested.align64 <= 4:
        output.append(f"    let host_{field_snake} = if {prefix}{pointer_name} != 0 {{")
        output.append(f"        let count = {count_code};")
        output.append(f"        if {mapped_check} {{")
        output.append(f"            memory.host({pointer_name}) as usize")
        output.append("        } else { 0 }")
        output.append("    } else { 0 };")
        output.append(f"    unsafe {{ *(host.add({host_offset}) as *mut usize) = host_{field_snake} }};")
        return output
    output.append(f"    let host_{field_snake} = if {prefix}{pointer_name} != 0 {{")
    output.append(f"        let count = {count_code};")
    output.append(f"        if {mapped_check} {{")
    output.append(f"            let table = arena.alloc(count * {nested.size64}, {nested.align64});")
    output.append("            for i in 0..count {")
    output.append(
        f"                write_{nested_snake}_to_host(arena, {pointer_name} + (i * {nested.size32}) as u32, "
        f"unsafe {{ table.add(i * {nested.size64}) }});"
    )
    output.append("            }")
    if spec.name == "VkGraphicsPipelineCreateInfo" and field.name == "pViewportState":
        viewports_offset = next(item.offset64 for item in nested.fields if item.name == "pViewports")
        scissors_offset = next(item.offset64 for item in nested.fields if item.name == "pScissors")
        output.append(
            f"            if dynamic_viewport {{ unsafe {{ *(table.add({viewports_offset}) as *mut usize) = 0 }}; }}"
        )
        output.append(
            f"            if dynamic_scissor {{ unsafe {{ *(table.add({scissors_offset}) as *mut usize) = 0 }}; }}"
        )
    output.append("            table as usize")
    output.append("        } else { 0 }")
    output.append("    } else { 0 };")
    output.append(f"    unsafe {{ *(host.add({host_offset}) as *mut usize) = host_{field_snake} }};")
    return output


def emit_scalar_pointer_in(
    registry: Registry,
    spec: StructSpec,
    field: FieldSpec,
    field_snake: str,
    pointer_name: str,
    prefix: str,
    count_code: str,
    host_offset: int,
) -> list[str]:
    """Emits marshaling code for a pointer-to-scalar or non-dispatchable handle array field."""
    item_size, item_align = registry.scalar_layout(field.base_type, 0, True)
    output: list[str] = []
    if spec.name == "VkPresentInfoKHR" and field.name == "pResults":
        output.append(
            f"    unsafe {{ *(host.add({host_offset}) as *mut usize) = memory.host_or_null({pointer_name}) as usize }};"
        )
        return output
    mapped_check = f"guest_range_mapped({pointer_name}, count, {item_size})"
    if item_align <= 4:
        output.append(f"    let host_{field_snake} = if {prefix}{pointer_name} != 0 {{")
        output.append(f"        let count = {count_code};")
        output.append(f"        if {mapped_check} {{")
        output.append(f"            memory.host({pointer_name}) as usize")
        output.append("        } else { 0 }")
        output.append("    } else { 0 };")
        output.append(f"    unsafe {{ *(host.add({host_offset}) as *mut usize) = host_{field_snake} }};")
        return output
    output.append(f"    let host_{field_snake} = if {prefix}{pointer_name} != 0 {{")
    output.append(f"        let count = {count_code};")
    output.append(f"        if {mapped_check} {{")
    output.append(f"            let table = arena.alloc(count * {item_size}, {item_align});")
    output.append(
        f"            unsafe {{ std::ptr::copy_nonoverlapping("
        f"memory.host({pointer_name}), table, count * {item_size}) }};"
    )
    output.append("            table as usize")
    output.append("        } else { 0 }")
    output.append("    } else { 0 };")
    output.append(f"    unsafe {{ *(host.add({host_offset}) as *mut usize) = host_{field_snake} }};")
    return output


def emit_prepare_out_function(spec: StructSpec, snake: str) -> list[str]:
    """Emits prepare_<struct>_out and init_<struct>_out for query output structs."""
    lines = [
        f"pub fn prepare_{snake}_out("
        "arena: &mut MarshalArena, guest: u32, outputs: &mut Vec<OutputLink>) -> *mut u8 {",
        "    if guest == 0 {",
        "        return std::ptr::null_mut();",
        "    }",
        f"    let host = arena.alloc({spec.size64}, {spec.align64});",
        f"    init_{snake}_out(arena, guest, host, outputs);",
        "    host",
        "}",
        "",
        f"pub fn init_{snake}_out("
        "arena: &mut MarshalArena, guest: u32, host: *mut u8, outputs: &mut Vec<OutputLink>) {",
    ]
    if spec.has_pnext:
        lines.append("    let memory = mem();")
        lines.append("    let stype = memory.read_u32(guest);")
        lines.append("    unsafe { *(host as *mut u32) = stype };")
        lines.append("    let pnext = prepare_pnext_out(arena, memory.read_u32(guest + 4), outputs) as usize;")
        lines.append("    unsafe { *(host.add(8) as *mut usize) = pnext };")
    else:
        lines.append("    let _ = (arena, guest, host, outputs);")
    lines.append("}")
    lines.append("")
    return lines


def emit_write_out_function(registry: Registry, spec: StructSpec, snake: str) -> list[str]:
    """Emits write_<struct>_from_host copying LP64 fields back into the LP32 guest struct."""
    lines = [
        f"pub fn write_{snake}_from_host(host: *const u8, guest: u32) {{",
        "    if guest == 0 || host.is_null() {",
        "        return;",
        "    }",
        "    let memory = mem();",
    ]
    if spec.is_identical_pod:
        lines.append(f"    unsafe {{ std::ptr::copy_nonoverlapping(host, memory.host(guest), {spec.size32}) }};")
        lines.append("}")
        lines.append("")
        return lines

    for field in spec.fields:
        guest_offset = field.offset32
        host_offset = field.offset64
        if field.name == "pNext" or field.pointer_depth > 0 or field.base_type.startswith("PFN_"):
            continue
        count = 1
        for dimension in field.array_dimensions:
            count *= dimension
        if field.base_type in registry.structs:
            nested = registry.structs[field.base_type]
            nested_snake = rust_snake(nested.name)
            if nested.is_identical_pod:
                lines.append(
                    f"    unsafe {{ std::ptr::copy_nonoverlapping(host.add({host_offset}), "
                    f"memory.host(guest + {guest_offset}), {field.size32}) }};"
                )
            elif count == 1:
                lines.append(
                    f"    write_{nested_snake}_from_host(unsafe {{ host.add({host_offset}) }}, guest + {guest_offset});"
                )
            else:
                lines.append(f"    for i in 0..{count}usize {{")
                lines.append(
                    f"        write_{nested_snake}_from_host("
                    f"unsafe {{ host.add({host_offset} + i * {nested.size64}) }}, "
                    f"guest + {guest_offset} + (i * {nested.size32}) as u32);"
                )
                lines.append("    }")
        elif field.base_type in DISPATCHABLE_HANDLES:
            if count == 1:
                lines.append(
                    f"    memory.write_u32(guest + {guest_offset}, "
                    f"handles::guest_handle(unsafe {{ *(host.add({host_offset}) as *const usize) }}));"
                )
            else:
                lines.append(f"    for i in 0..{count}usize {{")
                lines.append(
                    "        let value = handles::guest_handle("
                    f"unsafe {{ *(host.add({host_offset} + i * 8) as *const usize) }});"
                )
                lines.append(f"        memory.write_u32(guest + {guest_offset} + (i * 4) as u32, value);")
                lines.append("    }")
        elif field.base_type == "size_t":
            lines.append(
                f"    memory.write_u32(guest + {guest_offset}, "
                f"unsafe {{ *(host.add({host_offset}) as *const usize) }} as u32);"
            )
        else:
            lines.append(
                f"    unsafe {{ std::ptr::copy_nonoverlapping(host.add({host_offset}), "
                f"memory.host(guest + {guest_offset}), {field.size32}) }};"
            )
    lines.append("}")
    lines.append("")
    return lines


def emit_pnext_dispatch(registry: Registry) -> list[str]:
    """Emits OutputLink plus cycle-bounded pNext input and output chain translators."""
    by_stype: dict[int, StructSpec] = {}
    for spec in sorted(registry.structs.values(), key=lambda item: item.name):
        if spec.stype_value is not None and spec.has_pnext:
            by_stype.setdefault(spec.stype_value, spec)

    lines = [
        "pub struct OutputLink {",
        "    pub stype: u32,",
        "    pub guest: u32,",
        "    pub host: *const u8,",
        "}",
        "",
        "pub fn marshal_pnext_in(arena: &mut MarshalArena, guest: u32) -> *const u8 {",
        "    if guest == 0 || !guest_range_mapped(guest, 1, 8) || !arena.enter_pnext() {",
        "        return std::ptr::null();",
        "    }",
        "    let stype = mem().read_u32(guest);",
        "    let result = match stype {",
    ]
    for stype, spec in sorted(by_stype.items()):
        snake = rust_snake(spec.name)
        lines.append(
            f"        {stype} => if guest_range_mapped(guest, 1, {spec.size32}) {{ "
            f"marshal_{snake}_in(arena, guest) as *const u8 }} else {{ std::ptr::null() }},"
        )
    lines.extend(
        [
            "        _ => marshal_pnext_in(arena, mem().read_u32(guest + 4)),",
            "    };",
            "    arena.leave_pnext();",
            "    result",
            "}",
            "",
            "pub fn prepare_pnext_out("
            "arena: &mut MarshalArena, guest: u32, outputs: &mut Vec<OutputLink>) -> *mut u8 {",
            "    if guest == 0 || !guest_range_mapped(guest, 1, 8) || !arena.enter_pnext() {",
            "        return std::ptr::null_mut();",
            "    }",
            "    let stype = mem().read_u32(guest);",
            "    let host = match stype {",
        ]
    )
    for stype, spec in sorted(by_stype.items()):
        snake = rust_snake(spec.name)
        lines.append(
            f"        {stype} => if guest_range_mapped(guest, 1, {spec.size32}) {{ "
            f"let allocated = prepare_{snake}_out(arena, guest, outputs); "
            "outputs.push(OutputLink { stype, guest, host: allocated as *const u8 }); "
            "allocated } else { std::ptr::null_mut() },"
        )
    lines.extend(
        [
            "        _ => prepare_pnext_out(arena, mem().read_u32(guest + 4), outputs),",
            "    };",
            "    arena.leave_pnext();",
            "    host",
            "}",
            "",
            "pub fn write_pnext_outputs(outputs: &[OutputLink]) {",
            "    for link in outputs {",
            "        match link.stype {",
        ]
    )
    for stype, spec in sorted(by_stype.items()):
        snake = rust_snake(spec.name)
        lines.append(f"            {stype} => write_{snake}_from_host(link.host, link.guest),")
    lines.extend(["            _ => {}", "        }", "    }", "}", ""])
    return lines
