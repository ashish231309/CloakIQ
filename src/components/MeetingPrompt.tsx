// The in-app prompt shown when a meeting app starts or stops a call.
// It is an ordinary part of the overlay window (no native dialog), so it is
// covered by the same capture exclusion as everything else.

import React from "react";
import { useStore } from "../store/useStore";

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
        className="fixed top-3 left-1/2 -translate-x-1/2 z-[10000] flex items-center gap-3 px-4 py-3 rounded-2xl"
        style={{
          background: "linear-gradient(135deg, #0e0e14 0%, #14141c 100%)",
          border: "1px solid rgba(167,139,250,0.4)",
          boxShadow: "0 12px 40px rgba(0,0,0,0.6)",
          pointerEvents: "auto",
          maxWidth: "380px",
        }}
        onMouseEnter={() => window.cloakiq.enableMouse()}
      >
        <span className="text-[16px] shrink-0">📞</span>
        <div className="flex-1 min-w-0">
          <p className="text-[11px] font-extrabold text-white leading-tight">
            Meeting detected — start listening?
          </p>
          <p className="text-[10px] text-white/55 font-sans mt-1 leading-relaxed">
            {meeting.app} is on a call.
            {autoStartLive && !audioReady ? " Starting waits until the audio source is ready." : ""}
          </p>
          <div className="flex items-center gap-1.5 mt-2">
            <button
              data-testid="meeting-start"
              onClick={start}
              disabled={autoStartLive && !audioReady}
              className="px-2.5 py-1 rounded-lg text-[10px] font-bold text-white bg-violet-500/80 hover:bg-violet-500 disabled:opacity-50 transition-colors"
            >
              {autoStartLive && !audioReady ? "Waiting for audio…" : "Start listening"}
            </button>
            <button
              data-testid="meeting-dismiss"
              onClick={() => { setAutoStartLive(false); setMeeting(null); }}
              className="px-2.5 py-1 rounded-lg text-[10px] font-bold text-white/60 hover:text-white hover:bg-white/10 transition-colors"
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
        className="fixed top-3 left-1/2 -translate-x-1/2 z-[10000] flex items-center gap-3 px-4 py-3 rounded-2xl"
        style={{
          background: "linear-gradient(135deg, #0e0e14 0%, #14141c 100%)",
          border: "1px solid rgba(52,211,153,0.4)",
          boxShadow: "0 12px 40px rgba(0,0,0,0.6)",
          pointerEvents: "auto",
          maxWidth: "380px",
        }}
        onMouseEnter={() => window.cloakiq.enableMouse()}
      >
        <span className="text-[16px] shrink-0">📝</span>
        <div className="flex-1 min-w-0">
          <p className="text-[11px] font-extrabold text-white leading-tight">
            The {meetingEnded.app} meeting ended
          </p>
          <p className="text-[10px] text-white/55 font-sans mt-1 leading-relaxed">
            Stop listening and save the transcript and notes?
          </p>
          <div className="flex items-center gap-1.5 mt-2">
            <button
              data-testid="meeting-stop"
              onClick={() => { setMeetingEnded(null); setEndCallRequested(true); }}
              className="px-2.5 py-1 rounded-lg text-[10px] font-bold text-white bg-emerald-500/80 hover:bg-emerald-500 transition-colors"
            >
              Stop &amp; save notes
            </button>
            <button
              data-testid="meeting-keep"
              onClick={() => setMeetingEnded(null)}
              className="px-2.5 py-1 rounded-lg text-[10px] font-bold text-white/60 hover:text-white hover:bg-white/10 transition-colors"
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
