// The rules for files attached to the chat.
import test from "node:test";
import assert from "node:assert/strict";
import { ATTACHMENT_MAX_CHARS, attachmentBlock, buildAttachmentPrompt, capAttachmentText, firstAttachmentImage, formatBytes, type Attachment } from "../src/lib/attachments";

const att = (over: Partial<Attachment> = {}): Attachment => ({
  id: "a1", name: "notes.txt", size: 2048, source: "txt", text: "Remember to mention the migration.", truncated: false, ...over,
});

test("file sizes are shown in a readable form", () => {
  assert.equal(formatBytes(0), "0 B");
  assert.equal(formatBytes(812), "812 B");
  assert.equal(formatBytes(2048), "2.0 KB");
  assert.equal(formatBytes(45 * 1024), "45 KB");
  assert.equal(formatBytes(3.5 * 1024 * 1024), "3.5 MB");
});

test("text is capped at 12,000 characters and says so", () => {
  assert.equal(ATTACHMENT_MAX_CHARS, 12000);
  const short = capAttachmentText("  hello  ");
  assert.deepEqual(short, { text: "hello", truncated: false });
  const words = "word ".repeat(4000); // 20,000 characters
  const capped = capAttachmentText(words);
  assert.equal(capped.truncated, true);
  assert.ok(capped.text.length <= ATTACHMENT_MAX_CHARS);
  assert.ok(capped.text.endsWith("word"), "cuts at a word boundary");
  // A long run with no spaces is still cut at the cap.
  const solid = capAttachmentText("x".repeat(20000));
  assert.equal(solid.text.length, ATTACHMENT_MAX_CHARS);
  assert.equal(solid.truncated, true);
});

test("a text attachment is added to the prompt with its name and size", () => {
  const prompt = buildAttachmentPrompt("what should I say?", [att()]);
  assert.ok(prompt.startsWith("what should I say?\n\n"));
  assert.ok(prompt.includes("ATTACHED FILE: notes.txt (2.0 KB, txt)"));
  assert.ok(prompt.includes("Remember to mention the migration."));
  assert.ok(!prompt.includes("the rest of the file was left out"));
});

test("a truncated attachment says that the rest was left out", () => {
  const block = attachmentBlock(att({ truncated: true }));
  assert.ok(block.includes("longer than 12,000 characters"));
});

test("an image attachment is described, not pasted", () => {
  const block = attachmentBlock(att({ name: "diagram.png", source: "image", text: "", image: "data:image/jpeg;base64,AAA", size: 1024 * 1024 }));
  assert.ok(block.includes("ATTACHED FILE: diagram.png (1.0 MB, image)"));
  assert.ok(block.includes("image attached to this message"));
  assert.ok(!block.includes("base64"));
  const scan = attachmentBlock(att({ name: "scan.pdf", source: "pdf", text: "", image: "data:image/jpeg;base64,AAA", pages: 4 }));
  assert.ok(scan.includes("scan of 4 pages"));
});

test("a message with only attachments still has a question", () => {
  const prompt = buildAttachmentPrompt("   ", [att()]);
  assert.ok(prompt.startsWith("Summarise the attached file."));
  assert.equal(buildAttachmentPrompt("hi", []), "hi");
});

test("the first image attachment is the one sent with the message", () => {
  assert.equal(firstAttachmentImage([att()]), undefined);
  const img = att({ id: "i", source: "image", image: "data:image/jpeg;base64,BBB" });
  assert.equal(firstAttachmentImage([att(), img]), "data:image/jpeg;base64,BBB");
});
