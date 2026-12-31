// The TinyASR language→pack mapping, expected values shared with the
// Rust core's own tests (rust/crates/cloakiq-core/src/tinyasr.rs):
// both apps download the same packs to the same folder, so they must
// agree on which pack a language needs.
import test from "node:test";
import assert from "node:assert/strict";
import {
  TINYASR_LANGUAGES,
  tinyasrBaseLanguage,
  tinyasrLanguageKnown,
  tinyasrPackForLanguage,
  tinyasrPackLabel,
  tinyasrSessionLanguage,
} from "../src/lib/tinyasr";

test("session language: blank is English, regions are stripped", () => {
  assert.equal(tinyasrSessionLanguage(""), "en");
  assert.equal(tinyasrSessionLanguage("   "), "en");
  assert.equal(tinyasrSessionLanguage("en-US"), "en");
  assert.equal(tinyasrSessionLanguage("ZH_cn"), "zh");
  assert.equal(tinyasrSessionLanguage("hi-IN"), "hi");
  assert.equal(tinyasrBaseLanguage("en-IN"), "en");
  assert.equal(tinyasrBaseLanguage(""), "");
});

test("the pack holding a language", () => {
  assert.equal(tinyasrPackForLanguage("en"), "en-es-it-pt");
  assert.equal(tinyasrPackForLanguage("es"), "en-es-it-pt");
  assert.equal(tinyasrPackForLanguage("it"), "en-es-it-pt");
  assert.equal(tinyasrPackForLanguage("pt"), "en-es-it-pt");
  assert.equal(tinyasrPackForLanguage("hi"), "hi-mr-ur");
  assert.equal(tinyasrPackForLanguage("mr"), "hi-mr-ur");
  assert.equal(tinyasrPackForLanguage("ur"), "hi-mr-ur");
  assert.equal(tinyasrPackForLanguage("ru"), "en-ru-uk");
  assert.equal(tinyasrPackForLanguage("uk"), "en-ru-uk");
  assert.equal(tinyasrPackForLanguage("fr"), "fr-de");
  assert.equal(tinyasrPackForLanguage("de"), "fr-de");
  assert.equal(tinyasrPackForLanguage("km"), "en-km");
  assert.equal(tinyasrPackForLanguage("fa"), "fa");
  assert.equal(tinyasrPackForLanguage("zh"), "zh");
  assert.equal(tinyasrPackForLanguage("yue"), "yue");
  assert.equal(tinyasrPackForLanguage("en-IN"), "en-es-it-pt");
});

test("languages with no pack are Deepgram's", () => {
  assert.equal(tinyasrPackForLanguage("ne"), null);
  assert.equal(tinyasrLanguageKnown("ne"), false);
  assert.equal(tinyasrLanguageKnown("hi"), true);
});

test("every listed language has a pack", () => {
  assert.equal(TINYASR_LANGUAGES.length, 70);
  for (const { code } of TINYASR_LANGUAGES) {
    assert.notEqual(tinyasrPackForLanguage(code), null, code);
  }
});

test("pack labels name the languages they hold", () => {
  assert.equal(tinyasrPackLabel("hi-mr-ur"), "Hindi · Marathi · Urdu");
  assert.equal(tinyasrPackLabel("en-es-it-pt"), "English · Spanish · Italian · Portuguese");
  assert.equal(tinyasrPackLabel("fr-de"), "French · German");
});
