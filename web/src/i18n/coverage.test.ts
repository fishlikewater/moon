// @vitest-environment node
import { createRequire } from "node:module";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import messages from "./messages.en.json";

const require = createRequire(import.meta.url);
const { collectMessages, shouldTransform } = require("../../dev/i18n.cjs") as {
  collectMessages: (code: string, filename: string) => string[];
  shouldTransform: (filename: string) => boolean;
};

const SRC = fileURLToPath(new URL("..", import.meta.url));
const CJK = /[\u3400-\u9fff]/;
const PLACEHOLDER = /\{(\d+)\}/g;
const catalog = messages as Record<string, string>;

function placeholders(text: string): string {
  return [...text.matchAll(PLACEHOLDER)]
    .map((match) => match[1])
    .sort()
    .join(",");
}

function sourceFiles(dir: string): string[] {
  const files: string[] = [];
  for (const name of readdirSync(dir)) {
    const full = join(dir, name);
    if (statSync(full).isDirectory()) {
      files.push(...sourceFiles(full));
    } else if (shouldTransform(full)) {
      files.push(full);
    }
  }
  return files;
}

describe("英文文案目录", () => {
  const keys = new Set<string>();
  for (const file of sourceFiles(SRC)) {
    for (const key of collectMessages(readFileSync(file, "utf8"), file)) {
      keys.add(key);
    }
  }
  const extracted = [...keys].sort();

  it("覆盖源码中的全部中文键", () => {
    const missing = extracted.filter((key) => !(key in catalog));
    expect(missing).toEqual([]);
  });

  it("没有多余条目", () => {
    const extra = Object.keys(catalog).filter((key) => !keys.has(key));
    expect(extra).toEqual([]);
  });

  it("英文值非空、无中文且占位符一致", () => {
    const invalid: string[] = [];
    for (const [key, value] of Object.entries(catalog)) {
      if (value.trim() === "" || CJK.test(value)) {
        invalid.push(`bad value: ${key}`);
      }
      if (placeholders(key) !== placeholders(value)) {
        invalid.push(`placeholder mismatch: ${key}`);
      }
    }
    expect(invalid).toEqual([]);
  });

  it("英文值边界空白不超过键的边界空白", () => {
    const invalid = Object.entries(catalog)
      .filter(
        ([key, value]) =>
          (/^[ \t]/.test(value) && !/^[ \t]/.test(key)) ||
          (/[ \t]$/.test(value) && !/[ \t]$/.test(key)),
      )
      .map(([key]) => key);
    expect(invalid).toEqual([]);
  });
});
