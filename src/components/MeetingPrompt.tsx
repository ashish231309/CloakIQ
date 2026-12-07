// The in-app prompt shown when a meeting app starts or stops a call.
// It is an ordinary part of the overlay window (no native dialog), so it is
// covered by the same capture exclusion as everything else.

import React from "react";
import { useStore } from "../store/useStore";
import { ACCENT, HAIRLINE, ON_ACCENT, RED, RED_BORDER, RED_SOFT, TEXT, TEXT_2, TEXT_3 } from "../lib/theme";

const panel = {
  background: "#18181b",
  border: `0.5px solid ${HAIRLINE}`,
  pointerEvents: "auto",
  maxWidth: "380px",
} as const;
const secondary = "px-3 h-7 rounded-full text-[11px] font-medium transition-colors";
const secondaryStyle = { color: TEXT_2, border: `0.5px solid ${HAIRLINE}` } as const;

export const MeetingPrompt: React.FC = () => {
  const {
    meeting, setMeeting, meetingEnded, setMeetingEnded,
    audioReady, autoStartLive, setAutoStartLive,
    isLive, setAppScreen, setEndCallRequested,
  } = useStore();

  // A detected meeting that is already being listened to needs no prompt.
  if (meeting && !isLive) {
    const start = () => {
      setAutoStartLive(true);
      setAppScreen("interview");
    };
    return (
      <div
        data-testid="meeting-prompt"
        data-kind="detected"
        className="fixed top-3 left-1/2 -translate-x-1/2 z-[10000] flex items-center gap-3 px-4 py-3 rounded-[20px]"
        style={panel}
        onMouseEnter={() => window.cloakiq.enableMouse()}
      >
        <span className="text-[16px] shrink-0">📞</span>
        <div className="flex-1 min-w-0">
          <p className="text-[12px] font-semibold leading-tight" style={{ color: TEXT }}>
            Meeting detected — start listening?
          </p>
          <p className="text-[11px] mt-1 leading-relaxed" style={{ color: TEXT_2 }}>
            {meeting.app} is on a call.
            {autoStartLive && !audioReady ? " Starting waits until the audio source is ready." : ""}
          </p>
          <div className="flex items-center gap-1.5 mt-2">
            <button
              data-testid="meeting-start"
              onClick={start}
              disabled={autoStartLive && !audioReady}
              className="px-3 h-7 rounded-full text-[11px] font-semibold disabled:opacity-50 transition-colors"
              style={{ background: ACCENT, color: ON_ACCENT }}
            >
              {autoStartLive && !audioReady ? "Waiting for audio…" : "Start listening"}
            </button>
            <button
              data-testid="meeting-dismiss"
              onClick={() => { setAutoStartLive(false); setMeeting(null); }}
              className={secondary}
              style={secondaryStyle}
            >
              Not now
            </button>
          </div>
        </div>
      </div>
    );
  }

  // The meeting app stopped while CloakIQ was still listening.
  if (meetingEnded && isLive) {
    return (
      <div
        data-testid="meeting-prompt"
        data-kind="ended"
        className="fixed top-3 left-1/2 -translate-x-1/2 z-[10000] flex items-center gap-3 px-4 py-3 rounded-[20px]"
        style={panel}
        onMouseEnter={() => window.cloakiq.enableMouse()}
      >
        <span className="text-[16px] shrink-0">📝</span>
        <div className="flex-1 min-w-0">
          <p className="text-[12px] font-semibold leading-tight" style={{ color: TEXT }}>
            The {meetingEnded.app} meeting ended
          </p>
          <p className="text-[11px] mt-1 leading-relaxed" style={{ color: TEXT_2 }}>
            Stop listening and save the transcript and notes?
          </p>
          <div className="flex items-center gap-1.5 mt-2">
            <button
              data-testid="meeting-stop"
              onClick={() => { setMeetingEnded(null); setEndCallRequested(true); }}
              className="px-3 h-7 rounded-full text-[11px] font-semibold transition-colors"
              style={{ background: RED_SOFT, color: RED, border: `0.5px solid ${RED_BORDER}` }}
            >
              Stop &amp; save notes
            </button>
            <button
              data-testid="meeting-keep"
              onClick={() => setMeetingEnded(null)}
              className={secondary}
              style={secondaryStyle}
            >
              Keep listening
            </button>
          </div>
        </div>
      </div>
    );
  }

  return null;
};
