#!/usr/bin/env python3
"""Writes the Unicode tables cloakiq-core uses to read text the way
JavaScript does.

    python3 scripts/gen-unicode-table.py

The tables go to rust/crates/cloakiq-core/src/unicode_data.rs. They come
from the `unicodedata` module of the Python that runs this script; the
version of Unicode it was written for is named at the top of the file.
Nothing else in the repository needs Python: the file is checked in, and
the Rust tests read it.

Four tables are written:

  NFKC_DECOMPOSE  every character with a compatibility or canonical
                  decomposition, with the whole decomposition (as NFKD
                  gives it). Hangul syllables are left out: they are
                  computed, not looked up.
  COMBINING       the runs of consecutive characters that share a
                  non-zero combining class.
  COMPOSE         the pairs of characters that compose into one, and
                  what they compose into. Hangul is left out, as above.
  LETTER_NUMBER   the ranges of characters that are letters or numbers
                  (the general categories L and N), which is what the
                  regular expression class [\\p{L}\\p{N}] matches.
"""

import sys
import unicodedata

OUT = "rust/crates/cloakiq-core/src/unicode_data.rs"

HANGUL_S_BASE = 0xAC00
HANGUL_S_LAST = 0xD7A3


def nfkd(cp):
    return unicodedata.normalize("NFKD", chr(cp))


def decompositions():
    rows = []
    for cp in range(0x110000):
        if HANGUL_S_BASE <= cp <= HANGUL_S_LAST:
            continue
        full = nfkd(cp)
        if full != chr(cp):
            rows.append((cp, full))
    return rows


def combining():
    rows = []
    start = None
    previous = 0
    for cp in range(0x110000):
        ccc = unicodedata.combining(chr(cp))
        if ccc != previous:
            if previous:
                rows.append((start, cp - 1, previous))
            start = cp if ccc else None
        previous = ccc
    return rows


def compositions():
    rows = []
    for cp in range(0x110000):
        if HANGUL_S_BASE <= cp <= HANGUL_S_LAST:
            continue
        parts = unicodedata.decomposition(chr(cp)).split()
        if len(parts) != 2 or parts[0].startswith("<"):
            continue
        a, b = (int(part, 16) for part in parts)
        # A pair that is excluded from composition stays two characters.
        if unicodedata.normalize("NFC", chr(a) + chr(b)) != chr(cp):
            continue
        rows.append((a, b, cp))
    rows.sort()
    return rows


def letter_number():
    rows = []
    for cp in range(0x110000):
        if unicodedata.category(chr(cp))[0] in "LN":
            if rows and rows[-1][1] + 1 == cp:
                rows[-1][1] = cp
            else:
                rows.append([cp, cp])
    return rows


def escaped(text):
    out = []
    for ch in text:
        if ch == "\\":
            out.append("\\\\")
        elif ch == '"':
            out.append('\\"')
        elif " " <= ch <= "~":
            out.append(ch)
        else:
            out.append(f"\\u{{{ord(ch):x}}}")
    return '"' + "".join(out) + '"'


def main():
    decomp = decompositions()
    ccc = combining()
    comp = compositions()
    letters = letter_number()
    lines = []
    add = lines.append
    add("//! The Unicode tables `unicode.rs` looks its answers up in.")
    add("//!")
    add(f"//! Written by `scripts/gen-unicode-table.py` from Unicode {unicodedata.unidata_version}.")
    add("//! Do not edit by hand.")
    add("")
    add("#![allow(clippy::unreadable_literal)]")
    add("")
    add("/// Every character with a decomposition, and the whole decomposition.")
    add("/// Sorted by character; Hangul syllables are computed in `unicode.rs`.")
    add(f"pub static NFKC_DECOMPOSE: [(u32, &str); {len(decomp)}] = [")
    for cp, full in decomp:
        add(f"    (0x{cp:04X}, {escaped(full)}),")
    add("];")
    add("")
    add("/// Every run of consecutive characters with the same non-zero")
    add("/// combining class: `(first, last, class)`, both ends included.")
    add("/// Sorted by character.")
    add(f"pub static COMBINING: [(u32, u32, u8); {len(ccc)}] = [")
    for first, last, value in ccc:
        add(f"    (0x{first:04X}, 0x{last:04X}, {value}),")
    add("];")
    add("")
    add("/// The pairs that compose into one character: `(first, second, both)`.")
    add("/// Sorted by `(first, second)`; Hangul is computed in `unicode.rs`.")
    add(f"pub static COMPOSE: [(u32, u32, u32); {len(comp)}] = [")
    for a, b, c in comp:
        add(f"    (0x{a:04X}, 0x{b:04X}, 0x{c:04X}),")
    add("];")
    add("")
    add("/// The ranges of characters that are letters or numbers. Sorted, and")
    add("/// not touching. The third column is not used; it keeps the shape of")
    add("/// the rows the same as COMBINING's.")
    add(f"pub static LETTER_NUMBER: [(u32, u32, u8); {len(letters)}] = [")
    for lo, hi in letters:
        add(f"    (0x{lo:04X}, 0x{hi:04X}, 0),")
    add("];")
    with open(OUT, "w", encoding="utf-8", newline="\n") as out:
        out.write("\n".join(lines) + "\n")
    print(
        f"Unicode {unicodedata.unidata_version}: {len(decomp)} decompositions, "
        f"{len(ccc)} combining runs, {len(comp)} compositions, "
        f"{len(letters)} letter or number ranges -> {OUT}"
    )


if __name__ == "__main__":
    sys.exit(main())
