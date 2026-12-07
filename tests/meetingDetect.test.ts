// The meeting detector: tasklist output in, meeting apps out.
import test from "node:test";
import assert from "node:assert/strict";
import { MEETING_RULES, detectMeetings, parseTasklistCsv, startMeetingDetection, type MeetingApp } from "../electron/meetingDetect";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

/** One tasklist verbose CSV line. */
const line = (image: string, title = "N/A", pid = "1234") =>
  `"${image}","${pid}","Console","1","120,000 K","Running","DESKTOP\\user","0:00:05","${title}"`;

const row = (image: string, title = "N/A") => ({ image, title });

test("tasklist's CSV is parsed into image names and window titles", () => {
  const csv = [
    line("Zoom.exe", "Zoom Meeting"),
    line("explorer.exe", "Program Manager"),
    line("Some, App.exe", 'He said ""hi""'),
    "",
  ].join("\r\n");
  const rows = parseTasklistCsv(csv);
  assert.equal(rows.length, 3);
  assert.deepEqual(rows[0], { image: "Zoom.exe", title: "Zoom Meeting" });
  assert.deepEqual(rows[1], { image: "explorer.exe", title: "Program Manager" });
  assert.deepEqual(rows[2], { image: "Some, App.exe", title: 'He said "hi"' });
  assert.deepEqual(parseTasklistCsv(""), []);
  assert.deepEqual(parseTasklistCsv("garbage"), [{ image: "garbage", title: "garbage" }]);
});

test("Zoom is a meeting only while a meeting window is open", () => {
  assert.deepEqual(detectMeetings([row("Zoom.exe", "Zoom Workplace")]), []);
  assert.deepEqual(detectMeetings([row("Zoom.exe", "N/A")]), []);
  const found = detectMeetings([row("zoom.exe", "Zoom Meeting")]);
  assert.equal(found.length, 1);
  assert.equal(found[0].id, "zoom");
  assert.equal(found[0].name, "Zoom");
});

test("Teams running in the background is not a meeting", () => {
  assert.deepEqual(detectMeetings([row("ms-teams.exe", "Microsoft Teams")]), []);
  assert.deepEqual(detectMeetings([row("ms-teams.exe", "Microsoft Teams | Callum")]), [], "a name that starts with 'Call' is not a call");
  assert.equal(detectMeetings([row("ms-teams.exe", "Microsoft Teams meeting")])[0]?.id, "teams");
  assert.equal(detectMeetings([row("Teams.exe", "Weekly sync call | Microsoft Teams")])[0]?.id, "teams");
});

test("the other meeting apps are recognised by their process", () => {
  const ids = (rows: { image: string; title: string }[]) => detectMeetings(rows).map((a) => a.id);
  assert.deepEqual(ids([row("Webex.exe")]), ["webex"]);
  assert.deepEqual(ids([row("CiscoWebexStart.exe")]), ["webex"]);
  assert.deepEqual(ids([row("Discord.exe", "Discord")]), ["discord"]);
  assert.deepEqual(ids([row("WhatsApp.exe", "WhatsApp")]), ["whatsapp"]);
  assert.deepEqual(ids([row("Lark.exe")]), ["lark"]);
  assert.deepEqual(ids([row("Chime.exe")]), ["chime"]);
  assert.deepEqual(ids([row("Slack.exe", "Slack | general")]), []);
  assert.deepEqual(ids([row("Slack.exe", "Huddle with Priya")]), ["slack"]);
});

test("browsers are never treated as meetings in this version", () => {
  const browsers = [row("chrome.exe", "Meet - Google Chrome"), row("msedge.exe", "Zoom Meeting - Zoom"), row("firefox.exe", "meet.google.com")];
  assert.deepEqual(detectMeetings(browsers), []);
  assert.ok(!MEETING_RULES.some((r) => /chrome|edge|firefox|brave|opera/i.test(r.process.source)));
});

test("each app is reported once, and only the apps that are in a call", () => {
  const rows = [
    row("Zoom.exe", "Zoom Meeting"),
    row("Zoom.exe", "Zoom Meeting"),
    row("ms-teams.exe", "Microsoft Teams"),
    row("explorer.exe", "Program Manager"),
  ];
  assert.deepEqual(detectMeetings(rows).map((a) => a.id), ["zoom"]);
});

test("the detector reports only changes, and stops when told to", async () => {
  const changes: MeetingApp[][] = [];
  let listing = [line("Zoom.exe", "Zoom Meeting")].join("\r\n");
  const stop = startMeetingDetection({
    run: async () => listing,
    intervalMs: 10,
    onChange: (apps) => changes.push(apps),
  });
  await new Promise((r) => setTimeout(r, 35));
  assert.equal(changes.length, 1);
  assert.equal(changes[0][0]?.id, "zoom");

  // Nothing changed: no new report.
  await new Promise((r) => setTimeout(r, 35));
  assert.equal(changes.length, 1);

  // The meeting window closes.
  listing = [line("Zoom.exe", "Zoom Workplace")].join("\r\n");
  await new Promise((r) => setTimeout(r, 35));
  assert.equal(changes.length, 2);
  assert.deepEqual(changes[1], []);

  stop();
  listing = [line("Zoom.exe", "Zoom Meeting")].join("\r\n");
  await new Promise((r) => setTimeout(r, 35));
  assert.equal(changes.length, 2, "nothing is reported after stop()");
});

test("a failed listing is reported as an error and the detector keeps polling", async () => {
  const errors: unknown[] = [];
  const changes: MeetingApp[][] = [];
  let calls = 0;
  const stop = startMeetingDetection({
    run: async () => {
      calls += 1;
      if (calls === 1) throw new Error("tasklist not found");
      return [line("Discord.exe", "Discord")].join("\r\n");
    },
    intervalMs: 10,
    onChange: (apps) => changes.push(apps),
    onError: (err) => errors.push(err),
  });
  await new Promise((r) => setTimeout(r, 45));
  stop();
  assert.equal(errors.length, 1);
  assert.equal(changes.length, 1);
  assert.equal(changes[0][0]?.id, "discord");
});

// The test bundle runs from a temp folder, so the repository root is the
// working directory the suite was started in.
const root = process.cwd();

test("the detector only lists processes — it never captures the screen", () => {
  const source = readFileSync(join(root, "electron", "meetingDetect.ts"), "utf8");
  assert.ok(source.includes('from "node:child_process"'));
  assert.ok(source.includes("tasklist"));
  for (const forbidden of ["desktopCapturer", "getSources", "getDisplayMedia", "capturePage", "webContents", "BrowserWindow"]) {
    assert.ok(!source.includes(forbidden), `meetingDetect.ts must not use ${forbidden}`);
  }
});

test("the compiled main process gates auto-start on the audio-ready signal", () => {
  const bundle = join(root, "out", "main", "index.js");
  if (!existsSync(bundle)) return; // the marker guard in `npm run check:stealth` covers a fresh build
  const text = readFileSync(bundle, "utf8");
  assert.ok(text.includes("cloakiq:audio-ready"));
  assert.ok(text.includes("cloakiq:meeting-detected"));
});
