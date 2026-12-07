import { describe, expect, it } from "vitest";
import {
  escapeCodeHtml,
  highlightCode,
  normalizeCodeLanguage,
} from "./markdownCode";

describe("normalizeCodeLanguage", () => {
  it("归一小写、前缀与常用别名", () => {
    expect(normalizeCodeLanguage(" TS ")).toBe("typescript");
    expect(normalizeCodeLanguage("tsx")).toBe("typescript");
    expect(normalizeCodeLanguage("language-js")).toBe("javascript");
    expect(normalizeCodeLanguage("jsx")).toBe("javascript");
    expect(normalizeCodeLanguage("sh")).toBe("bash");
    expect(normalizeCodeLanguage("shell")).toBe("bash");
    expect(normalizeCodeLanguage("html")).toBe("xml");
    expect(normalizeCodeLanguage("md")).toBe("markdown");
    expect(normalizeCodeLanguage("yml")).toBe("yaml");
  });

  it("未知与空语言保持原样或返回空串", () => {
    expect(normalizeCodeLanguage("foo")).toBe("foo");
    expect(normalizeCodeLanguage("")).toBe("");
    expect(normalizeCodeLanguage("   ")).toBe("");
  });
});

describe("escapeCodeHtml", () => {
  it("转义全部 HTML 敏感字符", () => {
    expect(escapeCodeHtml(`<script>&"'`)).toBe(
      "&lt;script&gt;&amp;&quot;&#39;",
    );
  });
});

describe("highlightCode", () => {
  it("已注册语言输出 token span 并返回归一语言", () => {
    const result = highlightCode("const value: number = 1;", "ts");
    expect(result.language).toBe("typescript");
    expect(result.html).toContain("hljs-");
    expect(result.html).toContain("value");
  });

  it("未注册语言转义为纯文本", () => {
    const result = highlightCode("<script>alert(1)</script>", "unknown");
    expect(result.language).toBe("");
    expect(result.html).toBe(
      "&lt;script&gt;alert(1)&lt;/script&gt;",
    );
    expect(result.html).not.toContain("<script>");
  });

  it("空语言只转义", () => {
    const result = highlightCode("a < b && c > d", "");
    expect(result.language).toBe("");
    expect(result.html).toBe("a &lt; b &amp;&amp; c &gt; d");
  });
});
