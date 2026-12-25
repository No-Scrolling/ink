"""Writes crates/ink-core/src/unicode.bin, and unicode-android.bin for Android, whose ICU has the line
break and bidirectional classes, from the data inside the Unicode crates of Cargo.lock.

Run it with `uv run python scripts/update_unicode_table.py` after updating one of them;
test/unit/core-unicode.rs compares the results with the crates.
"""

import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CRATES = ["unicode-segmentation", "unicode-bidi", "unicode-linebreak", "unicode-properties"]
# The orders that crates/ink-core/src/unicode.rs reads these classes in.
GRAPHEME = ["Any", "CR", "Control", "Extend", "Extended_Pictographic", "InCB_Consonant", "L", "LF",
            "LV", "LVT", "Prepend", "Regional_Indicator", "SpacingMark", "T", "V", "ZWJ"]
BIDI = ["L", "R", "AL", "EN", "ES", "ET", "AN", "CS", "NSM", "BN", "B", "S", "WS", "ON", "LRE", "LRO",
        "RLE", "RLO", "PDF", "LRI", "RLI", "FSI", "PDI"]
CODE_POINTS = 0x110000


def sources():
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version=1", "--locked"], cwd=ROOT))
    found = {p["name"]: Path(p["manifest_path"]).parent / "src"
             for p in metadata["packages"] if p["name"] in CRATES}
    return [found[name] for name in CRATES]


def character(literal):
    if escape := re.fullmatch(r"\\u\{([0-9a-f]+)\}", literal):
        return int(escape[1], 16)
    return ord({"\\n": "\n", "\\r": "\r", "\\t": "\t", "\\'": "'", "\\\\": "\\"}.get(literal, literal))


def array(source, start):
    begin = source.index("= ", source.index(start)) + 2
    return source[begin:source.index("];", begin)]


def ranges(source, start):
    """The `('a', 'b', Class)` or `('a', 'b')` entries of a table."""
    literal = r"'(\\u\{[0-9a-f]+\}|\\.|[^'\\])'"
    entry = rf"\(\s*{literal},\s*{literal}(?:,\s*(?:\w+::)?(\w+))?\s*\)"
    found = re.findall(entry, array(source, start))
    assert found, start
    return [(character(low), character(high), name) for low, high, name in found]


def spread(entries, default, value):
    values = [default] * CODE_POINTS
    for low, high, name in entries:
        values[low:high + 1] = [value(name)] * (high - low + 1)
    return values


def line_breaks(source):
    """The classes of `unicode_linebreak::break_property` and its table of pairs."""
    def numbers(name):
        return [word.strip() for word in array(source, f"static {name}:").strip("[ \n").split(",") if word.strip()]

    names = re.findall(r"^    (\w+),$", (source_root / "shared.rs").read_text(), re.M)
    aliases = dict((alias, name) for name, alias in re.findall(
        r"(\w+) as (\w+)", (source_root / "shared.rs").read_text()))
    index = [int(word) for word in numbers("BREAK_PROP_TRIE_INDEX")]
    data = [names.index(aliases[word]) for word in numbers("BREAK_PROP_TRIE_DATA")]
    high = int(re.search(r"BREAK_PROP_TRIE_HIGH_START: u32 = (\w+)", source)[1], 0)

    def lookup(code):
        if code < 0x10000:
            return data[index[code >> 6] + (code & 63)]
        if code >= high:
            return names.index("Unknown")
        second = index[(code >> 14) + 1024 - 4] + ((code >> 9) & 31)
        return data[index[index[second] + ((code >> 4) & 31)] + (code & 15)]

    pairs = [int(word) for word in re.findall(r"\d+", array(source, "static PAIR_TABLE:"))]
    assert len(pairs) == 53 * 44
    return [lookup(code) for code in range(CODE_POINTS)], bytes(pairs)


def varint(value):
    encoded = bytearray()
    while value > 127:
        encoded.append(value & 127 | 128)
        value >>= 7
    encoded.append(value)
    return encoded


segmentation, bidi, source_root, properties = sources()
segmentation = (segmentation / "tables.rs").read_text()
grapheme = spread(ranges(segmentation, "const grapheme_cat_table"), 0, lambda name: GRAPHEME.index(name[3:]))
# Indic_Conjunct_Break: the consonants are a grapheme class; linkers and extends are marked here.
extend = spread(ranges(segmentation, "const InCB_Extend_table"), 0, lambda _: 0x20)
linkers = segmentation[segmentation.index("fn is_incb_linker"):]
for literal in re.findall(r"'\\u\{([0-9A-Fa-f]+)\}'", linkers[:linkers.index("}\n\n")]):
    extend[int(literal, 16)] = 0x10
direction = spread(ranges((bidi / "char_data/tables.rs").read_text(), "const bidi_class_table"), 0, BIDI.index)
emoji = spread(ranges((properties / "tables.rs").read_text(), "const EMOJI_STATUS"), 0, lambda name:
               0 if name in ("NonEmoji", "NonEmojiButEmojiComponent")
               else 3 if name.startswith("EmojiPresentation") else 1)
breaks, pairs = line_breaks((source_root / "tables.rs").read_text())



def write(name, head, keys):
    """The head, then the distinct keys, then which of them each run of code points has."""
    classes, runs = {}, []
    for code, key in enumerate(keys):
        identifier = classes.setdefault(key, len(classes))
        if not runs or runs[-1][1] != identifier:
            runs.append((code, identifier))
    assert len(classes) <= 256

    starts = [start for start, _ in runs] + [CODE_POINTS]
    table = bytearray(head)
    table.append(len(classes) - 1)
    table.extend(value for key in classes for value in key)
    table.extend(len(runs).to_bytes(2, "little"))
    for start, end in zip(starts, starts[1:]):
        table.extend(varint(end - start))
    table.extend(identifier for _, identifier in runs)
    (ROOT / "crates/ink-core/src" / name).write_bytes(table)
    print(f"{name}: {len(classes)} classes, {len(runs)} runs, {len(table)} bytes")


graphemes = [grapheme[code] | extend[code] for code in range(CODE_POINTS)]
write("unicode.bin", pairs, zip(graphemes, emoji, breaks, direction))
# Android keeps the line break classes of Latin-1, so that such text needs no call to ICU.
write("unicode-android.bin", pairs + bytes(breaks[:256]), zip(graphemes, emoji))
