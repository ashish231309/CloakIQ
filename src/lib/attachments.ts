// Files attached to the in-call chat.
//
// The file is read on the device with the resume reader (PDF, DOCX, TXT and
// images), never uploaded anywhere else. What reaches the model is plain text
// (capped) or, for an image, the picture itself — sent the same way a
// screenshot is.

import { extractResume } from "./resume/extract";
import { ResumeError } from "./resume/types";

/** Text from an attachment is cut at this many characters. */
export const ATTACHMENT_MAX_CHARS = 12000;
/** The largest file that can be attached (the resume reader's limit). */
export const ATTACHMENT_MAX_BYTES = 10 * 1024 * 1024;
/** How many files can be attached to one message. */
export const ATTACHMENT_MAX_FILES = 3;

export type AttachmentSource = "pdf" | "docx" | "txt" | "image";

export interface Attachment {
  id: string;
  name: string;
  /** File size in bytes. */
  size: number;
  source: AttachmentSource;
  /** Extracted text, at most ATTACHMENT_MAX_CHARS long. Empty for an image. */
  text: string;
  /** A JPEG data URL for an image (or the first page of a scanned PDF). */
  image?: string;
  /** The file held more text than the cap allows. */
  truncated: boolean;
  /** How many pages the file has, when it is a scanned PDF. */
  pages?: number;
}

export class AttachmentError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "AttachmentError";
  }
}

export function formatBytes(bytes: number): string {
  const n = Math.max(0, bytes);
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(n < 10 * 1024 ? 1 : 0)} KB`;
  return `${(n / (1024 * 1024)).toFixed(1)} MB`;
}

/** Cuts text at the cap, at a line or word boundary where possible. */
export function capAttachmentText(text: string, max = ATTACHMENT_MAX_CHARS): { text: string; truncated: boolean } {
  const t = (text ?? "").trim();
  if (t.length <= max) return { text: t, truncated: false };
  const head = t.slice(0, max);
  const cut = Math.max(head.lastIndexOf("\n"), head.lastIndexOf(" "));
  return { text: (cut > max * 0.8 ? head.slice(0, cut) : head).trimEnd(), truncated: true };
}

/** The block that is added to the chat prompt for one attachment. */
export function attachmentBlock(a: Attachment): string {
  const what = a.source === "image" ? "image" : a.source;
  const header = `ATTACHED FILE: ${a.name} (${formatBytes(a.size)}, ${what})`;
  if (a.source === "image") {
    return `${header}\nThe file is the image attached to this message. Look at it to answer.`;
  }
  if (a.pages && a.pages > 1) {
    return `${header}\nThis is a scan of ${a.pages} pages; only the first page is attached as an image.`;
  }
  const tail = a.truncated ? "\n[… the rest of the file was left out: it is longer than 12,000 characters …]" : "";
  return `${header}\n${a.text}${tail}`;
}

/** The user's message with every attachment appended. */
export function buildAttachmentPrompt(question: string, attachments: Attachment[]): string {
  const q = (question ?? "").trim() || "Summarise the attached file.";
  if (!attachments.length) return q;
  return `${q}\n\n${attachments.map(attachmentBlock).join("\n\n")}`;
}

/** The image to send with the message, if any attachment has one. */
export function firstAttachmentImage(attachments: Attachment[]): string | undefined {
  return attachments.find((a) => !!a.image)?.image;
}

const MESSAGES: Record<string, string> = {
  unsupported_type: "That file type isn't supported. Attach a PDF, Word (.docx), text (.txt) or image (PNG, JPG, WebP).",
  too_large: "That file is larger than 10 MB. Attach a smaller copy.",
  empty: "That file is empty.",
  password: "This PDF is password-protected. Attach an unprotected copy.",
  corrupt: "We couldn't open that file — it looks damaged.",
  no_text: "We couldn't find any readable text in that file. If it is a scan, attach its pages as images.",
  timeout: "Reading that file took too long. Try a smaller or simpler file.",
  cancelled: "Cancelled.",
};

/**
 * Reads one file for the chat. Throws AttachmentError with a message that can
 * be shown as-is.
 */
export async function readAttachment(file: File, opts: { signal?: AbortSignal } = {}): Promise<Attachment> {
  if (file.size === 0) throw new AttachmentError(MESSAGES.empty);
  if (file.size > ATTACHMENT_MAX_BYTES) {
    throw new AttachmentError(`That file is ${formatBytes(file.size)} — the limit is 10 MB.`);
  }
  let extracted;
  try {
    // A one-line note is a fine attachment, so the resume reader's "is this
    // really a document?" threshold is lowered to almost nothing.
    extracted = await extractResume(file, { signal: opts.signal, minTextChars: 1 });
  } catch (err) {
    if (err instanceof ResumeError) throw new AttachmentError(MESSAGES[err.code] ?? err.message);
    throw new AttachmentError("We couldn't read that file.");
  }
  const id = `${file.name}-${file.size}-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
  if (extracted.kind === "images") {
    return {
      id,
      name: file.name,
      size: file.size,
      source: extracted.source === "pdf" ? "pdf" : "image",
      text: "",
      image: extracted.pages[0],
      truncated: false,
      pages: extracted.totalPages,
    };
  }
  const capped = capAttachmentText(extracted.text);
  return {
    id,
    name: file.name,
    size: file.size,
    source: extracted.source as AttachmentSource,
    text: capped.text,
    truncated: capped.truncated || extracted.truncated,
  };
}
