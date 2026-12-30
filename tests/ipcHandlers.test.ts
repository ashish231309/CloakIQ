// The Electron main process registers every renderer-visible channel in
// electron/ipc.ts. A scripted edit once inserted the Requesty/Cohere/
// Hugging Face handlers in the middle of the Anthropic handler — textually
// well-formed, so typecheck passed — and they only registered when an
// Anthropic response happened to finish, so the renderer got "No handler
// registered for cloakiq:requesty-api-call". This guards the shape: every
// ipcMain.handle(...) must be a top-level statement of
// registerIpcHandlers, never nested inside another handler's body.
//
// Reads the source from the working directory (npm test runs at the repo
// root); handler spans are found by counting braces, which is exact for
// how this file is written.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const lines = readFileSync(join(process.cwd(), "electron", "ipc.ts"), "utf8").split("\n");

const starts = lines
  .map((line, i) => ({ line, i }))
  .filter(({ line }) => line.includes("ipcMain.handle("));

/** The line a handler block ends on: where its braces balance again. */
function handlerEnd(start: number): number {
  let depth = 0;
  for (let j = start; j < lines.length; j++) {
    for (const ch of lines[j]) {
      if (ch === "{") depth++;
      else if (ch === "}") depth--;
    }
    if (depth === 0) return j;
  }
  return lines.length - 1;
}

test("every ipcMain.handle is a top-level registration, not nested in another handler", () => {
  assert.ok(starts.length >= 19, `expected the registered channels, found ${starts.length} handlers`);
  for (const { i, line } of starts) {
    const end = handlerEnd(i);
    const nested = starts.find((s) => s.i > i && s.i < end);
    assert.equal(
      nested,
      undefined,
      `handler at line ${i + 1} (${line.trim()}) has another handler nested inside it at line \
${(nested?.i ?? -2) + 1} — it would only register when the outer call runs`,
    );
  }
});

test("the provider proxies and key tests are registered", () => {
  const all = starts.map((s) => s.line).join("\n");
  for (const channel of [
    "cloakiq:nvidia-api-call",
    "cloakiq:nvidia-test-key",
    "cloakiq:anthropic-api-call",
    "cloakiq:requesty-api-call",
    "cloakiq:cohere-api-call",
    "cloakiq:huggingface-api-call",
    "cloakiq:huggingface-test-key",
  ]) {
    assert.ok(all.includes(`ipcMain.handle("${channel}"`), `${channel} is not registered in electron/ipc.ts`);
  }
});
