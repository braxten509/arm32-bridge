"""Vulkan XML registry parser, LP32/LP64 layout engine, and NDK Clang layout verifier.

Used by tools/gen_vulkan.py and tools/vulkan_emit.py to compute exact ARM32 and ARM64 struct sizes
and field offsets from Khronos vk.xml and verify every layout against both NDK Clang targets.

Uses only the Python standard library plus llvm-nm and clang from the local Android NDK.

Main parts, in order: shared Vulkan constants, schema dataclasses, Registry parser/layout engine,
and verify_layouts_with_clang().
"""

import re
import subprocess
import tempfile
from dataclasses import dataclass
from pathlib import Path
from xml.etree import ElementTree

DEFAULT_VK_XML = Path("/usr/share/vulkan/registry/vk.xml")
DEFAULT_NDK = Path.home() / "Android/Sdk/ndk/30.0.16248370/toolchains/llvm/prebuilt/linux-x86_64"
DEFAULT_OUTPUT = Path("src/android/system_calls/vulkan_generated.rs")

DISPATCHABLE_HANDLES = {
    "VkInstance",
    "VkPhysicalDevice",
    "VkDevice",
    "VkQueue",
    "VkCommandBuffer",
}

ALLOWED_FEATURES_AND_EXTENSIONS = {
    "VK_VERSION_1_0",
    "VK_VERSION_1_1",
    "VK_KHR_surface",
    "VK_KHR_android_surface",
    "VK_KHR_swapchain",
    "VK_ANDROID_external_memory_android_hardware_buffer",
    "VK_KHR_get_physical_device_properties2",
    "VK_KHR_get_memory_requirements2",
    "VK_KHR_bind_memory2",
    "VK_KHR_sampler_ycbcr_conversion",
    "VK_KHR_maintenance1",
    "VK_KHR_maintenance2",
    "VK_KHR_maintenance3",
    "VK_KHR_external_memory",
    "VK_KHR_external_semaphore",
    "VK_KHR_external_fence",
    "VK_KHR_dedicated_allocation",
    "VK_KHR_descriptor_update_template",
    "VK_KHR_device_group",
    "VK_KHR_device_group_creation",
    "VK_KHR_multiview",
    "VK_KHR_16bit_storage",
    "VK_KHR_variable_pointers",
    "VK_KHR_storage_buffer_storage_class",
    "VK_KHR_shader_draw_parameters",
    "VK_KHR_relaxed_block_layout",
}

# Hand-written in src/android/system_calls/vulkan/ (special.rs, special_memory.rs, special_data.rs).
SPECIAL_COMMANDS = {
    "vkGetInstanceProcAddr",
    "vkGetDeviceProcAddr",
    "vkCreateInstance",
    "vkDestroyInstance",
    "vkEnumeratePhysicalDevices",
    "vkEnumeratePhysicalDeviceGroups",
    "vkCreateDevice",
    "vkDestroyDevice",
    "vkGetDeviceQueue",
    "vkGetDeviceQueue2",
    "vkCreateCommandPool",
    "vkDestroyCommandPool",
    "vkAllocateCommandBuffers",
    "vkFreeCommandBuffers",
    "vkAllocateMemory",
    "vkFreeMemory",
    "vkMapMemory",
    "vkUnmapMemory",
    "vkFlushMappedMemoryRanges",
    "vkInvalidateMappedMemoryRanges",
    "vkCreateBuffer",
    "vkDestroyBuffer",
    "vkBindBufferMemory",
    "vkBindBufferMemory2",
    "vkCreateImage",
    "vkDestroyImage",
    "vkBindImageMemory",
    "vkBindImageMemory2",
    "vkQueueSubmit",
    "vkQueueBindSparse",
    "vkQueueWaitIdle",
    "vkDeviceWaitIdle",
    "vkWaitForFences",
    "vkGetFenceStatus",
    "vkQueuePresentKHR",
    "vkAcquireNextImageKHR",
    "vkAcquireNextImage2KHR",
    "vkGetPipelineCacheData",
    "vkGetQueryPoolResults",
    "vkCmdPushConstants",
    "vkCmdUpdateBuffer",
    "vkCreateDescriptorUpdateTemplate",
    "vkDestroyDescriptorUpdateTemplate",
    "vkUpdateDescriptorSetWithTemplate",
    "vkGetAndroidHardwareBufferPropertiesANDROID",
    "vkGetMemoryAndroidHardwareBufferANDROID",
    "vkCmdSetLineWidth",
    "vkCmdSetDepthBias",
    "vkCmdSetDepthBounds",
}

# Vulkan 1.1 core commands promoted from KHR extensions that may require KHR proc-addr fallback on Vulkan 1.0 hosts.
PROMOTED_KHR_COMMANDS = {
    "vkBindBufferMemory2",
    "vkBindImageMemory2",
    "vkCmdDispatchBase",
    "vkCmdSetDeviceMask",
    "vkCreateDescriptorUpdateTemplate",
    "vkCreateSamplerYcbcrConversion",
    "vkDestroyDescriptorUpdateTemplate",
    "vkDestroySamplerYcbcrConversion",
    "vkEnumeratePhysicalDeviceGroups",
    "vkGetBufferMemoryRequirements2",
    "vkGetDescriptorSetLayoutSupport",
    "vkGetDeviceGroupPeerMemoryFeatures",
    "vkGetImageMemoryRequirements2",
    "vkGetImageSparseMemoryRequirements2",
    "vkGetPhysicalDeviceExternalBufferProperties",
    "vkGetPhysicalDeviceExternalFenceProperties",
    "vkGetPhysicalDeviceExternalSemaphoreProperties",
    "vkGetPhysicalDeviceFeatures2",
    "vkGetPhysicalDeviceFormatProperties2",
    "vkGetPhysicalDeviceImageFormatProperties2",
    "vkGetPhysicalDeviceMemoryProperties2",
    "vkGetPhysicalDeviceProperties2",
    "vkGetPhysicalDeviceQueueFamilyProperties2",
    "vkGetPhysicalDeviceSparseImageFormatProperties2",
    "vkTrimCommandPool",
    "vkUpdateDescriptorSetWithTemplate",
}


@dataclass
class FieldSpec:
    """One member field of a Vulkan struct or union with both ARM32 and ARM64 layouts."""

    name: str
    base_type: str
    pointer_depth: int
    is_const: bool
    array_dimensions: list[int]
    length_expression: str | None
    alternate_length_expression: str | None
    optional: bool
    offset32: int = 0
    offset64: int = 0
    size32: int = 0
    size64: int = 0
    align32: int = 1
    align64: int = 1


@dataclass
class StructSpec:
    """One Vulkan struct or union reachable from Android API 28 commands or pNext chains."""

    name: str
    is_union: bool
    stype_value: int | None
    returned_only: bool
    fields: list[FieldSpec]
    size32: int = 0
    align32: int = 1
    size64: int = 0
    align64: int = 1
    has_pnext: bool = False
    is_identical_pod: bool = False


@dataclass
class ParameterSpec:
    """One parameter of a Vulkan C command prototype."""

    name: str
    base_type: str
    pointer_depth: int
    is_const: bool
    array_length: int | None
    length_expression: str | None
    optional: bool


@dataclass
class CommandSpec:
    """One Android API 28 libvulkan.so exported command."""

    name: str
    return_type: str
    parameters: list[ParameterSpec]


class Registry:
    """Parsed Vulkan XML types, constants, sType values, and API 28 commands."""

    def __init__(self, xml_path: Path, ndk_path: Path) -> None:
        self.root = ElementTree.parse(xml_path).getroot()
        self.api28_functions = self._read_api28_exports(ndk_path)
        self.constants = self._parse_constants()
        self.stypes = self._parse_stypes()
        self.types_by_name, self.type_aliases, self.categories = self._parse_types()
        self.commands = self._parse_commands()
        self.structs: dict[str, StructSpec] = {}
        self._build_needed_structs()

    def _read_api28_exports(self, ndk_path: Path) -> list[str]:
        target = ndk_path / "sysroot/usr/lib/arm-linux-androideabi/28/libvulkan.so"
        listing = subprocess.check_output(
            [str(ndk_path / "bin/llvm-nm"), "--defined-only", "-D", str(target)],
            text=True,
        )
        names = set()
        for line in listing.splitlines():
            parts = line.split()
            if len(parts) >= 3 and parts[1] in ("T", "W"):
                names.add(parts[2].split("@")[0])
        return sorted(names)

    def _parse_constants(self) -> dict[str, int]:
        values: dict[str, int] = {}
        for group in self.root.findall("enums"):
            for entry in group.findall("enum"):
                if "value" in entry.attrib:
                    try:
                        values[entry.attrib["name"]] = int(entry.attrib["value"], 0)
                    except ValueError:
                        pass
        for _ in range(3):
            for group in self.root.findall("enums"):
                for entry in group.findall("enum"):
                    alias = entry.attrib.get("alias")
                    if alias and alias in values:
                        values[entry.attrib["name"]] = values[alias]
        return values

    def _parse_stypes(self) -> dict[str, int]:
        stypes: dict[str, int] = {}
        for group in self.root.findall("enums[@name='VkStructureType']"):
            for entry in group.findall("enum"):
                if "value" in entry.attrib:
                    stypes[entry.attrib["name"]] = int(entry.attrib["value"], 0)

        def extension_value(number: int, offset: int, direction: str | None) -> int:
            raw = 1_000_000_000 + (number - 1) * 1000 + offset
            return -raw if direction == "-" else raw

        for feature in self.root.findall("feature"):
            for entry in feature.findall("require/enum[@extends='VkStructureType']"):
                if "value" in entry.attrib:
                    stypes[entry.attrib["name"]] = int(entry.attrib["value"], 0)
                elif "offset" in entry.attrib:
                    stypes[entry.attrib["name"]] = extension_value(
                        int(entry.attrib["extnumber"]),
                        int(entry.attrib["offset"]),
                        entry.attrib.get("dir"),
                    )
        for extension in self.root.findall("extensions/extension"):
            extension_number = int(extension.attrib["number"])
            for entry in extension.findall("require/enum[@extends='VkStructureType']"):
                if "value" in entry.attrib:
                    stypes[entry.attrib["name"]] = int(entry.attrib["value"], 0)
                elif "offset" in entry.attrib:
                    number = int(entry.attrib.get("extnumber", extension_number))
                    stypes[entry.attrib["name"]] = extension_value(
                        number,
                        int(entry.attrib["offset"]),
                        entry.attrib.get("dir"),
                    )
        for _ in range(3):
            for entry in self.root.findall(".//enum[@extends='VkStructureType']"):
                alias = entry.attrib.get("alias")
                if alias and alias in stypes:
                    stypes[entry.attrib["name"]] = stypes[alias]
        return stypes

    def _parse_types(self) -> tuple[dict[str, ElementTree.Element], dict[str, str], dict[str, str]]:
        by_name: dict[str, ElementTree.Element] = {}
        aliases: dict[str, str] = {}
        categories: dict[str, str] = {}
        for node in self.root.findall("types/type"):
            if node.attrib.get("api") == "vulkansc":
                continue
            name_node = node.find("name")
            name = node.attrib.get("name") or (name_node.text if name_node is not None else None)
            if not name:
                continue
            if "alias" in node.attrib:
                aliases[name] = node.attrib["alias"]
            else:
                by_name[name] = node
                categories[name] = node.attrib.get("category", "")
        return by_name, aliases, categories

    def resolve_type(self, name: str) -> str:
        """Follows Vulkan typedef aliases until reaching the canonical type name."""
        while name in self.type_aliases:
            name = self.type_aliases[name]
        return name

    def _parse_commands(self) -> dict[str, CommandSpec]:
        raw_definitions: dict[str, ElementTree.Element] = {}
        raw_aliases: dict[str, str] = {}
        for command in self.root.findall("commands/command"):
            if command.attrib.get("api") == "vulkansc":
                continue
            if "alias" in command.attrib:
                raw_aliases[command.attrib["name"]] = command.attrib["alias"]
            else:
                prototype = command.find("proto")
                if prototype is not None:
                    raw_definitions[prototype.find("name").text] = command
        parsed: dict[str, CommandSpec] = {}
        for name in self.api28_functions:
            target = name
            while target in raw_aliases:
                target = raw_aliases[target]
            node = raw_definitions[target]
            return_type = self.resolve_type(node.find("proto/type").text)
            parameters: list[ParameterSpec] = []
            for item in node.findall("param"):
                if item.attrib.get("api") == "vulkansc":
                    continue
                parameters.append(self._parse_parameter(item))
            parsed[name] = CommandSpec(name=name, return_type=return_type, parameters=parameters)
        return parsed

    def _clean_declaration(self, node: ElementTree.Element) -> str:
        parts: list[str] = []
        if node.text:
            parts.append(node.text)
        for child in node:
            if child.tag != "comment" and child.text:
                parts.append(child.text)
            if child.tail:
                parts.append(child.tail)
        return " ".join("".join(parts).split())

    def _parse_parameter(self, node: ElementTree.Element) -> ParameterSpec:
        base_type = self.resolve_type(node.find("type").text)
        parameter_name = node.find("name").text
        declaration = self._clean_declaration(node)
        pointer_depth = declaration.count("*")
        is_const = "const " in declaration or declaration.startswith("const")
        array_length = None
        bracket = re.search(r"\[(\d+)\]", declaration)
        if bracket:
            array_length = int(bracket.group(1))
        return ParameterSpec(
            name=parameter_name,
            base_type=base_type,
            pointer_depth=pointer_depth,
            is_const=is_const,
            array_length=array_length,
            length_expression=node.attrib.get("len"),
            optional="true" in (node.attrib.get("optional") or ""),
        )

    def _parse_field(self, node: ElementTree.Element) -> FieldSpec:
        base_type = self.resolve_type(node.find("type").text)
        field_name = node.find("name").text
        declaration = self._clean_declaration(node)
        pointer_depth = declaration.count("*")
        is_const = "const " in declaration or declaration.startswith("const")
        dimensions: list[int] = []
        for match in re.finditer(r"\[([^\]]+)\]", declaration):
            token = match.group(1).strip()
            dimensions.append(self.constants[token] if token in self.constants else int(token, 0))
        return FieldSpec(
            name=field_name,
            base_type=base_type,
            pointer_depth=pointer_depth,
            is_const=is_const,
            array_dimensions=dimensions,
            length_expression=node.attrib.get("len"),
            alternate_length_expression=node.attrib.get("altlen"),
            optional="true" in (node.attrib.get("optional") or ""),
        )

    def _build_needed_structs(self) -> None:
        queue: list[str] = []
        for command in self.commands.values():
            for parameter in command.parameters:
                queue.append(parameter.base_type)
        for feature in self.root.findall("feature"):
            if feature.attrib.get("name") in ALLOWED_FEATURES_AND_EXTENSIONS:
                for entry in feature.findall("require/type"):
                    queue.append(self.resolve_type(entry.attrib["name"]))
        for extension in self.root.findall("extensions/extension"):
            if extension.attrib.get("name") in ALLOWED_FEATURES_AND_EXTENSIONS:
                for entry in extension.findall("require/type"):
                    queue.append(self.resolve_type(entry.attrib["name"]))
        visited: set[str] = set()
        while queue:
            name = queue.pop()
            if name in visited or name not in self.types_by_name:
                continue
            category = self.categories.get(name, "")
            if category not in ("struct", "union"):
                continue
            node = self.types_by_name[name]
            fields: list[FieldSpec] = []
            stype_value = None
            has_pnext = False
            skip = False
            for member in node.findall("member"):
                if member.attrib.get("api") == "vulkansc":
                    continue
                if ":" in self._clean_declaration(member):
                    skip = True
                    break
                field = self._parse_field(member)
                if field.name == "sType" and "values" in member.attrib:
                    stype_name = member.attrib["values"].split(",")[0]
                    stype_value = self.stypes.get(stype_name)
                if field.name == "pNext":
                    has_pnext = True
                fields.append(field)
                queue.append(field.base_type)
            if skip:
                continue
            visited.add(name)
            self.structs[name] = StructSpec(
                name=name,
                is_union=(category == "union"),
                stype_value=stype_value,
                returned_only=(node.attrib.get("returnedonly") == "true"),
                fields=fields,
                has_pnext=has_pnext,
            )
        for name in list(self.structs):
            self._compute_layout(name)

    def scalar_layout(self, base_type: str, pointer_depth: int, arch64: bool) -> tuple[int, int]:
        """Returns (size, alignment) for one scalar, pointer, handle, or bitmask type."""
        if pointer_depth > 0:
            return (8, 8) if arch64 else (4, 4)
        if base_type in ("char", "int8_t", "uint8_t"):
            return (1, 1)
        if base_type in ("int16_t", "uint16_t"):
            return (2, 2)
        if base_type in ("int32_t", "uint32_t", "int", "float", "VkBool32", "VkSampleMask"):
            return (4, 4)
        if base_type in ("int64_t", "uint64_t", "double", "VkDeviceSize", "VkDeviceAddress", "VkFlags64"):
            return (8, 8)
        if base_type == "size_t" or base_type in DISPATCHABLE_HANDLES or base_type.startswith("PFN_"):
            return (8, 8) if arch64 else (4, 4)
        category = self.categories.get(base_type, "")
        if category == "handle":
            return (8, 8)
        if category == "bitmask":
            node = self.types_by_name.get(base_type)
            raw_type = node.find("type").text if node is not None and node.find("type") is not None else "VkFlags"
            return (8, 8) if raw_type == "VkFlags64" else (4, 4)
        if category == "basetype":
            node = self.types_by_name.get(base_type)
            raw = node.find("type").text if node is not None and node.find("type") is not None else "uint32_t"
            return self.scalar_layout(self.resolve_type(raw), 0, arch64)
        return (4, 4)

    def _compute_layout(self, name: str) -> StructSpec:
        spec = self.structs[name]
        if spec.size64 > 0:
            return spec
        for arch64 in (False, True):
            offset = 0
            max_align = 1
            max_size = 0
            for field in spec.fields:
                if field.pointer_depth == 0 and field.base_type in self.structs:
                    nested = self._compute_layout(field.base_type)
                    item_size = nested.size64 if arch64 else nested.size32
                    item_align = nested.align64 if arch64 else nested.align32
                else:
                    item_size, item_align = self.scalar_layout(field.base_type, field.pointer_depth, arch64)
                count = 1
                for dimension in field.array_dimensions:
                    count *= dimension
                total_size = item_size * count
                max_align = max(max_align, item_align)
                if spec.is_union:
                    field_offset = 0
                    max_size = max(max_size, total_size)
                else:
                    offset = (offset + item_align - 1) & ~(item_align - 1)
                    field_offset = offset
                    offset += total_size
                if arch64:
                    field.offset64, field.size64, field.align64 = field_offset, total_size, item_align
                else:
                    field.offset32, field.size32, field.align32 = field_offset, total_size, item_align
            final_raw = max_size if spec.is_union else offset
            final_size = (final_raw + max_align - 1) & ~(max_align - 1)
            if arch64:
                spec.size64, spec.align64 = final_size, max_align
            else:
                spec.size32, spec.align32 = final_size, max_align
        spec.is_identical_pod = self._check_identical_pod(spec)
        return spec

    def _check_identical_pod(self, spec: StructSpec) -> bool:
        if spec.size32 != spec.size64 or spec.align32 != spec.align64:
            return False
        for field in spec.fields:
            if field.offset32 != field.offset64 or field.size32 != field.size64:
                return False
            if field.pointer_depth > 0 or field.base_type in DISPATCHABLE_HANDLES or field.base_type == "size_t":
                return False
            if field.base_type.startswith("PFN_"):
                return False
            if field.base_type in self.structs and not self.structs[field.base_type].is_identical_pod:
                return False
        return True


def verify_layouts_with_clang(registry: Registry, ndk_path: Path) -> None:
    """Compiles _Static_assert checks for every struct and field on ARM32 and ARM64 NDK Clang."""
    lines = [
        "#define VK_USE_PLATFORM_ANDROID_KHR 1",
        "#include <stddef.h>",
        "#include <vulkan/vulkan.h>",
        "",
    ]
    for arch64, compiler in (
        (False, ndk_path / "bin/armv7a-linux-androideabi28-clang"),
        (True, ndk_path / "bin/aarch64-linux-android28-clang"),
    ):
        body = list(lines)
        for name, spec in sorted(registry.structs.items()):
            expected_size = spec.size64 if arch64 else spec.size32
            body.append(f'_Static_assert(sizeof({name}) == {expected_size}, "size mismatch for {name}");')
            for field in spec.fields:
                expected_offset = field.offset64 if arch64 else field.offset32
                body.append(
                    f"_Static_assert(offsetof({name}, {field.name}) == {expected_offset}, "
                    f'"offset mismatch for {name}.{field.name}");'
                )
        with tempfile.NamedTemporaryFile("w", suffix=".c", delete=False) as temporary_file:
            temporary_file.write("\n".join(body) + "\n")
            temporary_path = Path(temporary_file.name)
        try:
            subprocess.run([str(compiler), "-fsyntax-only", "-std=c11", str(temporary_path)], check=True)
        finally:
            temporary_path.unlink(missing_ok=True)


def rust_snake(name: str) -> str:
    """Converts a Vulkan CamelCase identifier into Rust snake_case."""
    step_one = re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", name)
    return re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1_\2", step_one).lower()
