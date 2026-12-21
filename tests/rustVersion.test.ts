// The Rust workspace ships as part of the app, so its version must be the
// app's version. The check is a script, because CI runs it before cargo
// does; this runs it against the repository as it stands.
import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { join } from "node:path";

test("the Rust workspace has the app's version", () => {
  const script = join(process.cwd(), "scripts", "check-rust-version.mjs");
  const output = execFileSync(process.execPath, [script], { encoding: "utf8" });
  assert.match(output, /matches the app version/);
});
