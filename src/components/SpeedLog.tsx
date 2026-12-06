// Diagnostics: the last 50 answer calls with their timings.
//
// Shown in Settings → More → Speed log. Everything here is measured, nothing
// is estimated; a failed call is listed too so a pattern of failures is
// visible instead of only being felt.

import React, { useEffect, useState } from "react";
import { clearLatencyLog, formatSeconds, getLatencyLog, medianFirstToken, subscribeLatency } from "../lib/latency";
import type { LatencyRecord } from "../store/useStore";

const INK = "#15162b";
const SUBTLE = "#6b7280";
const FAINT = "#9ca3af";
const BORDER = "#e8e8ee";
const GREEN = "#16a34a";
const AMBER = "#b45309";
const RED = "#dc2626";

const KIND_LABEL: Record<LatencyRecord["kind"], string> = {
  live: "Live",
  screen: "Screen",
  "follow-up": "Follow-up",
  chat: "Chat",
};

function clock(ts: number): string {
  try {
    return new Date(ts).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
  } catch {
    return "";
  }
}

function reasonColor(reason: string): string {
  if (reason === "ok") return GREEN;
  if (reason === "failed") return RED;
  return AMBER;
}

export const SpeedLog: React.FC = () => {
  const [records, setRecords] = useState<LatencyRecord[]>(() => getLatencyLog());
  useEffect(() => subscribeLatency(() => setRecords(getLatencyLog())), []);
  const median = medianFirstToken(records);

  return (
    <div className="rounded-2xl px-3.5 py-3" style={{ background: "#f7f7fa", border: `1px solid ${BORDER}` }}>
      <div className="flex items-center justify-between gap-2">
        <span className="text-[11px] font-bold" style={{ color: INK }}>⚡ Speed log</span>
        <span className="text-[10px] font-bold font-mono" style={{ color: median === null ? FAINT : INK }}>
          Median first word {formatSeconds(median)}
        </span>
      </div>
      <p className="text-[9.5px] font-medium leading-snug mt-1" style={{ color: FAINT }}>
        The last {records.length} answer calls: time from request to first word, who answered, and why it switched.
      </p>

      {records.length === 0 ? (
        <p className="text-[10px] font-medium mt-2.5" style={{ color: SUBTLE }}>No answers yet — ask something and it will show up here.</p>
      ) : (
        <>
          <div className="mt-2.5 flex flex-col gap-1 max-h-[190px] overflow-y-auto pr-0.5" style={{ scrollbarWidth: "thin" }}>
            {records.map((r) => (
              <div key={r.id} className="flex items-center gap-1.5 text-[9.5px] font-mono leading-tight">
                <span className="shrink-0" style={{ color: FAINT }}>{clock(r.requestAt)}</span>
                <span className="shrink-0 w-[52px] font-sans font-bold" style={{ color: SUBTLE }}>{KIND_LABEL[r.kind]}</span>
                <span className="shrink-0 w-[44px] font-bold" style={{ color: r.firstTokenMs === null ? RED : INK }}>
                  {formatSeconds(r.firstTokenMs)}
                </span>
                <span className="truncate flex-1" style={{ color: SUBTLE }} title={`${r.provider} · ${r.model}`}>
                  {r.provider || "—"}
                  {r.model ? ` · ${r.model}` : ""}
                </span>
                <span className="shrink-0 font-sans font-bold" style={{ color: reasonColor(r.reason) }}>{r.reason}</span>
              </div>
            ))}
          </div>
          <button
            onClick={() => clearLatencyLog()}
            className="mt-2 text-[9.5px] font-bold px-2.5 py-1 rounded-lg transition-colors"
            style={{ background: "#fff", border: `1px solid ${BORDER}`, color: SUBTLE }}
          >
            Clear log
          </button>
        </>
      )}
    </div>
  );
};
