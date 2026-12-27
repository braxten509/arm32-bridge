"""Writes ICU's data without parts Foundation's formats never read (converters, sorting, transliteration).

Keeps sentence break rules and locale break bundles under `brkitr/` so Foundation's beginning-of-sentence
capitalization can open a sentence break iterator, while dropping dictionaries, LSTM models, and other rules.

Used by: build.sh, as `icu_data.py SOURCE_FOLDER OUTPUT`. Uses: the data file that swift-foundation-icu carries as text.
Main parts, in order: filtering break items, reading the data, filtering entries, writing the shorter file.
"""

import re
import struct
import sys

LEFT_OUT = ("coll/", "translit/")


def keep_break_item(inner: str) -> bool:
    """Whether an entry under `brkitr/` is needed to open ICU's sentence break iterator."""
    entry = inner.removeprefix("brkitr/")
    if "/" in entry:
        return False
    if entry == "sent.brk" or (entry.startswith("sent_") and entry.endswith(".brk")):
        return True
    return entry.endswith(".res") and entry[0].islower() and "model" not in entry


source, output = sys.argv[1:]
data = bytearray()
for part in range(4):
    with open(f"{source}/icu_packaged_main_data.{part}.inc.h", "rb") as text:
        data += bytes(int(number, 16) for number in re.findall(rb"0x([0-9a-fA-F]{1,2})\b", text.read()))
(header,) = struct.unpack_from("<H", data, 0)
(count,) = struct.unpack_from("<I", data, header)
places = [struct.unpack_from("<II", data, header + 4 + 8 * number) for number in range(count)]
ends = [place for _, place in places[1:]] + [len(data) - header]
kept = []
# By number: the Python that comes with Xcode doesn't know zip's `strict` yet.
for number, (name_place, place) in enumerate(places):
    end = ends[number]
    name = bytes(data[header + name_place : data.index(0, header + name_place)])
    inner = name.decode().split("/", 1)[1]
    if inner.startswith(LEFT_OUT) or inner.endswith(".cnv"):
        continue
    if inner.startswith("brkitr/") and not keep_break_item(inner):
        continue
    kept.append((name, data[header + place : header + end]))
names_place = 4 + 8 * len(kept)
position = names_place + sum(len(name) + 1 for name, _ in kept)
position += -position % 16
table, names, items = bytearray(struct.pack("<I", len(kept))), bytearray(), bytearray()
start = position
for name, item in kept:
    item += bytes(-len(item) % 16)
    table += struct.pack("<II", names_place + len(names), start + len(items))
    names += name + b"\0"
    items += item
body = table + names
body += bytes(start - len(body)) + items
with open(output, "wb") as file:
    file.write(data[:header] + body)
print(f"{len(kept)} of {count} items, {len(data)} to {header + len(body)} bytes")
