import hljs from "highlight.js/lib/core";
import bash from "highlight.js/lib/languages/bash";
import css from "highlight.js/lib/languages/css";
import diff from "highlight.js/lib/languages/diff";
import go from "highlight.js/lib/languages/go";
import java from "highlight.js/lib/languages/java";
import javascript from "highlight.js/lib/languages/javascript";
import json from "highlight.js/lib/languages/json";
import markdown from "highlight.js/lib/languages/markdown";
import python from "highlight.js/lib/languages/python";
import rust from "highlight.js/lib/languages/rust";
import sql from "highlight.js/lib/languages/sql";
import typescript from "highlight.js/lib/languages/typescript";
import xml from "highlight.js/lib/languages/xml";
import yaml from "highlight.js/lib/languages/yaml";

hljs.registerLanguage("bash", bash);
hljs.registerLanguage("css", css);
hljs.registerLanguage("diff", diff);
hljs.registerLanguage("go", go);
hljs.registerLanguage("java", java);
hljs.registerLanguage("javascript", javascript);
hljs.registerLanguage("json", json);
hljs.registerLanguage("markdown", markdown);
hljs.registerLanguage("python", python);
hljs.registerLanguage("rust", rust);
hljs.registerLanguage("sql", sql);
hljs.registerLanguage("typescript", typescript);
hljs.registerLanguage("xml", xml);
hljs.registerLanguage("yaml", yaml);

/** 围栏语言标签的别名；只归一已注册的语言。 */
const LANGUAGE_ALIASES: Record<string, string> = {
  ts: "typescript",
  tsx: "typescript",
  js: "javascript",
  jsx: "javascript",
  sh: "bash",
  shell: "bash",
  zsh: "bash",
  html: "xml",
  htm: "xml",
  md: "markdown",
  yml: "yaml",
};

/** 规范化围栏语言：小写、去 `language-` 前缀并按别名归一。 */
export function normalizeCodeLanguage(raw: string): string {
  const normalized = raw
    .trim()
    .toLowerCase()
    .replace(/^language-/, "");
  return LANGUAGE_ALIASES[normalized] ?? normalized;
}

/** 转义纯文本代码，未知语言与空语言走这条路径。 */
export function escapeCodeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

export interface HighlightedCode {
  html: string;
  language: string;
}

/**
 * 高亮代码；未注册语言只转义，不调用 `highlightAuto`，避免误判与开销。
 *
 * 返回值直接用于 `dangerouslySetInnerHTML`：要么是 highlight.js 生成的
 * 转义 token，要么是 `escapeCodeHtml` 的纯文本。
 */
export function highlightCode(
  code: string,
  rawLanguage: string,
): HighlightedCode {
  const language = normalizeCodeLanguage(rawLanguage);
  if (language !== "" && hljs.getLanguage(language)) {
    return {
      html: hljs.highlight(code, { language, ignoreIllegals: true }).value,
      language,
    };
  }
  return { html: escapeCodeHtml(code), language: "" };
}
