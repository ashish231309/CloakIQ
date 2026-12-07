// The overlay's design tokens. The accent is one value, so a test
// pins it: lime, not the old violet.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  ACCENT, ACCENT_BORDER, ACCENT_SOFT, FONT_MONO, FONT_SANS, HAIRLINE, ON_ACCENT,
  RADIUS_BUTTON, RADIUS_CARD, RADIUS_WINDOW, RED, WINDOW_BG,
} from "../src/lib/theme";

test("the accent is Lime 500", () => {
  assert.equal(ACCENT, "oklch(76.8% .233 130.85)");
  assert.equal(ACCENT_SOFT, "oklch(76.8% .233 130.85 / 0.14)");
  assert.equal(ACCENT_BORDER, "oklch(76.8% .233 130.85 / 0.35)");
  assert.equal(ON_ACCENT, "#0b0d08");
});

test("recording and errors use Red 500", () => {
  assert.equal(RED, "#ef4444");
});

test("surfaces are neutral greys with hairline borders", () => {
  assert.equal(WINDOW_BG, "#0c0c0e");
  assert.equal(HAIRLINE, "rgba(255,255,255,0.08)");
});

test("the three radii are window 20, card 16, button 24", () => {
  assert.deepEqual([RADIUS_WINDOW, RADIUS_CARD, RADIUS_BUTTON], [20, 16, 24]);
});

test("the fonts are the bundled variable families", () => {
  assert.ok(FONT_SANS.startsWith("'Inter Tight Variable'"));
  assert.ok(FONT_MONO.startsWith("'JetBrains Mono Variable'"));
});

test("no component in the overlay hard-codes the old violet", () => {
  // The palette lives in theme.ts; the overlay components must take it from there.
  const files = ["BottomBar", "TranscriptPanel", "AnswerPanel", "AnswerSections", "AnswerPicker"];
  for (const name of files) {
    const source = readFileSync(join(process.cwd(), "src", "components", `${name}.tsx`), "utf8");
    for (const violet of ["#8b5cf6", "#a78bfa", "violet-"]) {
      assert.ok(!source.includes(violet), `${name}.tsx still contains ${violet}`);
    }
  }
});
