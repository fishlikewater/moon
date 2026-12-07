import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import MarkdownContent, { extractCodeBlock } from "./MarkdownContent";

describe("MarkdownContent", () => {
  it("渲染标题、表格与代码块", () => {
    const html = renderToStaticMarkup(
      <MarkdownContent
        text={[
          "# 结论",
          "",
          "| 项 | 值 |",
          "| --- | --- |",
          "| A | 1 |",
          "",
          "```ts",
          "const value = 1;",
          "```",
        ].join("\n")}
      />,
    );
    expect(html).toContain("<h1>结论</h1>");
    expect(html).toContain("<table>");
    expect(html).toContain("<code");
    expect(html).toContain("markdown-code-toolbar");
    expect(html).toContain("typescript");
  });

  it("围栏代码去末尾换行后交给高亮与复制", () => {
    expect(
      extractCodeBlock([
        createElement("code", { className: "language-ts" }, "const a = 1;\n"),
      ]),
    ).toEqual({ code: "const a = 1;", language: "ts" });
  });

  it("行内 code 不显示代码块工具栏", () => {
    const html = renderToStaticMarkup(
      <MarkdownContent text={"使用 `inline` 代码"} />,
    );
    expect(html).toContain("<code>inline</code>");
    expect(html).not.toContain("markdown-code-toolbar");
  });

  it("mermaid 围栏渲染图表占位而不是代码块", () => {
    const html = renderToStaticMarkup(
      <MarkdownContent text={"```mermaid\ngraph TD\nA-->B\n```"} />,
    );
    expect(html).toContain("markdown-mermaid-loading");
    expect(html).not.toContain("markdown-code-toolbar");
  });

  it("不执行原始 HTML 脚本", () => {
    const html = renderToStaticMarkup(
      <MarkdownContent text={"正常文本\n\n<script>alert(1)</script>"} />,
    );
    expect(html).not.toContain("<script>");
    expect(html).not.toContain("alert(1)");
    expect(html).toContain("正常文本");
  });

  it("渲染 Markdown 图片并固定隐私属性", () => {
    const html = renderToStaticMarkup(
      <MarkdownContent text={"![示意图](https://example.com/a.png)"} />,
    );
    expect(html).toContain("<img");
    expect(html).toContain('src="https://example.com/a.png"');
    expect(html).toContain('loading="lazy"');
    expect(html).toContain("no-referrer");
  });

  it("过滤 javascript 与 data 图片源", () => {
    const html = renderToStaticMarkup(
      <MarkdownContent
        text={
          "![a](javascript:alert(1))\n\n![b](data:image/png;base64,AAAA)"
        }
      />,
    );
    expect(html).not.toContain("<img");
  });

  it("剥离 javascript 与 data 协议的链接", () => {
    const html = renderToStaticMarkup(
      <MarkdownContent
        text={"[危险](javascript:alert(1))\n\n[数据](data:text/html,boom)"}
      />,
    );
    expect(html).not.toContain("javascript:");
    expect(html).not.toContain("data:text/html");
  });

  it("链接在新标签打开并带安全属性", () => {
    const html = renderToStaticMarkup(
      <MarkdownContent text={"[示例](https://example.com)"} />,
    );
    expect(html).toContain('href="https://example.com"');
    expect(html).toContain('target="_blank"');
    expect(html).toContain('rel="noopener noreferrer"');
  });

  it("moon-answer 合法文档渲染富回答", () => {
    const answer = JSON.stringify({
      version: 1,
      blocks: [
        { type: "stat", items: [{ label: "在线", value: "12" }] },
      ],
    });
    const html = renderToStaticMarkup(
      <MarkdownContent text={"```moon-answer\n" + answer + "\n```"} />,
    );

    expect(html).toContain("rich-answer-stat-item");
    expect(html).toContain("在线");
    expect(html).toContain("12");
    expect(html).not.toContain("markdown-code-toolbar");
  });

  it("moon-answer 非法文档回退原始代码块", () => {
    const raw = '{"version":1,"blocks":[]}';
    const html = renderToStaticMarkup(
      <MarkdownContent text={"```moon-answer\n" + raw + "\n```"} />,
    );

    expect(html).toContain("markdown-code-toolbar");
    expect(html).toContain("version");
    expect(html).toContain("blocks");
    expect(html).not.toContain("rich-answer-stat-item");
  });
});
