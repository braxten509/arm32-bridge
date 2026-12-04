#!/usr/bin/env python3
"""Makes a new copy of an iPhone Unreal Engine 3 game with the textures of an Android build written into it.

iPhone builds keep their textures as PVRTC (often 2 bits per pixel, blurry). Some Android builds of the same game
keep the same textures as ASTC, which looks much cleaner at the same size.

For every texture both builds have (same package file, same object path, same size, every picture level fitting),
the Android levels are written over the iPhone levels in place, padded with zeros. Compositing sources are left
out (the engine reads those itself), so no file changes size and nothing else in the game moves.

The game still says PVRTC. GameBridgeTextures.txt in the new copy lists the merged levels so Game Bridge's iPhone
layer sends them to the graphics chip as ASTC (ios/src/fw/gl.rs). Everything that doesn't match stays as it was.

Run by hand on a game's files; nothing else uses it. It uses only the Python standard library. Main parts, in
order: the package reader (`Reader`, `Package`), the size helpers, the merge planner (`plan_package`,
`plan_texture`), then `main()`, which copies the game, writes the merged levels and the list file.

usage: merge-unreal-textures.py IPHONE.app ANDROID.apk OUT.app [--name NAME] [--id BUNDLE_ID]
Run with python3 -I. The two inputs are only read.
"""

import argparse
import os
import plistlib
import shutil
import struct
import sys
import zipfile

TEXTURE_CLASSES = {"Texture2D", "LightMapTexture2D", "ShadowMapTexture2D", "TerrainWeightMapTexture"}
# Only plain pictures are merged: a lightmap's brightness comes with scale
# numbers stored in the level, which belong to the iPhone build's own lightmaps.
MERGED_CLASSES = {"Texture2D"}
LIST_NAME = "GameBridgeTextures.txt"
ASTC_ENUMS = {
    (4, 4),
    (5, 4),
    (5, 5),
    (6, 5),
    (6, 6),
    (8, 5),
    (8, 6),
    (8, 8),
    (10, 5),
    (10, 6),
    (10, 8),
    (10, 10),
    (12, 10),
    (12, 12),
}
FNV_OFFSET = 0xCBF29CE484222325
FNV_PRIME = 0x100000001B3
KEY_BYTES = 4096


class BadPackageError(Exception):
    """This package (or texture) isn't the layout this reader knows; it's left alone."""


class Reader:
    """Reads numbers and text from package bytes, one after another."""

    def __init__(self, data, at=0):
        self.data, self.at = data, at

    def take(self, fmt):
        size = struct.calcsize(fmt)
        if self.at < 0 or self.at + size > len(self.data):
            raise BadPackageError("read past the end")
        value = struct.unpack_from(fmt, self.data, self.at)
        self.at += size
        return value if len(value) > 1 else value[0]

    def count(self, limit=1 << 24):
        length = self.take("<i")
        if not 0 <= length <= limit:
            raise BadPackageError(f"bad count {length}")
        return length

    def text(self):
        length = self.take("<i")
        if length == 0:
            return ""
        if length > 0:
            raw = self.data[self.at : self.at + length]
            if len(raw) != length:
                raise BadPackageError("text past the end")
            self.at += length
            return raw[:-1].decode("latin1")
        raw = self.data[self.at : self.at - 2 * length]
        if len(raw) != -2 * length:
            raise BadPackageError("text past the end")
        self.at += -2 * length
        return raw[:-2].decode("utf-16le")


class Package:
    """An uncompressed UE3 package: names, imports, exports."""

    def __init__(self, data):
        reader = Reader(data)
        if reader.take("<I") != 0x9E2A83C1:
            raise BadPackageError("not a package")
        self.version, self.licensee = reader.take("<HH")
        reader.take("<i")
        reader.text()
        reader.take("<I")
        names_count, names_at, exports_count, exports_at, imports_count, imports_at, _ = reader.take("<7i")
        reader.take("<4i")
        reader.at += 16
        generations = reader.count(1 << 16)
        reader.at += 12 * generations
        reader.take("<2i")
        if reader.take("<I") != 0 or reader.take("<i") != 0:
            raise BadPackageError("compressed package")
        self.data = data
        self.names = []
        reader.at = names_at
        for _ in range(names_count):
            self.names.append(reader.text())
            reader.take("<Q")
        self.imports = []
        reader.at = imports_at
        for _ in range(imports_count):
            reader.take("<4i")
            outer, name, number = reader.take("<3i")
            self.imports.append((outer, self.name(name), number))
        self.exports = []
        reader.at = exports_at
        for _ in range(exports_count):
            klass, _, outer, name, number, _ = reader.take("<6i")
            reader.take("<Q")
            size, offset = reader.take("<2i")
            reader.take("<I")
            net_objects = reader.count(1 << 20)
            reader.at += 4 * net_objects
            reader.at += 16
            reader.take("<I")
            if size < 0 or offset < 0 or offset + size > len(data):
                raise BadPackageError("export outside the file")
            self.exports.append(
                {
                    "klass": klass,
                    "outer": outer,
                    "name": self.name(name),
                    "number": number,
                    "size": size,
                    "offset": offset,
                }
            )

    def name(self, index):
        if not 0 <= index < len(self.names):
            raise BadPackageError("bad name index")
        return self.names[index]

    def object_name(self, index):
        if index > 0:
            export = self.exports[index - 1]
            return export["name"], export["number"], export["outer"]
        outer, name, number = self.imports[-index - 1]
        return name, number, outer

    def path(self, index):
        """Object path with Unreal's name numbers (Name_<n-1> when n > 0)."""
        parts, seen = [], 0
        while index:
            name, number, index = self.object_name(index)
            parts.append(name + (f"_{number - 1}" if number > 0 else ""))
            seen += 1
            if seen > 64:
                raise BadPackageError("outer loop")
        return ".".join(reversed(parts))

    def class_name(self, export):
        klass = export["klass"]
        return self.object_name(klass)[0] if klass else "Class"

    def textures(self, classes=TEXTURE_CLASSES):
        """(path, properties, levels) per texture; a level is (width, height, data at, data size)."""
        for i, export in enumerate(self.exports):
            if self.class_name(export) not in classes:
                continue
            try:
                yield self.path(i + 1), *self.texture(export)
            except BadPackageError:
                continue

    def cube_faces(self):
        """Object paths of the textures that cube maps use as faces."""
        faces = set()
        for export in self.exports:
            if self.class_name(export) != "TextureCube":
                continue
            try:
                properties, _ = self.texture(export, levels=False)
            except BadPackageError:
                continue
            for index in properties.get("objects", []):
                if index:
                    faces.add(self.path(index))
        return faces

    def texture(self, export, levels=True):
        reader = Reader(self.data, export["offset"])
        end = export["offset"] + export["size"]
        reader.take("<i")
        properties = {}
        while True:
            name = self.name(reader.take("<i"))
            reader.take("<i")
            if name == "None":
                break
            kind = self.name(reader.take("<i"))
            reader.take("<i")
            size = reader.take("<i")
            reader.take("<i")
            if kind in ("StructProperty", "ByteProperty"):
                self.name(reader.take("<i"))
                reader.take("<i")
            if kind == "BoolProperty":
                properties[name] = reader.take("<B")
                continue
            if size < 0 or reader.at + size > end:
                raise BadPackageError("property past the object")
            if kind == "IntProperty" and size == 4:
                properties[name] = struct.unpack_from("<i", self.data, reader.at)[0]
            elif kind == "ObjectProperty" and size == 4:
                properties.setdefault("objects", []).append(struct.unpack_from("<i", self.data, reader.at)[0])
            elif kind == "ByteProperty" and size == 8:
                properties[name] = self.name(struct.unpack_from("<i", self.data, reader.at)[0])
            reader.at += size
        if not levels:
            return properties, []
        self.bulk(reader, end)  # source art
        levels = []
        for _ in range(reader.count(32)):
            flags, at, size = self.bulk(reader, end)
            width, height = reader.take("<2i")
            if flags != 0 or size <= 0 or width <= 0 or height <= 0:
                raise BadPackageError("level stored elsewhere or compressed")
            levels.append((width, height, at, size))
        if reader.at > end:
            raise BadPackageError("texture past the object")
        return properties, levels

    def bulk(self, reader, end):
        flags, _, size, _ = reader.take("<Ii2i")
        at = reader.at
        if not flags & 1 and size > 0:
            reader.at += size
        if reader.at > end:
            raise BadPackageError("picture data past the object")
        return flags, at, size


def astc_block(format_name):
    """(w, h) from PF_ASTC_<w>x<h>; None for other formats."""
    if not format_name or not format_name.startswith("PF_ASTC_"):
        return None
    try:
        w, h = (int(part) for part in format_name[len("PF_ASTC_") :].split("x"))
    except ValueError:
        return None
    return (w, h) if (w, h) in ASTC_ENUMS else None


def astc_size(width, height, block):
    return -(-width // block[0]) * -(-height // block[1]) * 16


def key(data):
    """FNV-1a 64 of the first 4096 bytes, as gl.rs computes it."""
    hashed = FNV_OFFSET
    for byte in data[:KEY_BYTES]:
        hashed = ((hashed ^ byte) * FNV_PRIME) & 0xFFFFFFFFFFFFFFFF
    return hashed


def pvrtc_size(width, height, two_bits):
    return max(width, 16 if two_bits else 8) * max(height, 8) * (2 if two_bits else 4) // 8


def plan_package(ios, android):
    """What merging `android` into `ios` would write: (textures, kept level keys, skipped).

    A texture is a list of (at, size, slot bytes, list entry) for all its levels.
    """
    iphone_package, android_package = Package(ios), Package(android)
    if (iphone_package.version, iphone_package.licensee) != (android_package.version, android_package.licensee):
        raise BadPackageError("different package versions")
    theirs = {}
    for path, properties, levels in android_package.textures():
        theirs.setdefault(path, []).append((properties, levels))
    faces = iphone_package.cube_faces() | android_package.cube_faces()
    textures, kept, skipped = [], set(), 0
    for path, properties, levels in iphone_package.textures(MERGED_CLASSES):
        writes = plan_texture(path, properties, levels, theirs.get(path, []), faces, android)
        if writes:
            textures.append(writes)
            continue
        skipped += 1
        for width, height, at, size in levels:
            kept.add((width, height, size, key(ios[at : at + size])))
    return textures, kept, skipped


def plan_texture(path, properties, levels, partners, faces, android):
    # The engine reads compositing sources itself (to build one picture out of
    # several, e.g. a character's gear) and only knows their PVRTC; cube maps
    # need all six faces alike.
    if len(partners) != 1 or properties.get("bIsCompositingSource") or path in faces or not levels:
        return None
    # iPhone chips only take PVRTC: its levels must be PVRTC-sized (2 or 4 bits a pixel).
    width, height, _, size = levels[0]
    pvrtc_sizes = (pvrtc_size(width, height, True), pvrtc_size(width, height, False))
    if properties.get("Format") not in ("PF_DXT1", "PF_DXT3", "PF_DXT5") or size not in pvrtc_sizes:
        return None
    android_properties, android_levels = partners[0]
    block = astc_block(android_properties.get("Format"))
    same_size = (properties.get("SizeX"), properties.get("SizeY")) == (
        android_properties.get("SizeX"),
        android_properties.get("SizeY"),
    )
    if not block or not same_size or len(android_levels) < len(levels):
        return None
    writes = []
    for index, (width, height, at, size) in enumerate(levels):
        if (width, height) != (max(1, levels[0][0] >> index), max(1, levels[0][1] >> index)):
            return None
        android_width, android_height, android_at, android_size = android_levels[index]
        # Some builds write 4x4 for levels smaller than that.
        if (android_width, android_height) not in ((width, height), (max(width, 4), max(height, 4))):
            return None
        needed = astc_size(width, height, block)
        if android_size != needed or needed > size:
            return None
        slot = android[android_at : android_at + android_size] + bytes(size - android_size)
        writes.append((at, size, slot, (width, height, size, key(slot), block)))
    return writes


def android_packages(apk):
    """Package file name -> zip entry name, for stored packages under assets/<game>/Cooked*/."""
    found = {}
    with zipfile.ZipFile(apk) as archive:
        for info in archive.infolist():
            parts = info.filename.split("/")
            if len(parts) == 4 and parts[0] == "assets" and parts[2].startswith("Cooked") and parts[3].endswith(".xxx"):
                found[parts[3]] = info.filename
    return found


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("ios_app")
    parser.add_argument("android_apk")
    parser.add_argument("out_app")
    parser.add_argument("--name", help="name shown in Game Bridge (CFBundleDisplayName)")
    parser.add_argument("--id", help="bundle id of the new copy (keeps its app and name apart from the original)")
    args = parser.parse_args()
    cooked = os.path.join(args.ios_app, "CookedIPhone")
    if not os.path.isdir(cooked):
        sys.exit("no CookedIPhone folder: not an iPhone Unreal Engine 3 game")
    if os.path.exists(args.out_app):
        sys.exit(f"{args.out_app} already exists")
    theirs = android_packages(args.android_apk)
    ours = sorted(name for name in os.listdir(cooked) if name.endswith(".xxx"))
    shared = [name for name in ours if name in theirs]
    print(f"{len(ours)} iPhone packages, {len(theirs)} Android packages, {len(shared)} in both")
    if len(shared) < 0.8 * len(ours):
        sys.exit("fewer than 80% of the packages are in both: not the same game")
    shutil.copytree(args.ios_app, args.out_app + ".partial")
    out = args.out_app + ".partial"
    plans, kept, skipped = {}, set(), 0
    with zipfile.ZipFile(args.android_apk) as archive:
        for package_name in shared:
            with open(os.path.join(out, "CookedIPhone", package_name), "rb") as package_file:
                data = package_file.read()
            try:
                textures, kept_here, skipped_here = plan_package(data, archive.read(theirs[package_name]))
            except BadPackageError as problem:
                print(f"  {package_name} left as it is: {problem}")
                continue
            plans[package_name] = textures
            kept |= kept_here
            skipped += skipped_here
    # A merged level must not be mistaken for a kept one (or for another merged
    # level with a different block): such textures stay as they are.
    blocks = {}
    for textures in plans.values():
        for writes in textures:
            for *_, entry in writes:
                blocks.setdefault(entry[:4], set()).add(entry[4])
    clash = {level_key for level_key, level_blocks in blocks.items() if len(level_blocks) > 1 or level_key in kept}
    merged, entries = 0, []
    for package_name, textures in plans.items():
        good = [writes for writes in textures if not any(entry[:4] in clash for *_, entry in writes)]
        skipped += len(textures) - len(good)
        if not good:
            continue
        path = os.path.join(out, "CookedIPhone", package_name)
        with open(path, "r+b") as file:
            for writes in good:
                for at, _, slot, entry in writes:
                    file.seek(at)
                    file.write(slot)
                    entries.append(entry)
        merged += len(good)
    entries = sorted(set(entries))
    with open(os.path.join(out, LIST_NAME), "w") as file:
        file.write(
            "# Picture levels merged from an Android build: width height bytes "
            "key(FNV-1a 64 of the first 4096 bytes) astc-block-w astc-block-h\n"
        )
        for width, height, size, level_key, block in entries:
            file.write(f"{width} {height} {size} {level_key:016x} {block[0]} {block[1]}\n")
    info_path = os.path.join(out, "Info.plist")
    with open(info_path, "rb") as file:
        info = plistlib.load(file)
    with open(info_path, "rb") as file:
        binary = file.read(8) == b"bplist00"
    if args.name:
        info["CFBundleDisplayName"] = args.name
    if args.id:
        info["CFBundleIdentifier"] = args.id
    with open(info_path, "wb") as file:
        plistlib.dump(info, file, fmt=plistlib.FMT_BINARY if binary else plistlib.FMT_XML)
    os.rename(out, args.out_app)
    print(f"{merged} textures merged ({len(entries)} picture levels listed), {skipped} kept as they were")


if __name__ == "__main__":
    main()
