import { useEffect, useMemo, useRef, useState } from "react";
import { highlightCode } from "./markdownCode";

export interface MarkdownCodeBlockProps {
  code: string;
  language: string;
}

type CopyFeedback = "idle" | "copied" | "failed";

/** Markdown 围栏代码块：语言标签、高亮与复制反馈。 */
export function MarkdownCodeBlock({
  code,
  language,
}: MarkdownCodeBlockProps) {
  const highlighted = useMemo(
    () => highlightCode(code, language),
    [code, language],
  );
  const [feedback, setFeedback] = useState<CopyFeedback>("idle");
  const timerRef = useRef<number | null>(null);

  useEffect(
    () => () => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
      }
    },
    [],
  );

  const copy = async (): Promise<void> => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
    }
    try {
      await navigator.clipboard.writeText(code);
      setFeedback("copied");
    } catch {
      setFeedback("failed");
    }
    timerRef.current = window.setTimeout(() => {
      setFeedback("idle");
    }, 1500);
  };

  return (
    <div className="markdown-code-block">
      <div className="markdown-code-toolbar">
        <span className="markdown-code-language">
          {highlighted.language || "代码"}
        </span>
        <button
          type="button"
          className="markdown-code-copy"
          onClick={() => {
            void copy();
          }}
        >
          {feedback === "copied"
            ? "已复制"
            : feedback === "failed"
              ? "复制失败"
              : "复制"}
        </button>
      </div>
      <pre>
        <code
          className={
            highlighted.language === ""
              ? "hljs"
              : `hljs language-${highlighted.language}`
          }
          dangerouslySetInnerHTML={{ __html: highlighted.html }}
        />
      </pre>
    </div>
  );
}
