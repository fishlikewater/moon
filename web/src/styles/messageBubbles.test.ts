// @vitest-environment node
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const stylesDir = path.dirname(fileURLToPath(import.meta.url));

interface CssRule {
  file: string;
  selector: string;
  declarations: Array<[string, string]>;
}

function importedCssFiles(): string[] {
  const index = fs.readFileSync(path.join(stylesDir, "index.css"), "utf8");
  return [...index.matchAll(/@import\s+["']([^"']+)["']\s*;/g)].map((match) =>
    path.resolve(stylesDir, match[1]),
  );
}

function collectRules(): CssRule[] {
  const rules: CssRule[] = [];
  for (const fullPath of importedCssFiles()) {
    const file = path.relative(stylesDir, fullPath).split(path.sep).join("/");
    const css = fs
      .readFileSync(fullPath, "utf8")
      .replace(/\/\*[\s\S]*?\*\//g, "");
    for (const match of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
      const selector = match[1]!.trim();
      if (selector.startsWith("@")) {
        continue;
      }
      const declarations: Array<[string, string]> = [];
      for (const chunk of match[2]!.split(";")) {
        const colon = chunk.indexOf(":");
        if (colon < 0) {
          continue;
        }
        declarations.push([
          chunk.slice(0, colon).trim().toLowerCase(),
          chunk.slice(colon + 1).trim(),
        ]);
      }
      if (declarations.length > 0) {
        rules.push({ file, selector, declarations });
      }
    }
  }
  return rules;
}

function isMessageContentSelector(selector: string): boolean {
  return selector.split(",").some((part) => {
    const trimmed = part.trim();
    if (trimmed.includes(".msg-content")) {
      return true;
    }
    const tokens = trimmed.split(/\s*>\s*|\s+/).filter(Boolean);
    const target = tokens.at(-1);
    if (target === undefined || !/^\.markdown-body(?![\w-])/.test(target)) {
      return false;
    }
    return tokens
      .slice(0, -1)
      .some((token) => /\.msg(?:$|[.-])/.test(token));
  });
}

function isBubbleProperty(property: string): boolean {
  return (
    property.startsWith("background") ||
    property.startsWith("border") ||
    property.startsWith("box-shadow")
  );
}

describe("消息内容无气泡样式契约", () => {
  it("消息内容规则不设置背景、边框、圆角或阴影", () => {
    const contentRules = collectRules().filter((rule) =>
      isMessageContentSelector(rule.selector),
    );
    expect(contentRules.length).toBeGreaterThan(0);

    const violations = contentRules.flatMap((rule) =>
      rule.declarations
        .filter(([property]) => isBubbleProperty(property))
        .map(
          ([property, value]) =>
            `${rule.file} :: ${rule.selector} -> ${property}: ${value}`,
        ),
    );
    expect(violations).toEqual([]);
  });

  it("失败正文保留危险色以区分状态", () => {
    const failedRules = collectRules().filter(
      (rule) =>
        rule.selector.includes(".msg-failed") &&
        rule.selector.includes(".msg-content"),
    );
    const color = failedRules
      .flatMap((rule) => rule.declarations)
      .find(([property]) => property === "color");
    expect(color?.[1]).toBe("var(--color-danger-strong)");
  });

  it("长消息折叠渐隐使用聊天面板表面色", () => {
    const fadeRules = collectRules().filter(
      (rule) => rule.selector === ".msg-markdown.is-collapsed::after",
    );
    const background = fadeRules
      .flatMap((rule) => rule.declarations)
      .find(([property]) => property === "background");
    expect(background?.[1]).toContain("var(--color-surface)");
    expect(background?.[1]).not.toContain("var(--color-surface-muted)");
  });
});
