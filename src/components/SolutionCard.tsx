import React, { useMemo } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import rehypeRaw from "rehype-raw";
import { motion } from "framer-motion";
import { Prism as SyntaxHighlighter } from "react-syntax-highlighter";
import { oneDark } from "react-syntax-highlighter/dist/esm/styles/prism";
import { ACCENT } from "../lib/theme";

interface SolutionCardProps {
  content: string;
  isStreaming?: boolean;
}

export const SolutionCard: React.FC<SolutionCardProps> = ({
  content,
  isStreaming,
}) => {
  const [copiedBlock, setCopiedBlock] = React.useState<string | null>(null);

  const copyToClipboard = async (text: string, id: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedBlock(id);
      setTimeout(() => setCopiedBlock(null), 2000);
    } catch {
      /* clipboard access may be denied */
    }
  };

  const components = useMemo(
    () => ({
      code({
        className,
        children,
        ...props
      }: React.HTMLAttributes<HTMLElement> & { inline?: boolean }) {
        const match = /language-(\w+)/.exec(className || "");
        const codeString = String(children).replace(/\n$/, "");
        const blockId = `code-${codeString.slice(0, 20)}`;

        if (match) {
          if (isStreaming) {
            return (
              <div className="relative group my-3 rounded-[16px] overflow-hidden border border-white/[0.08]">
                <div className="flex items-center justify-between px-4 py-2 border-b border-white/[0.06]" style={{ background: "rgba(12,12,18,0.8)" }}>
                  <span className="text-[10px] font-bold uppercase tracking-wider" style={{ color: ACCENT }}>
                    {match[1]}
                  </span>
                </div>
                <div className="p-4 overflow-x-auto" style={{ background: "#0c0c0e", fontSize: "0.92em", lineHeight: "1.7", fontFamily: "var(--font-mono)" }}>
                  <pre className="m-0 text-white/85 whitespace-pre">{codeString}</pre>
                </div>
              </div>
            );
          }

          return (
            <div className="relative group my-3 rounded-xl overflow-hidden border border-white/[0.08]">
              <div className="flex items-center justify-between px-4 py-2 border-b border-white/[0.06]" style={{ background: "rgba(14,14,20,0.85)" }}>
                <span className="text-[10px] font-bold uppercase tracking-wider" style={{ color: ACCENT }}>
                  {match[1]}
                </span>
                <button
                  onClick={() => copyToClipboard(codeString, blockId)}
                  className="text-[10px] font-medium text-white/40 hover:text-white/85 transition-colors px-2 py-1 rounded-full hover:bg-white/[0.06]"
                >
                  {copiedBlock === blockId ? "✓ Copied" : "Copy"}
                </button>
              </div>
              <SyntaxHighlighter
                style={oneDark}
                language={match[1]}
                PreTag="div"
                customStyle={{
                  margin: 0,
                  borderRadius: 0,
                  background: "#0c0c0e",
                  // Relative, so a code block scales with the answer size.
                  fontSize: "0.92em",
                  lineHeight: "1.7",
                  fontFamily: "var(--font-mono)",
                }}
              >
                {codeString}
              </SyntaxHighlighter>
            </div>
          );
        }

        return (
          <code
            className="px-2 py-0.5 rounded-md text-[12px] font-semibold"
            style={{ background: "rgba(255,255,255,0.06)", border: "0.5px solid rgba(255,255,255,0.12)", color: "rgba(255,255,255,0.9)", fontFamily: "var(--font-mono)", userSelect: "text", WebkitUserSelect: "text" } as React.CSSProperties}
            {...props}
          >
            {children}
          </code>
        );
      },
      h1: ({
        children,
        ...props
      }: React.HTMLAttributes<HTMLHeadingElement>) => (
        <h1
          className="text-[17px] font-black text-white mt-4 mb-2 flex items-center gap-2"
          style={{ fontFamily: "var(--font-sans)", userSelect: "text", WebkitUserSelect: "text" } as React.CSSProperties}
          {...props}
        >
          <span className="w-1.5 h-4 rounded-full inline-block" style={{ background: ACCENT }} />
          {children}
        </h1>
      ),
      h2: ({
        children,
        ...props
      }: React.HTMLAttributes<HTMLHeadingElement>) => (
        <h2
          className="text-[15px] font-bold text-white/95 mt-3.5 mb-2 flex items-center gap-2"
          style={{ fontFamily: "var(--font-sans)", userSelect: "text", WebkitUserSelect: "text" } as React.CSSProperties}
          {...props}
        >
          <span className="w-1 h-3.5 rounded-full inline-block" style={{ background: ACCENT }} />
          {children}
        </h2>
      ),
      h3: ({
        children,
        ...props
      }: React.HTMLAttributes<HTMLHeadingElement>) => (
        <h3
          className="text-[14px] font-semibold text-white/90 mt-3 mb-1.5"
          style={{ fontFamily: "var(--font-sans)", userSelect: "text", WebkitUserSelect: "text" } as React.CSSProperties}
          {...props}
        >
          {children}
        </h3>
      ),
      p: ({
        children,
        ...props
      }: React.HTMLAttributes<HTMLParagraphElement>) => (
        <p className="text-[13px] text-white/80 leading-relaxed mb-3 font-sans" style={{ fontFamily: "var(--font-sans)", userSelect: "text", WebkitUserSelect: "text" } as React.CSSProperties} {...props}>
          {children}
        </p>
      ),
      blockquote: ({ children, ...props }: React.HTMLAttributes<HTMLElement>) => (
        <blockquote
          className="px-4 py-2.5 rounded-r-[16px] my-3 [&>p]:text-white/90 [&>p]:font-normal [&>p]:mb-0 [&>p>strong]:font-bold"
          style={{ fontFamily: "var(--font-sans)", userSelect: "text", WebkitUserSelect: "text", borderLeft: `2px solid ${ACCENT}`, background: "rgba(255,255,255,0.04)" } as React.CSSProperties}
          {...props}
        >
          {children}
        </blockquote>
      ),
      ul: ({ children, ...props }: React.HTMLAttributes<HTMLUListElement>) => (
        <ul
          className="list-none text-[13px] text-white/80 space-y-1.5 mb-3 ml-0 font-sans"
          style={{ fontFamily: "var(--font-sans)", userSelect: "text", WebkitUserSelect: "text" } as React.CSSProperties}
          {...props}
        >
          {children}
        </ul>
      ),
      ol: ({ children, ...props }: React.HTMLAttributes<HTMLOListElement>) => (
        <ol
          className="list-none text-[13px] text-white/80 space-y-1.5 mb-3 ml-0 font-sans"
          style={{ fontFamily: "var(--font-sans)", userSelect: "text", WebkitUserSelect: "text" } as React.CSSProperties}
          {...props}
        >
          {children}
        </ol>
      ),
      li: ({ children, ...props }: React.HTMLAttributes<HTMLLIElement>) => (
        <li className="answer-bullet text-[13px] text-white/80 flex items-start gap-2" style={{ fontFamily: "var(--font-sans)", userSelect: "text", WebkitUserSelect: "text" } as React.CSSProperties} {...props}>
          <span>{children}</span>
        </li>
      ),
      strong: ({ children, ...props }: React.HTMLAttributes<HTMLElement>) => (
        <strong className="font-semibold text-white" style={{ userSelect: "text", WebkitUserSelect: "text" } as React.CSSProperties} {...props}>
          {children}
        </strong>
      ),
    }),
    [copiedBlock, isStreaming],
  );

  if (!content) return null;

  return (
    <motion.div
      initial={{ opacity: 0, y: 6 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ duration: 0.25, ease: "easeOut" }}
      className="relative px-5 py-4"
      style={{ userSelect: "text", WebkitUserSelect: "text", fontFamily: "var(--font-sans)" } as React.CSSProperties}
    >
      <div className="prose prose-invert prose-sm max-w-none" style={{ userSelect: "text", WebkitUserSelect: "text" } as React.CSSProperties}>
        <ReactMarkdown
          remarkPlugins={[remarkGfm]}
          rehypePlugins={[rehypeRaw]}
          components={components as any}
        >
          {content + (isStreaming ? " <span class=\"animate-pulse ml-1 inline-block font-black\" style=\"color: var(--accent)\">▍</span>" : "")}
        </ReactMarkdown>
      </div>

      {!isStreaming && content && (
        <div className="mt-4 pt-3 border-t border-white/[0.06] flex justify-end">
          <button
            onClick={() => copyToClipboard(content, "full")}
            className="text-[11px] font-semibold text-white/40 hover:text-white/85 transition-colors px-3 py-1.5 rounded-full hover:bg-white/[0.06]"
          >
            {copiedBlock === "full" ? "✓ Copied All" : "📋 Copy All"}
          </button>
        </div>
      )}
    </motion.div>
  );
};
