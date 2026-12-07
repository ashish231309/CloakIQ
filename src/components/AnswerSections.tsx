// Renders an answer that came back with labelled sections (Key steps /
// Code / Explanation) as collapsible blocks. Each header toggles its body; all
// sections start open so the answer is readable at a glance, and the one still
// streaming stays open.

import React, { useState } from "react";
import { SolutionCard } from "./SolutionCard";
import { isSectionStreaming, type ParsedAnswer } from "../lib/answerSections";
import { ACCENT } from "../lib/theme";

export const AnswerSections: React.FC<{ parsed: ParsedAnswer; isStreaming: boolean }> = ({ parsed, isStreaming }) => {
  const [closed, setClosed] = useState<Record<number, boolean>>({});

  return (
    <div className="flex flex-col gap-2 px-3 py-3">
      {parsed.preamble && (
        <div className="" style={{ borderBottom: "0.5px solid rgba(255,255,255,0.08)" }}>
          <SolutionCard content={parsed.preamble} />
        </div>
      )}
      {parsed.sections.map((section, i) => {
        const isOpen = !closed[i];
        const streaming = isSectionStreaming(parsed, i, isStreaming);
        return (
          <div key={`${section.title}-${i}`} data-testid="answer-section" className="rounded-[16px] overflow-hidden" style={{ border: "0.5px solid rgba(255,255,255,0.08)", background: "rgba(255,255,255,0.02)" }}>
            <button
              data-testid="answer-section-toggle"
              onClick={() => setClosed((prev) => ({ ...prev, [i]: !prev[i] }))}
              aria-expanded={isOpen}
              className="w-full flex items-center justify-between gap-2 px-3.5 py-2 text-left transition-colors hover:bg-white/[0.04]"
            >
              <span className="flex items-center gap-2">
                <span className="text-[10px] font-bold uppercase tracking-widest" style={{ color: ACCENT }}>{section.title}</span>
                {streaming && <span className="w-1.5 h-1.5 rounded-full animate-pulse" style={{ background: ACCENT }} />}
              </span>
              <span className="text-[10px] text-white/30 transition-transform" style={{ transform: isOpen ? "rotate(180deg)" : "none" }}>▼</span>
            </button>
            {isOpen && (
              <div style={{ borderTop: "0.5px solid rgba(255,255,255,0.08)" }}>
                <SolutionCard content={section.body} isStreaming={streaming} />
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
};
