#!/usr/bin/env node
// Writes the fixture cloakiq-core's Unicode tables are checked against.
//
// cloakiq-core reads text the way JavaScript does: NFKC normalization and
// the regular expression class [\p{L}\p{N}]. Its tables are Unicode 14.0.0,
// which is what Python's `unicodedata` module gave when
// scripts/gen-unicode-table.py wrote them. This script asks Node the same
// questions and writes its answers to
// rust/crates/cloakiq-core/tests/fixtures/unicode.jsonl, one JSON object
// per line:
//
//   {"k":"skip","r":[[lo,hi],...]}   the characters Unicode added after 14.0
//   {"k":"ln",  "r":[[lo,hi],...]}   the ranges [\p{L}\p{N}] matches
//   {"k":"nfkc","t":"<text>","n":"<the NFKC form of the text>"}
//
// The normalization cases are every character that decomposes or is a mark,
// on its own and next to other characters, every way of writing a Hangul
// syllable from its letters, and two thousand mixed strings.
//
// The tables do not know the characters Unicode added after 14.0, so those
// are left out of every answer. A Node with a Unicode newer than 17.0 needs
// ADDED_AFTER_14 extended, which is what `--check` fails on.
//
//   node scripts/gen-unicode-fixture.mjs            write the fixture
//   node scripts/gen-unicode-fixture.mjs --check    fail if it is out of date
import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("..", import.meta.url)));
const outFile = join(root, "rust/crates/cloakiq-core/tests/fixtures/unicode.jsonl");
const check = process.argv.includes("--check");

// The characters Unicode 15.0, 15.1, 16.0 and 17.0 assigned.
const ADDED_AFTER_14 = [
  [0x88f, 0x88f],
  [0x897, 0x897],
  [0xc5c, 0xc5c],
  [0xcdc, 0xcdc],
  [0xcf3, 0xcf3],
  [0xece, 0xece],
  [0x1acf, 0x1add],
  [0x1ae0, 0x1aeb],
  [0x1b4e, 0x1b4f],
  [0x1b7f, 0x1b7f],
  [0x1c89, 0x1c8a],
  [0x20c1, 0x20c1],
  [0x2427, 0x2429],
  [0x2b96, 0x2b96],
  [0x2ffc, 0x2fff],
  [0x31e4, 0x31e5],
  [0x31ef, 0x31ef],
  [0xa7cb, 0xa7cf],
  [0xa7d2, 0xa7d2],
  [0xa7d4, 0xa7d4],
  [0xa7da, 0xa7dc],
  [0xa7f1, 0xa7f1],
  [0xfbc3, 0xfbd2],
  [0xfd90, 0xfd91],
  [0xfdc8, 0xfdce],
  [0x105c0, 0x105f3],
  [0x10940, 0x10959],
  [0x10d40, 0x10d65],
  [0x10d69, 0x10d85],
  [0x10d8e, 0x10d8f],
  [0x10ec2, 0x10ec7],
  [0x10ed0, 0x10ed8],
  [0x10efa, 0x10eff],
  [0x1123f, 0x11241],
  [0x11380, 0x11389],
  [0x1138b, 0x1138b],
  [0x1138e, 0x1138e],
  [0x11390, 0x113b5],
  [0x113b7, 0x113c0],
  [0x113c2, 0x113c2],
  [0x113c5, 0x113c5],
  [0x113c7, 0x113ca],
  [0x113cc, 0x113d5],
  [0x113d7, 0x113d8],
  [0x113e1, 0x113e2],
  [0x116d0, 0x116e3],
  [0x11b00, 0x11b09],
  [0x11b60, 0x11b67],
  [0x11bc0, 0x11be1],
  [0x11bf0, 0x11bf9],
  [0x11db0, 0x11ddb],
  [0x11de0, 0x11de9],
  [0x11f00, 0x11f10],
  [0x11f12, 0x11f3a],
  [0x11f3e, 0x11f5a],
  [0x1342f, 0x1342f],
  [0x13439, 0x13455],
  [0x13460, 0x143fa],
  [0x16100, 0x16139],
  [0x16d40, 0x16d79],
  [0x16ea0, 0x16eb8],
  [0x16ebb, 0x16ed3],
  [0x16ff2, 0x16ff6],
  [0x187f8, 0x187ff],
  [0x18cff, 0x18cff],
  [0x18d09, 0x18d1e],
  [0x18d80, 0x18df2],
  [0x1b132, 0x1b132],
  [0x1b155, 0x1b155],
  [0x1cc00, 0x1ccfc],
  [0x1cd00, 0x1ceb3],
  [0x1ceba, 0x1ced0],
  [0x1cee0, 0x1cef0],
  [0x1d2c0, 0x1d2d3],
  [0x1df25, 0x1df2a],
  [0x1e030, 0x1e06d],
  [0x1e08f, 0x1e08f],
  [0x1e4d0, 0x1e4f9],
  [0x1e5d0, 0x1e5fa],
  [0x1e5ff, 0x1e5ff],
  [0x1e6c0, 0x1e6de],
  [0x1e6e0, 0x1e6f5],
  [0x1e6fe, 0x1e6ff],
  [0x1f6d8, 0x1f6d8],
  [0x1f6dc, 0x1f6dc],
  [0x1f774, 0x1f77f],
  [0x1f7d9, 0x1f7d9],
  [0x1f8b2, 0x1f8bb],
  [0x1f8c0, 0x1f8c1],
  [0x1f8d0, 0x1f8d8],
  [0x1fa54, 0x1fa57],
  [0x1fa75, 0x1fa77],
  [0x1fa87, 0x1fa8a],
  [0x1fa8e, 0x1fa8f],
  [0x1faad, 0x1faaf],
  [0x1fabb, 0x1fabf],
  [0x1fac6, 0x1fac6],
  [0x1fac8, 0x1fac8],
  [0x1facd, 0x1facf],
  [0x1fada, 0x1fadc],
  [0x1fadf, 0x1fadf],
  [0x1fae8, 0x1faea],
  [0x1faef, 0x1faef],
  [0x1faf7, 0x1faf8],
  [0x1fbcb, 0x1fbef],
  [0x1fbfa, 0x1fbfa],
  [0x2b739, 0x2b73f],
  [0x2cea2, 0x2cead],
  [0x2ebf0, 0x2ee5d],
  [0x31350, 0x33479],
];

const letterOrNumber = /^[\p{L}\p{N}]$/u;
const mark = /^\p{M}$/u;

function holds(ranges, cp) {
  let lo = 0;
  let hi = ranges.length - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (cp < ranges[mid][0]) hi = mid - 1;
    else if (cp > ranges[mid][1]) lo = mid + 1;
    else return true;
  }
  return false;
}

// --- What there is to ask about. --------------------------------------------
const letterRanges = [];
const interesting = [];
for (let cp = 0; cp <= 0x10ffff; cp++) {
  // A surrogate is half of a character, and is never a letter or a mark.
  if (cp >= 0xd800 && cp <= 0xdfff) continue;
  if (holds(ADDED_AFTER_14, cp)) continue;
  const ch = String.fromCodePoint(cp);
  if (letterOrNumber.test(ch)) {
    const last = letterRanges[letterRanges.length - 1];
    if (last && last[1] + 1 === cp) last[1] = cp;
    else letterRanges.push([cp, cp]);
  }
  if (ch.normalize("NFKD") !== ch || mark.test(ch)) interesting.push(cp);
}

// The 11,172 Hangul syllables are computed rather than looked up, so a
// sample of them is enough: the first thirty, the last two and every
// 251st.
const sampled = interesting.filter((cp) => {
  if (cp < 0xac00 || cp > 0xd7a3) return true;
  const index = cp - 0xac00;
  return index < 30 || index > 11169 || index % 251 === 0;
});

// --- The texts to normalize. ------------------------------------------------
const cases = [];
const add = (text) => cases.push(text);

for (const cp of sampled) {
  const ch = String.fromCodePoint(cp);
  add(ch);
  add("a" + ch);
  add("e" + ch + "\u0301");
  add("e\u0301" + ch);
}

// Every leading consonant with every vowel, alone and with each of two
// final consonants; and a syllable with every final consonant, on a
// syllable that has none and on one that already has one.
for (let lead = 0x1100; lead <= 0x1112; lead++) {
  for (let vowel = 0x1161; vowel <= 0x1175; vowel++) {
    const syllable = String.fromCodePoint(lead, vowel);
    add(syllable);
    add(syllable + "\u11a8");
    add(syllable + "\u11c2");
  }
}
for (let trail = 0x11a8; trail <= 0x11c2; trail++) {
  add(String.fromCodePoint(0xac00, trail));
  add(String.fromCodePoint(0xac01, trail));
}

// A small generator with a fixed seed, so the fixture is the same on every run.
let seed = 0x9e3779b9;
function random() {
  seed ^= seed << 13;
  seed ^= seed >>> 17;
  seed ^= seed << 5;
  return seed >>> 0;
}

const pool = [
  ..."abcXYZ019 -_",
  "\u00e9", "\u00c5", "\u4e00", "\u0301", "\u0323", "\u093c", "\u3099",
  "\u1100", "\u1161", "\u11a8", "\uac00", "\u1e9b", "\u212b", "\ufb01",
  "\uff21", "\u00bd", "\u2044", "\u200d", "\u{1f600}",
  ...sampled.map((cp) => String.fromCodePoint(cp)),
];
for (let n = 0; n < 2000; n++) {
  const length = 1 + (random() % 8);
  let text = "";
  for (let i = 0; i < length; i++) text += pool[random() % pool.length];
  add(text);
}

// --- The fixture. -----------------------------------------------------------
const lines = [
  { k: "skip", r: ADDED_AFTER_14 },
  { k: "ln", r: letterRanges },
  ...cases.map((text) => ({ k: "nfkc", t: text, n: text.normalize("NFKC") })),
];
const output = `${lines.map((record) => JSON.stringify(record)).join("\n")}\n`;

if (check) {
  // A checkout on Windows has carriage returns at the end of every line.
  const current = readFileSync(outFile, "utf8").replace(/\r\n/g, "\n");
  if (current !== output) {
    console.error("The Unicode fixture is out of date. Run: node scripts/gen-unicode-fixture.mjs");
    process.exit(1);
  }
  console.log(
    `The Unicode fixture is up to date (${letterRanges.length} ranges, ${cases.length} texts, ` +
      `Unicode ${process.versions.unicode}).`,
  );
} else {
  writeFileSync(outFile, output);
  console.log(
    `Wrote ${letterRanges.length} ranges and ${cases.length} texts to ${outFile} ` +
      `(Node ${process.version}, Unicode ${process.versions.unicode})`,
  );
}
