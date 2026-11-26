// @vitest-environment node
import { createRequire } from "node:module";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const require = createRequire(import.meta.url);
const {
  collectMessages,
  shouldTransform,
  transformSource,
} = require("../../dev/i18n.cjs") as {
  collectMessages: (code: string, filename: string) => string[];
  shouldTransform: (filename: string) => boolean;
  transformSource: (
    code: string,
    filename: string,
  ) => { code: string; changed: boolean; keys: string[] };
};
const babel = require("@babel/core") as {
  parseSync: (code: string, options: object) => unknown;
  traverse: (ast: unknown, visitors: Record<string, unknown>) => void;
};

const ROOT = "E:/Projects/moon/web/src";
const SRC = fileURLToPath(new URL("..", import.meta.url));

function transform(code: string, file = `${ROOT}/sample.tsx`) {
  return transformSource(code, file);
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

function parse(code: string, file: string) {
  return babel.parseSync(code, {
    filename: file,
    configFile: false,
    babelrc: false,
    parserOpts: { sourceType: "module", plugins: ["jsx", "typescript"] },
  });
}

/** 与转换器相同的 JSX 文本清洗规则，作为对照基线。 */
function cleanJsxText(value: string): string {
  const lines = value.split(/\r\n|\n|\r/);
  let lastNonEmptyLine = 0;
  for (let index = 0; index < lines.length; index += 1) {
    if (/[^ \t]/.test(lines[index])) {
      lastNonEmptyLine = index;
    }
  }
  let text = "";
  for (let index = 0; index < lines.length; index += 1) {
    let line = lines[index].replace(/\t/g, " ");
    if (index !== 0) {
      line = line.replace(/^ +/, "");
    }
    if (index !== lines.length - 1) {
      line = line.replace(/ +$/, "");
    }
    if (!line) {
      continue;
    }
    if (index !== lastNonEmptyLine) {
      line += " ";
    }
    text += line;
  }
  return text;
}

type AnyNode = {
  type: string;
  value?: string | { cooked?: string | null };
  quasis?: AnyNode[];
  expressions?: AnyNode[];
  children?: AnyNode[];
  arguments?: AnyNode[];
  callee?: AnyNode;
  name?: string;
  loc?: { start: { line: number } };
  expression?: AnyNode;
};

function renderArgument(node: AnyNode | undefined): string {
  if (!node) {
    return "@";
  }
  if (node.type === "StringLiteral") {
    return typeof node.value === "string" ? node.value : "";
  }
  if (node.type === "TemplateLiteral") {
    let text = "";
    node.quasis?.forEach((quasi, index) => {
      text +=
        typeof quasi.value === "string" ? quasi.value : quasi.value?.cooked ?? "";
      if (index < (node.expressions?.length ?? 0)) {
        text += "@";
      }
    });
    return text;
  }
  return "@";
}

function renderCall(node: AnyNode): string {
  const key = renderArgument(node.arguments?.[0]);
  return key.replace(/\{(\d+)\}/g, (match, index: string) => {
    const argument = node.arguments?.[Number(index) + 1];
    return argument === undefined ? "@" : renderArgument(argument);
  });
}

function renderChildren(children: AnyNode[]): string {
  let text = "";
  for (const child of children) {
    if (child.type === "JSXText") {
      text += cleanJsxText(typeof child.value === "string" ? child.value : "");
      continue;
    }
    if (child.type === "JSXElement" || child.type === "JSXFragment") {
      text += renderChildren(child.children ?? []);
      continue;
    }
    if (child.type === "JSXSpreadChild") {
      text += "@";
      continue;
    }
    if (child.type === "JSXExpressionContainer") {
      const expression = child.expression;
      if (!expression || expression.type === "JSXEmptyExpression") {
        continue;
      }
      if (
        expression.type === "CallExpression" &&
        expression.callee?.type === "Identifier" &&
        expression.callee.name === "__moonT"
      ) {
        text += renderCall(expression);
        continue;
      }
      text += renderArgument(expression);
    }
  }
  return text;
}

function visibleTexts(ast: unknown): string[] {
  const texts: string[] = [];
  babel.traverse(ast, {
    "JSXElement|JSXFragment"(path: {
      parentPath?: { isJSXElement: () => boolean; isJSXFragment: () => boolean };
      node: AnyNode;
    }) {
      const parent = path.parentPath;
      if (parent && (parent.isJSXElement() || parent.isJSXFragment())) {
        return;
      }
      texts.push(renderChildren(path.node.children ?? []));
    },
  });
  return texts;
}

describe("i18n 构建期转换", () => {
  it("只转换 src 下非测试、非 i18n 文件", () => {
    expect(shouldTransform(`${ROOT}/pages/RoomPage.tsx`)).toBe(true);
    expect(shouldTransform(`${ROOT}/pages/RoomPage.test.tsx`)).toBe(false);
    expect(shouldTransform(`${ROOT}/i18n/index.ts`)).toBe(false);
    expect(shouldTransform("E:/Projects/moon/web/dev/i18n.cjs")).toBe(false);
  });

  it("合并 JSX 文本与表达式并保留参数顺序", () => {
    const result = transform(
      `export function A({ count }: { count: number }) { return <p>已恢复 {count} 个文件</p>; }`,
    );
    expect(result.changed).toBe(true);
    expect(result.keys).toEqual(["已恢复 {0} 个文件"]);
    expect(result.code).toContain('__moonT("\\u5DF2\\u6062\\u590D {0} \\u4E2A\\u6587\\u4EF6", count)');
  });

  it("转换 JSX 属性但跳过 value 与 className", () => {
    const result = transform(
      `const a = <input placeholder="模型 id" value="运行中" className="运行" />;`,
    );
    expect(result.keys).toEqual(["模型 id"]);
    expect(result.code).toContain("placeholder={__moonT(");
    expect(result.code).toContain('value="运行中"');
    expect(result.code).toContain('className="运行"');
  });

  it("转换模板字面量并生成占位符", () => {
    const result = transform(
      "const text = `已恢复 ${count} 个文件`;",
    );
    expect(result.keys).toEqual(["已恢复 {0} 个文件"]);
    expect(result.code).toContain("__moonT(");
  });

  it("跳过对象键与比较运算中的中文", () => {
    const result = transform(
      `const labels = { "运行": "运行中" }; function f(status: string) { if (status === "运行") { return "运行中"; } return ""; }`,
    );
    expect(result.keys).toEqual(["运行中"]);
    expect(result.code).toContain('"运行": __moonT(');
    expect(result.code).toContain('status === "运行"');
  });

  it("保留文本与嵌套元素之间的同行空白", () => {
    const result = transform(
      `export function A() { return <p>请前往 <a>Harness 页面</a> 查看详情</p>; }`,
    );
    expect(result.keys).toEqual(["请前往", "Harness 页面", "查看详情"]);
    expect(result.code).toContain('{__moonT("\\u8BF7\\u524D\\u5F80")}{" "}<a>');
    expect(result.code).toContain('</a>{" "}{__moonT');
  });

  it("合并同级表达式时按 JSX 规则清洗跨行空白", () => {
    const range = transform(
      `export function A({ min, max }: { min: number; max: number }) { return <span>{min}–
                    {max} 轮。</span>; }`,
    );
    expect(range.keys).toEqual(["{0}–{1} 轮。"]);

    const explicit = transform(
      `export function B({ name }: { name: string }) { return <p>删除与 {name}{" "}的对话后。</p>; }`,
    );
    expect(explicit.keys).toEqual(["删除与 {0}{1}的对话后。"]);
  });

  it("含 JSX 的表达式不并入模板键", () => {
    const result = transform(
      `export function A({ ready }: { ready: boolean }) { return <p>状态 {ready && <b>就绪</b>}</p>; }`,
    );
    expect(result.keys).toEqual(["状态", "就绪"]);
    expect(result.code).not.toContain("状态 {0}");
  });

  it("重复转换保持幂等", () => {
    const first = transform(`export const label = "设置";`);
    const second = transformSource(first.code, `${ROOT}/sample.tsx`);
    expect(second.changed).toBe(false);
    expect(second.code).not.toContain("__moonT(__moonT");
    expect(second.code.match(/from "\.\/i18n"/g)).toHaveLength(1);
  });

  it("插入指向 src/i18n 的相对 import", () => {
    const nested = transform(
      `export const label = "设置";`,
      `${ROOT}/components/layout/AppSidebar.tsx`,
    );
    expect(nested.code).toContain('from "../../i18n"');
    const root = transform(`export const label = "设置";`, `${ROOT}/App.tsx`);
    expect(root.code).toContain('from "./i18n"');
  });

  it("collectMessages 与转换得到相同的键", () => {
    const code = `const a = <p title="提示">已恢复 {count} 个文件</p>; const b = \`任务 \${id}\`;`;
    expect(collectMessages(code, `${ROOT}/sample.tsx`)).toEqual(
      transform(code).keys,
    );
  });

  it("默认中文的可见文本与源码 JSX 渲染一致", () => {
    const drifts: string[] = [];
    for (const file of sourceFiles(SRC)) {
      const code = readFileSync(file, "utf8");
      const transformed = transformSource(code, file);
      if (!transformed.changed) {
        continue;
      }
      const before = visibleTexts(parse(code, file));
      const after = visibleTexts(parse(transformed.code, file));
      if (before.length !== after.length) {
        drifts.push(`${file}: element count ${before.length} -> ${after.length}`);
        continue;
      }
      for (let index = 0; index < before.length; index += 1) {
        if (before[index] !== after[index]) {
          drifts.push(
            `${file}: ${JSON.stringify(before[index])} -> ${JSON.stringify(after[index])}`,
          );
        }
      }
    }
    expect(drifts).toEqual([]);
  }, 30_000);
});
