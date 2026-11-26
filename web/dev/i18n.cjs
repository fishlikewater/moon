/**
 * 构建期中文文案转换：把 web/src 下的静态中文替换为 __moonT(...)。
 *
 * 中文仍是源码事实来源；英文目录以中文键查找。转换只发生在 Vite/Vitest
 * 的 transform 阶段，业务文件保持可读的中文源码。
 */
const path = require("node:path");
const babel = require("@babel/core");

const CJK = /[\u3400-\u9fff]/;
const COMPARISON_OPERATORS = new Set([
  "==",
  "===",
  "!=",
  "!==",
  "<",
  ">",
  "<=",
  ">=",
]);

function normalizeFilename(filename) {
  return String(filename).replace(/\\/g, "/");
}

function shouldTransform(filename) {
  const normalized = normalizeFilename(filename);
  if (!normalized.includes("/src/")) {
    return false;
  }
  if (normalized.includes("/src/i18n/")) {
    return false;
  }
  if (/\.(test|spec)\./.test(normalized)) {
    return false;
  }
  if (normalized.endsWith(".d.ts")) {
    return false;
  }
  return normalized.endsWith(".ts") || normalized.endsWith(".tsx");
}

function isKeyPosition(path) {
  const parent = path.parentPath;
  if (!parent) {
    return false;
  }
  if (path.key === "key" && !parent.node.computed) {
    return (
      parent.isObjectProperty() ||
      parent.isObjectMethod() ||
      parent.isClassMethod() ||
      parent.isClassProperty() ||
      parent.isClassPrivateProperty() ||
      parent.isTSPropertySignature() ||
      parent.isTSMethodSignature()
    );
  }
  if (parent.isMemberExpression() && !parent.node.computed) {
    return path.key === "property";
  }
  return false;
}

function isImportPosition(path) {
  const parent = path.parentPath;
  if (!parent) {
    return false;
  }
  return (
    parent.isImportDeclaration() ||
    parent.isExportNamedDeclaration() ||
    parent.isExportAllDeclaration() ||
    parent.isImportExpression() ||
    parent.isTSImportType() ||
    parent.isTSLiteralType() ||
    parent.isTSEnumMember()
  );
}

function isLogicPosition(path) {
  const parent = path.parentPath;
  if (!parent) {
    return false;
  }
  if (
    parent.isBinaryExpression() &&
    COMPARISON_OPERATORS.has(parent.node.operator)
  ) {
    return true;
  }
  return parent.isSwitchCase() && path.key === "test";
}

function skipDataPosition(path) {
  return isKeyPosition(path) || isImportPosition(path) || isLogicPosition(path);
}

function isTranslatorArgument(path) {
  const parent = path.parentPath;
  return Boolean(
    parent &&
      parent.isCallExpression() &&
      parent.node.callee.type === "Identifier" &&
      parent.node.callee.name === "__moonT" &&
      path.key === 0,
  );
}

/** 表达式中含 JSX 时不能作为 t() 的参数，否则 String() 会渲染成对象。 */
function containsJSX(node) {
  if (!node || typeof node !== "object") {
    return false;
  }
  if (Array.isArray(node)) {
    return node.some(containsJSX);
  }
  if (typeof node.type === "string" && node.type.startsWith("JSX")) {
    return true;
  }
  for (const key of Object.keys(node)) {
    if (["loc", "start", "end", "extra"].includes(key)) {
      continue;
    }
    if (containsJSX(node[key])) {
      return true;
    }
  }
  return false;
}

/** 同行首/尾空白在 JSX 中有意义；换行缩进由 JSX 规则裁掉。 */
function hasLeadingSpace(value) {
  const whitespace = /^\s*/.exec(value)[0];
  return whitespace !== "" && !/[\r\n]/.test(whitespace);
}

function hasTrailingSpace(value) {
  const whitespace = /\s*$/.exec(value)[0];
  return whitespace !== "" && !/[\r\n]/.test(whitespace);
}

function importPathFor(filename) {
  const normalized = normalizeFilename(filename);
  const sourceDir = path.posix.dirname(normalized);
  const webRoot = normalized.slice(0, normalized.indexOf("/src/"));
  const i18nDir = `${webRoot}/src/i18n`;
  let relative = path.posix.relative(sourceDir, i18nDir);
  if (!relative.startsWith(".")) {
    relative = `./${relative}`;
  }
  return relative;
}

function callTranslator(t, key, args) {
  const keyLiteral = t.stringLiteral(key);
  keyLiteral.extra = { moonI18nKey: true };
  return t.callExpression(t.identifier("__moonT"), [keyLiteral, ...args]);
}

/**
 * 按 JSX 文本规则清洗：行首/行尾缩进裁掉，空行丢弃，跨行文本之间留一个空格，
 * 同一行内的空格原样保留。
 */
function cleanJsxText(value) {
  const lines = value.split(/\r\n|\n|\r/);
  let lastNonEmptyLine = 0;
  for (let index = 0; index < lines.length; index += 1) {
    if (/[^ \t]/.test(lines[index])) {
      lastNonEmptyLine = index;
    }
  }
  let text = "";
  for (let index = 0; index < lines.length; index += 1) {
    const isFirstLine = index === 0;
    const isLastLine = index === lines.length - 1;
    let line = lines[index].replace(/\t/g, " ");
    if (!isFirstLine) {
      line = line.replace(/^ +/, "");
    }
    if (!isLastLine) {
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

function createPlugin({ types: t }, options) {
  const mark = (state, key) => {
    state.opts.keys.add(key);
    state.opts.onChange();
  };

  return {
    name: "moon-i18n",
    visitor: {
      Program: {
        exit(programPath, state) {
          if (!state.opts.changed()) {
            return;
          }
          const filename = state.file.opts.filename;
          if (!filename) {
            return;
          }
          const importPath = importPathFor(filename);
          const alreadyImported = programPath.node.body.some(
            (node) =>
              node.type === "ImportDeclaration" &&
              node.source.value === importPath &&
              node.specifiers.some(
                (specifier) =>
                  specifier.type === "ImportSpecifier" &&
                  specifier.local.name === "__moonT",
              ),
          );
          if (alreadyImported) {
            return;
          }
          programPath.unshiftContainer(
            "body",
            t.importDeclaration(
              [
                t.importSpecifier(
                  t.identifier("__moonT"),
                  t.identifier("t"),
                ),
              ],
              t.stringLiteral(importPath),
            ),
          );
        },
      },
      JSXElement(path, state) {
        translateSimpleJsxChildren(path, t, state, mark);
      },
      JSXFragment(path, state) {
        translateSimpleJsxChildren(path, t, state, mark);
      },
      JSXText(path, state) {
        const raw = path.node.value;
        const text = cleanJsxText(raw).trim();
        if (!CJK.test(text)) {
          return;
        }
        mark(state, text);
        const nodes = [];
        if (hasLeadingSpace(raw)) {
          nodes.push(t.jsxExpressionContainer(t.stringLiteral(" ")));
        }
        nodes.push(t.jsxExpressionContainer(callTranslator(t, text, [])));
        if (hasTrailingSpace(raw)) {
          nodes.push(t.jsxExpressionContainer(t.stringLiteral(" ")));
        }
        path.replaceWithMultiple(nodes);
        path.skip();
      },
      JSXAttribute(path, state) {
        const { name, value } = path.node;
        if (!value || value.type !== "StringLiteral") {
          return;
        }
        if (
          ["value", "key", "className", "id", "href", "src"].includes(name.name)
        ) {
          return;
        }
        const text = value.value;
        if (!CJK.test(text)) {
          return;
        }
        mark(state, text);
        path.node.value = t.jsxExpressionContainer(callTranslator(t, text, []));
      },
      StringLiteral(path, state) {
        if (path.node.extra?.moonI18nKey || isTranslatorArgument(path)) {
          return;
        }
        const text = path.node.value;
        if (!CJK.test(text) || skipDataPosition(path)) {
          return;
        }
        if (path.parentPath.isJSXAttribute()) {
          return;
        }
        mark(state, text);
        path.replaceWith(callTranslator(t, text, []));
      },
      TemplateLiteral(path, state) {
        if (
          skipDataPosition(path) ||
          (path.parentPath && path.parentPath.isTaggedTemplateExpression())
        ) {
          return;
        }
        if (
          !path.node.quasis.some((quasi) => CJK.test(quasi.value.cooked ?? ""))
        ) {
          return;
        }
        const expressions = path.node.expressions;
        if (expressions.some((expression) => /^JSX/.test(expression.type))) {
          return;
        }
        let key = "";
        for (let index = 0; index < path.node.quasis.length; index += 1) {
          key += path.node.quasis[index].value.cooked ?? "";
          if (index < expressions.length) {
            key += `{${index}}`;
          }
        }
        mark(state, key);
        path.replaceWith(callTranslator(t, key, expressions));
      },
    },
  };
}

function translateSimpleJsxChildren(path, t, state, mark) {
  const children = path.node.children;
  if (children.length === 0) {
    return;
  }
  let hasText = false;
  for (const child of children) {
    if (child.type === "JSXText") {
      if (CJK.test(child.value)) {
        hasText = true;
      }
      continue;
    }
    if (
      child.type === "JSXExpressionContainer" &&
      child.expression.type !== "JSXEmptyExpression" &&
      !containsJSX(child.expression)
    ) {
      continue;
    }
    return;
  }
  if (!hasText) {
    return;
  }

  let key = "";
  const args = [];
  for (const child of children) {
    if (child.type === "JSXText") {
      key += cleanJsxText(child.value);
      continue;
    }
    key += `{${args.length}}`;
    args.push(child.expression);
  }
  const normalized = key.trim();
  if (!CJK.test(normalized)) {
    return;
  }
  mark(state, normalized);
  const nodes = [];
  if (
    children[0].type === "JSXText" &&
    hasLeadingSpace(children[0].value)
  ) {
    nodes.push(t.jsxExpressionContainer(t.stringLiteral(" ")));
  }
  nodes.push(t.jsxExpressionContainer(callTranslator(t, normalized, args)));
  const last = children[children.length - 1];
  if (last.type === "JSXText" && hasTrailingSpace(last.value)) {
    nodes.push(t.jsxExpressionContainer(t.stringLiteral(" ")));
  }
  path.node.children = nodes;
}

function transformSource(code, filename) {
  if (!shouldTransform(filename)) {
    return { code, changed: false, keys: [], map: null };
  }
  const keys = new Set();
  let changed = false;
  const result = babel.transformSync(code, {
    filename,
    configFile: false,
    babelrc: false,
    sourceMaps: true,
    sourceFileName: filename,
    parserOpts: {
      sourceType: "module",
      plugins: ["jsx", "typescript"],
    },
    generatorOpts: { retainLines: true, comments: true },
    plugins: [
      [
        createPlugin,
        {
          keys,
          changed: () => changed,
          onChange: () => {
            changed = true;
          },
        },
      ],
    ],
  });
  return {
    code: result?.code ?? code,
    changed,
    keys: [...keys],
    map: result?.map ?? null,
  };
}

function moonI18n() {
  return {
    name: "moon-i18n",
    enforce: "pre",
    transform(code, id) {
      const filename = id.split("?")[0];
      if (!shouldTransform(filename)) {
        return null;
      }
      const result = transformSource(code, filename);
      if (!result.changed) {
        return null;
      }
      return { code: result.code, map: result.map };
    },
  };
}

module.exports = {
  moonI18n,
  shouldTransform,
  transformSource,
  collectMessages: (code, filename) => transformSource(code, filename).keys,
};
