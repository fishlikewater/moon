import { useEffect, useId, useRef, useState } from "react";
import { THEME_CHANGE_EVENT } from "../useTheme";
import { MarkdownCodeBlock } from "./MarkdownCodeBlock";

type MermaidState =
  | { status: "loading" }
  | { status: "ready"; svg: string }
  | { status: "error" };

/**
 * Mermaid 图表：按当前主题动态加载渲染，失败时回退到可复制的源码块。
 *
 * `securityLevel: "strict"` 是 mermaid 的默认安全模式，渲染结果只来自
 * mermaid 生成的 SVG；源码不会作为 HTML 插入。
 */
export function MermaidDiagram({ code }: { code: string }) {
  const reactId = useId();
  const requestRef = useRef(0);
  const [state, setState] = useState<MermaidState>({ status: "loading" });

  useEffect(() => {
    let cancelled = false;

    const render = async (): Promise<void> => {
      const request = requestRef.current + 1;
      requestRef.current = request;
      setState({ status: "loading" });
      try {
        const mermaid = (await import("mermaid")).default;
        const appearance = document.documentElement.dataset.theme;
        const theme = appearance === "dark" || appearance === "midnight" ? "dark" : "default";
        mermaid.initialize({
          startOnLoad: false,
          securityLevel: "strict",
          theme,
        });
        const id = `mermaid-${reactId.replace(/[^a-zA-Z0-9_-]/g, "")}-${request}`;
        const { svg } = await mermaid.render(id, code);
        if (!cancelled && request === requestRef.current) {
          setState({ status: "ready", svg });
        }
      } catch {
        if (!cancelled && request === requestRef.current) {
          setState({ status: "error" });
        }
      }
    };

    void render();
    const onThemeChange = (): void => {
      void render();
    };
    window.addEventListener(THEME_CHANGE_EVENT, onThemeChange);
    return () => {
      cancelled = true;
      window.removeEventListener(THEME_CHANGE_EVENT, onThemeChange);
    };
  }, [code, reactId]);

  if (state.status === "loading") {
    return (
      <div className="markdown-mermaid-loading" role="status">
        正在渲染图表…
      </div>
    );
  }

  if (state.status === "error") {
    return (
      <div className="markdown-mermaid-error-wrap">
        <p className="markdown-mermaid-error" role="alert">
          图表渲染失败，已显示源码。
        </p>
        <MarkdownCodeBlock code={code} language="mermaid" />
      </div>
    );
  }

  return (
    <div
      className="markdown-mermaid"
      dangerouslySetInnerHTML={{ __html: state.svg }}
    />
  );
}
