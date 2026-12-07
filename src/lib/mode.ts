// Interview mode and regular-call mode.
//
// A regular call uses different prompts (talking points, no resume facts),
// different speaker labels and a different notes template. Everything that
// needs to know which one is running asks here, so a session saved before this
// existed simply reads as an interview.

import type { InterviewSession, Solution } from "../store/useStore";

export type SessionMode = "interview" | "call";

export function sessionMode(session: Pick<InterviewSession, "mode"> | null | undefined): SessionMode {
  return session?.mode === "call" ? "call" : "interview";
}

/** The other person on the line. */
export function otherSpeaker(mode: SessionMode): string {
  return mode === "call" ? "Caller" : "Interviewer";
}

/** The user. */
export function selfSpeaker(mode: SessionMode): string {
  return mode === "call" ? "Callee" : "You";
}

/** The mode a saved session was recorded in. */
export function recordMode(record: Pick<Solution, "mode"> | null | undefined): SessionMode {
  return record?.mode === "call" ? "call" : "interview";
}
