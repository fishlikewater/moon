import { describe, expect, it } from "vitest";
import type { RichAnswerDocument } from "@moon/shared";
import {
  RICH_ANSWER_LANGUAGE,
  RICH_ANSWER_LIMITS,
  RICH_ANSWER_MAX_BLOCKS,
  RICH_ANSWER_MAX_CHART_ITEMS,
  RICH_ANSWER_MAX_CHECKLIST_ITEMS,
  RICH_ANSWER_MAX_RAW_LENGTH,
  RICH_ANSWER_MAX_STAT_ITEMS,
  RICH_ANSWER_MAX_TABLE_COLUMNS,
  RICH_ANSWER_MAX_TABLE_ROWS,
  RICH_ANSWER_VERSION,
  parseRichAnswer,
  type RichAnswerFailureReason,
} from "./richAnswer";

function parseOk(raw: string): RichAnswerDocument {
  const result = parseRichAnswer(raw);
  if (!result.ok) {
    throw new Error(`expected ok result, received ${result.reason}`);
  }
  return result.document;
}

function parseFail(raw: string): RichAnswerFailureReason {
  const result = parseRichAnswer(raw);
  if (result.ok) {
    throw new Error("expected failed result");
  }
  return result.reason;
}

function documentWith(blocks: unknown[]): string {
  return JSON.stringify({ version: RICH_ANSWER_VERSION, blocks });
}

function longText(char: string, length: number): string {
  return char.repeat(length);
}

describe("parseRichAnswer 文档级校验", () => {
  it("语言标识固定为 moon-answer", () => {
    expect(RICH_ANSWER_LANGUAGE).toBe("moon-answer");
  });

  it("非法 JSON 与超长原文直接失败", () => {
    expect(parseFail("{")).toBe("invalid-json");
    expect(parseFail("x".repeat(RICH_ANSWER_MAX_RAW_LENGTH + 1))).toBe("too-large");
  });

  it("非对象文档失败", () => {
    expect(parseFail("[]")).toBe("invalid-document");
    expect(parseFail("null")).toBe("invalid-document");
    expect(parseFail('"text"')).toBe("invalid-document");
  });

  it("版本缺失或不为 1 失败", () => {
    expect(parseFail(JSON.stringify({ blocks: [] }))).toBe("unsupported-version");
    expect(
      parseFail(JSON.stringify({ version: 2, blocks: [{ type: "stat", items: [] }] })),
    ).toBe("unsupported-version");
  });

  it("blocks 非数组或为空失败", () => {
    expect(parseFail(JSON.stringify({ version: 1 }))).toBe("invalid-blocks");
    expect(parseFail(JSON.stringify({ version: 1, blocks: {} }))).toBe("invalid-blocks");
    expect(parseFail(JSON.stringify({ version: 1, blocks: [] }))).toBe("invalid-blocks");
  });

  it("所有块都无效时整体失败", () => {
    const raw = documentWith([
      { type: "unknown" },
      null,
      { type: "stat", items: [] },
      { type: "table", columns: ["a", "b"], rows: [["x"]] },
    ]);
    expect(parseFail(raw)).toBe("empty-document");
  });
});

describe("parseRichAnswer 合法文档", () => {
  it("四类块全部被规范化", () => {
    const document = parseOk(
      JSON.stringify({
        version: 1,
        blocks: [
          {
            type: "stat",
            items: [{ label: "在线", value: "12", hint: "节点", tone: "positive" }],
          },
          {
            type: "chart",
            kind: "bar",
            title: "请求",
            unit: "次",
            items: [
              { label: "A", value: 0 },
              { label: "B", value: 3 },
            ],
          },
          {
            type: "checklist",
            title: "步骤",
            items: [{ text: "部署", done: true }, { text: "验证" }],
          },
          {
            type: "table",
            columns: ["名称", "数量"],
            rows: [
              ["甲", "1"],
              ["乙", ""],
            ],
          },
        ],
      }),
    );

    expect(document.version).toBe(RICH_ANSWER_VERSION);
    expect(document.blocks).toEqual([
      {
        type: "stat",
        items: [{ label: "在线", value: "12", hint: "节点", tone: "positive" }],
      },
      {
        type: "chart",
        kind: "bar",
        title: "请求",
        unit: "次",
        items: [
          { label: "A", value: 0 },
          { label: "B", value: 3 },
        ],
      },
      {
        type: "checklist",
        title: "步骤",
        items: [{ text: "部署", done: true }, { text: "验证" }],
      },
      {
        type: "table",
        columns: ["名称", "数量"],
        rows: [
          ["甲", "1"],
          ["乙", ""],
        ],
      },
    ]);
  });

  it("未知块与非法项被跳过，合法块保留", () => {
    const document = parseOk(
      documentWith([
        { type: "unknown", items: [] },
        null,
        { type: "stat", items: [{ label: "", value: "1" }, { label: "有效", value: "2" }] },
        { type: "checklist", items: [{ text: "坏项", done: "yes" }, { text: "好项" }] },
        { type: "table", columns: ["a"], rows: [["x", "y"]] },
        { type: "chart", kind: "bar", items: [{ label: "B", value: "3" }] },
      ]),
    );

    expect(document.blocks).toEqual([
      { type: "stat", items: [{ label: "有效", value: "2", tone: "neutral" }] },
      { type: "checklist", items: [{ text: "好项" }] },
    ]);
  });
});

describe("parseRichAnswer 数量上限", () => {
  it("blocks 截断到上限", () => {
    const blocks = Array.from({ length: RICH_ANSWER_MAX_BLOCKS + 2 }, (_, index) => ({
      type: "stat",
      items: [{ label: `项${index}`, value: String(index) }],
    }));
    const document = parseOk(documentWith(blocks));
    expect(document.blocks).toHaveLength(RICH_ANSWER_MAX_BLOCKS);
  });

  it("stat 条目截断到上限", () => {
    const items = Array.from({ length: RICH_ANSWER_MAX_STAT_ITEMS + 2 }, (_, index) => ({
      label: `项${index}`,
      value: String(index),
    }));
    const document = parseOk(documentWith([{ type: "stat", items }]));
    const [block] = document.blocks;
    expect(block?.type).toBe("stat");
    expect(block?.type === "stat" ? block.items.length : 0).toBe(
      RICH_ANSWER_MAX_STAT_ITEMS,
    );
  });

  it("chart 条目截断到上限", () => {
    const items = Array.from({ length: RICH_ANSWER_MAX_CHART_ITEMS + 2 }, (_, index) => ({
      label: `项${index}`,
      value: index,
    }));
    const document = parseOk(documentWith([{ type: "chart", kind: "bar", items }]));
    const [block] = document.blocks;
    expect(block?.type).toBe("chart");
    expect(block?.type === "chart" ? block.items.length : 0).toBe(
      RICH_ANSWER_MAX_CHART_ITEMS,
    );
  });

  it("checklist 条目截断到上限", () => {
    const items = Array.from(
      { length: RICH_ANSWER_MAX_CHECKLIST_ITEMS + 2 },
      (_, index) => ({ text: `项${index}` }),
    );
    const document = parseOk(documentWith([{ type: "checklist", items }]));
    const [block] = document.blocks;
    expect(block?.type).toBe("checklist");
    expect(block?.type === "checklist" ? block.items.length : 0).toBe(
      RICH_ANSWER_MAX_CHECKLIST_ITEMS,
    );
  });

  it("table 行数截断，列数超限整块跳过", () => {
    const rows = Array.from({ length: RICH_ANSWER_MAX_TABLE_ROWS + 2 }, (_, index) => [
      `行${index}`,
    ]);
    const document = parseOk(documentWith([{ type: "table", columns: ["名称"], rows }]));
    const [block] = document.blocks;
    expect(block?.type).toBe("table");
    expect(block?.type === "table" ? block.rows.length : 0).toBe(
      RICH_ANSWER_MAX_TABLE_ROWS,
    );

    const columns = Array.from(
      { length: RICH_ANSWER_MAX_TABLE_COLUMNS + 1 },
      (_, index) => `列${index}`,
    );
    expect(parseFail(documentWith([{ type: "table", columns, rows: [["x"]] }]))).toBe(
      "empty-document",
    );
  });
});

describe("parseRichAnswer 字段截断", () => {
  it("stat 的 label/value/hint 按上限截断", () => {
    const document = parseOk(
      documentWith([
        {
          type: "stat",
          items: [
            {
              label: longText("标", RICH_ANSWER_LIMITS.label + 5),
              value: longText("值", RICH_ANSWER_LIMITS.value + 5),
              hint: longText("提", RICH_ANSWER_LIMITS.hint + 5),
            },
          ],
        },
      ]),
    );
    const [block] = document.blocks;
    expect(block?.type).toBe("stat");
    if (block?.type !== "stat") {
      throw new Error("expected stat block");
    }
    expect(block.items[0]?.label).toHaveLength(RICH_ANSWER_LIMITS.label);
    expect(block.items[0]?.value).toHaveLength(RICH_ANSWER_LIMITS.value);
    expect(block.items[0]?.hint).toHaveLength(RICH_ANSWER_LIMITS.hint);
  });

  it("chart 的 title/unit 按上限截断", () => {
    const document = parseOk(
      documentWith([
        {
          type: "chart",
          kind: "bar",
          title: longText("题", RICH_ANSWER_LIMITS.title + 5),
          unit: longText("位", RICH_ANSWER_LIMITS.unit + 5),
          items: [{ label: "A", value: 1 }],
        },
      ]),
    );
    const [block] = document.blocks;
    expect(block?.type).toBe("chart");
    if (block?.type !== "chart") {
      throw new Error("expected chart block");
    }
    expect(block.title).toHaveLength(RICH_ANSWER_LIMITS.title);
    expect(block.unit).toHaveLength(RICH_ANSWER_LIMITS.unit);
  });

  it("checklist 的 text 与 table 的列名/单元格按上限截断", () => {
    const document = parseOk(
      documentWith([
        {
          type: "checklist",
          items: [{ text: longText("项", RICH_ANSWER_LIMITS.text + 5) }],
        },
        {
          type: "table",
          columns: [longText("列", RICH_ANSWER_LIMITS.label + 5)],
          rows: [[longText("元", RICH_ANSWER_LIMITS.cell + 5)]],
        },
      ]),
    );
    const [checklist, table] = document.blocks;
    expect(checklist?.type).toBe("checklist");
    if (checklist?.type !== "checklist") {
      throw new Error("expected checklist block");
    }
    expect(checklist.items[0]?.text).toHaveLength(RICH_ANSWER_LIMITS.text);

    expect(table?.type).toBe("table");
    if (table?.type !== "table") {
      throw new Error("expected table block");
    }
    expect(table.columns[0]).toHaveLength(RICH_ANSWER_LIMITS.label);
    expect(table.rows[0]?.[0]).toHaveLength(RICH_ANSWER_LIMITS.cell);
  });
});

describe("parseRichAnswer 块内校验", () => {
  it("chart 数值必须有限且非负", () => {
    const raw = `{"version":1,"blocks":[{"type":"chart","kind":"bar","items":[
      {"label":"负数","value":-1},
      {"label":"空值","value":null},
      {"label":"无穷","value":1e999},
      {"label":"非数","value":"3"},
      {"label":"零","value":0}
    ]}]}`;
    const document = parseOk(raw);
    expect(document.blocks).toEqual([
      { type: "chart", kind: "bar", items: [{ label: "零", value: 0 }] },
    ]);
  });

  it("chart 只接受 bar 类型", () => {
    const raw = documentWith([
      { type: "chart", kind: "line", items: [{ label: "A", value: 1 }] },
    ]);
    expect(parseFail(raw)).toBe("empty-document");
  });

  it("tone 缺失或非法回退 neutral，合法值保留", () => {
    const document = parseOk(
      documentWith([
        {
          type: "stat",
          items: [
            { label: "默认", value: "1" },
            { label: "未知", value: "2", tone: "rainbow" },
            { label: "危险", value: "3", tone: "danger" },
          ],
        },
      ]),
    );
    expect(document.blocks[0]).toEqual({
      type: "stat",
      items: [
        { label: "默认", value: "1", tone: "neutral" },
        { label: "未知", value: "2", tone: "neutral" },
        { label: "危险", value: "3", tone: "danger" },
      ],
    });
  });

  it("table 列数不一致或列名为空时整块跳过", () => {
    expect(
      parseFail(
        documentWith([{ type: "table", columns: ["a", "b"], rows: [["x", "y"], ["z"]] }]),
      ),
    ).toBe("empty-document");
    expect(
      parseFail(documentWith([{ type: "table", columns: ["", "b"], rows: [["x", "y"]] }])),
    ).toBe("empty-document");
    expect(
      parseFail(documentWith([{ type: "table", columns: [], rows: [] }])),
    ).toBe("empty-document");
  });

  it("table 数字与布尔单元格转成字符串", () => {
    const document = parseOk(
      documentWith([{ type: "table", columns: ["数量", "启用"], rows: [[3, true]] }]),
    );
    expect(document.blocks).toEqual([
      { type: "table", columns: ["数量", "启用"], rows: [["3", "true"]] },
    ]);
  });
});
