#!/usr/bin/env node
// Writes the fixture the Rust meeting detector is checked against.
//
// The TypeScript in electron/meetingDetect.ts is the reference. This script
// runs it over a fixed set of process listings and writes what it produced
// to rust/crates/cloakiq-core/tests/fixtures/meetings-parity.jsonl, one JSON
// object per line:
//
//   {"k":"rules","rules":[{"id","name","process","title"}]}
//   {"k":"csv","in":"<tasklist output>","rows":[{"image","title"}]}
//   {"k":"detect","in":[{"image","title"}],"apps":[{"id","name","process","title"}]}
//
// Run it again after changing the TypeScript, then run the Rust tests:
// `node scripts/gen-meetings-fixture.mjs && (cd rust && cargo test)`.
//
//   node scripts/gen-meetings-fixture.mjs            write the fixture
//   node scripts/gen-meetings-fixture.mjs --check    fail if it is out of date
import { build } from "esbuild";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = resolve(fileURLToPath(new URL("..", import.meta.url)));
const outFile = join(root, "rust/crates/cloakiq-core/tests/fixtures/meetings-parity.jsonl");
const check = process.argv.includes("--check");

// --- The reference module, bundled so Node can import it. -------------------
const outDir = mkdtempSync(join(tmpdir(), "cloakiq-fixture-"));
await build({
  entryPoints: [join(root, "electron/meetingDetect.ts")],
  outdir: outDir,
  entryNames: "[name]",
  outExtension: { ".js": ".mjs" },
  bundle: true,
  platform: "node",
  format: "esm",
  target: "node20",
  logLevel: "warning",
});
const reference = await import(pathToFileURL(join(outDir, "meetingDetect.mjs")).href);

const lines = [];
const push = (record) => lines.push(JSON.stringify(record));

// --- The rules themselves. --------------------------------------------------
push({
  k: "rules",
  rules: reference.MEETING_RULES.map((rule) => ({
    id: rule.id,
    name: rule.name,
    process: rule.process.source,
    title: rule.title ? rule.title.source : null,
    flags: rule.process.flags,
  })),
});

// --- Listings, as tasklist prints them. -------------------------------------
const REAL = [
  '"System Idle Process","0","Services","0","8 K","Unknown","NT AUTHORITY\\SYSTEM","0","N/A"',
  '"System","4","Services","0","148 K","Unknown","NT AUTHORITY\\SYSTEM","0","N/A"',
  '"explorer.exe","3184","Console","1","98,304 K","Running","DESKTOP-1\\ada","0","N/A"',
  '"zoom.exe","9012","Console","1","412,000 K","Running","DESKTOP-1\\ada","0","Zoom Meeting"',
  '"ms-teams.exe","7416","Console","1","655,360 K","Running","DESKTOP-1\\ada","0","Microsoft Teams meeting"',
  '"slack.exe","5120","Console","1","301,056 K","Running","DESKTOP-1\\ada","0","Slack | general"',
  '"chrome.exe","8840","Console","1","1,204,224 K","Running","DESKTOP-1\\ada","0","Google Meet - Chrome"',
  '"Code.exe","6628","Console","1","589,824 K","Running","DESKTOP-1\\ada","0","hotkeys.ts - CloakIQ - Visual Studio Code"',
];
const csv = (rows, eol = "\r\n", end = "\r\n") => rows.join(eol) + end;
const LISTINGS = [
  csv(REAL),
  csv(REAL, "\n", "\n"),
  csv(REAL, "\n", ""),
  "",
  "\n",
  "\r\n\r\n",
  "   \n\t\n",
  // A line with nothing but a title, a line with no comma at all, a line
  // whose image is empty, a line with an empty title.
  '"","1","","","","","","",""\n',
  '"one.exe"\n',
  "bare.exe\n",
  '",","1","","","","","","1",""\n',
  // Quotes: doubled, in the middle of a field, never closed.
  '"say ""hi"".exe","1","","","","","","1","He said ""hi"""\n',
  'a"b,c"d.exe,1,,,,,,,x"y,z"w\n',
  '"open.exe","1","","","","","","1","never closed\n',
  '""\n',
  // Spaces around the fields are taken off, including the ones JavaScript
  // calls whitespace and Rust does not.
  ' "zoom.exe" , "1" , "" , "" , "" , "" , "" , "1" , "  Zoom Meeting  " \n',
  ' \u00a0"teams.exe"\u00a0,\u00a01\u00a0,,,,,,,\u00a0" \u00a0Call with Teams\u2028"\n',
  '"feishu.exe","1","","","","","","1","\ufeffLark\ufeff"\n',
  '"discord.exe","1","","","","","","1","\u0085"\n',
  // Text outside ASCII, and a carriage return that ends the last line.
  '"日本.exe","1","","","","","","1","会議"\r',
  '"emoji.exe","1","","","","","","1","\u{1F600} Zoom Meeting"\n',
  // A line that is only a carriage return is not a line of its own.
  'a.exe,1,x\r\rb.exe,2,y\r\n',
  // Real output with a stray blank line in it.
  csv([REAL[0], "", REAL[3], "  ", REAL[5]]),
];
for (const input of LISTINGS) {
  push({ k: "csv", in: input, rows: reference.parseTasklistCsv(input) });
}

// --- Rows, straight to the detector. ----------------------------------------
const PROCESSES = [
  "zoom.exe",
  "ZOOM.EXE",
  "Zoom.exe",
  "zoom.exe ",
  " zoom.exe",
  "zoomcrash.exe",
  "myzoom.exe",
  "zoom.exe.bak",
  "ms-teams.exe",
  "teams.exe",
  "Teams.exe",
  "MS-TEAMS.EXE",
  "ms-teams",
  "teams",
  "team.exe",
  "webex.exe",
  "ciscowebexstart.exe",
  "atmgr.exe",
  "Webex.exe",
  "slack.exe",
  "SLACK.EXE",
  "discord.exe",
  "Discord.exe",
  "whatsapp.exe",
  "lark.exe",
  "feishu.exe",
  "Lark.exe",
  "chime.exe",
  "chrome.exe",
  "msedge.exe",
  "firefox.exe",
  "code.exe",
  "explorer.exe",
  "",
  "zoom",
  "slack.exe.exe",
];
const TITLES = [
  "Zoom Meeting",
  "zoom meeting",
  "ZOOM MEETING",
  "Zoom Meeting ID: 123",
  "Zoom meetings",
  "Zoom",
  "Zoom Webinar",
  "Meeting in Zoom",
  "Teams meeting",
  "Microsoft Teams | Meeting",
  "Call with Teams",
  "teams call",
  "TEAMS MEETING",
  "Microsoft Teams",
  "Teams",
  "Meetings in Teams",
  "Calling all teams",
  "teams meet",
  "team meeting",
  "Teams meeting notes",
  "Huddle",
  "huddle in #general",
  "Huddles",
  "Slack | general",
  "N/A",
  "",
  "Google Meet",
  "Webex Meeting",
  "Discord",
  "WhatsApp",
  "Lark | Chat",
  "Amazon Chime",
  "A title with, a comma",
  'A title with "quotes"',
  "Café ☕ Teams call",
  "Teams\ncall",
  "Meeting\r\nTeams",
  "Teams  \t meeting",
  "meeting teams",
  "call, teams",
  "xTeams meetingx",
  "Teams-meeting",
  "Teams_meeting",
  "Teamsmeeting",
  "meetingTeams",
];
for (const image of PROCESSES) {
  push({
    k: "detect",
    in: TITLES.map((title) => ({ image, title })),
    apps: reference.detectMeetings(TITLES.map((title) => ({ image, title }))),
  });
}
for (const title of TITLES) {
  const rows = PROCESSES.map((image) => ({ image, title }));
  push({ k: "detect", in: rows, apps: reference.detectMeetings(rows) });
}
// Several rows of one app: the first that matches is the one reported, and
// the apps come in the order they were first seen.
const CROWD = [
  { image: "explorer.exe", title: "N/A" },
  { image: "teams.exe", title: "Microsoft Teams" },
  { image: "zoom.exe", title: "Zoom" },
  { image: "slack.exe", title: "Slack | general" },
  { image: "chrome.exe", title: "Google Meet" },
  { image: "zoom.exe", title: "Zoom Meeting" },
  { image: "teams.exe", title: "Call with Teams" },
  { image: "discord.exe", title: "N/A" },
  { image: "discord.exe", title: "Discord" },
  { image: "slack.exe", title: "Huddle" },
  { image: "chime.exe", title: "Amazon Chime" },
  { image: "zoom.exe", title: "Zoom Meeting" },
];
push({ k: "detect", in: CROWD, apps: reference.detectMeetings(CROWD) });
push({ k: "detect", in: [], apps: reference.detectMeetings([]) });
push({ k: "detect", in: [{ image: "zoom.exe", title: "Zoom Meeting" }], apps: reference.detectMeetings([{ image: "zoom.exe", title: "Zoom Meeting" }]) });

const output = `${lines.join("\n")}\n`;
rmSync(outDir, { recursive: true, force: true });

if (check) {
  // A checkout on Windows has carriage returns at the end of every line.
  const current = readFileSync(outFile, "utf8").replace(/\r\n/g, "\n");
  if (current !== output) {
    console.error("The meetings fixture is out of date. Run: node scripts/gen-meetings-fixture.mjs");
    process.exit(1);
  }
  console.log(`The meetings fixture is up to date (${lines.length} records).`);
} else {
  writeFileSync(outFile, output);
  console.log(`Wrote ${lines.length} records to ${outFile}`);
}
