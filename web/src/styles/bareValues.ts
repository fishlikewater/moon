import fs from "node:fs";
import path from "node:path";

const TRACKED_PROPERTIES = new Set([
  "font-size",
  "border-radius",
  "gap",
  "row-gap",
  "column-gap",
]);

const ALLOWED_VALUES = new Set([
  "0",
  "0px",
  "auto",
  "inherit",
  "initial",
  "unset",
  "none",
  "100%",
  "50%",
]);

const VALUE_FUNCTION = /(calc|min|max|clamp)\(/;
const LENGTH_OR_TIME = /\d(?:\.\d+)?(?:px|rem|em|ms|s)\b/;

function isTrackedProperty(property: string): boolean {
  return (
    TRACKED_PROPERTIES.has(property) ||
    /^border-(top|bottom)-(left|right)-radius$/.test(property) ||
    property.startsWith("padding") ||
    property.startsWith("margin") ||
    // transition* / animation*: 全部长写属性，而不只是主干与 -duration。
    property.startsWith("transition") ||
    property.startsWith("animation")
  );
}

function normalizeValue(value: string): string {
  return value.replace(/\s+/g, " ").trim();
}

export function shouldTrack(property: string, value: string): boolean {
  if (!isTrackedProperty(property) || property.startsWith("--")) {
    return false;
  }
  if (value.includes("var(") || ALLOWED_VALUES.has(value)) {
    return false;
  }
  if (VALUE_FUNCTION.test(value) || !LENGTH_OR_TIME.test(value)) {
    return false;
  }
  return true;
}

function cssFiles(dir: string): string[] {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const fullPath = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      return cssFiles(fullPath);
    }
    return entry.isFile() && entry.name.endsWith(".css") ? [fullPath] : [];
  });
}

/**
 * 收集样式目录中的存量裸值，返回 `相对路径|属性|值` 的排序数组。
 *
 * 自定义属性、含 var()/calc()/min()/max()/clamp() 的值、无单位值与
 * 0/auto 等语义值不计入；基线测试只阻止新增条目。
 */
export function collectBareValues(stylesDir: string): string[] {
  const keys: string[] = [];
  for (const file of cssFiles(stylesDir)) {
    const relative = path.relative(stylesDir, file).split(path.sep).join("/");
    const source = fs
      .readFileSync(file, "utf8")
      .replace(/\/\*[\s\S]*?\*\//g, "");
    for (const match of source.matchAll(/([a-z-]+)\s*:\s*([^;{}]+);/g)) {
      const property = match[1];
      const value = normalizeValue(match[2]);
      if (shouldTrack(property, value)) {
        keys.push(`${relative}|${property}|${value}`);
      }
    }
  }
  return [...new Set(keys)].sort();
}
