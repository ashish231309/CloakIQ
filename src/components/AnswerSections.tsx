// Renders an answer that came back with labelled sections (Key steps /
// Code / Explanation) as collapsible blocks. Each header toggles its body; all
// sections start open so the answer is readable at a glance, and the one still
// streaming stays open.

import React, { useState } from "react";
import { SolutionCard } from "./SolutionCard";
import { isSectionStreaming, type ParsedAnswer } from "../lib/answerSections";

export const AnswerSections: React.FC<{ parsed: ParsedAnswer; isStreaming: boolean }> = ({ parsed, isStreaming }) => {
  const [closed, setClosed] = useState<Record<number, boolean>>({});

  return (
    <div className="flex flex-col gap-2 px-3 py-3">
      {parsed.preamble && (
        <div className="border-b border-white/[0.05]">
          <SolutionCard content={parsed.preamble} />
        </div>
      )}
      {parsed.sections.map((section, i) => {
        const isOpen = !closed[i];
        const streaming = isSectionStreaming(parsed, i, isStreaming);
        return (
          <div key={`${section.title}-${i}`} data-testid="answer-section" className="rounded-xl overflow-hidden border border-white/[0.07]" style={{ background: "rgba(8,8,10,0.55)" }}>
            <button
              data-testid="answer-section-toggle"
              onClick={() => setClosed((prev) => ({ ...prev, [i]: !prev[i] }))}
              aria-expanded={isOpen}
              className="w-full flex items-center justify-between gap-2 px-3.5 py-2 text-left transition-colors hover:bg-white/[0.04]"
            >
              <span className="flex items-center gap-2">
                <span className="text-[10px] font-bold text-violet-300/90 uppercase tracking-widest font-sans">{section.title}</span>
                {streaming && <span className="w-1.5 h-1.5 bg-violet-400 rounded-full animate-pulse" />}
              </span>
              <span className="text-[10px] text-white/30 transition-transform" style={{ transform: isOpen ? "rotate(180deg)" : "none" }}>▼</span>
            </button>
            {isOpen && (
              <div className="border-t border-white/[0.05]">
                <SolutionCard content={section.body} isStreaming={streaming} />
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
};
