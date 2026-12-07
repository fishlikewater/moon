/** `moon-answer` v1 窄富回答协议：结构校验、边界截断与失败原因。 */

import type {
  RichAnswerBlock,
  RichAnswerChartBlock,
  RichAnswerChartItem,
  RichAnswerChecklistBlock,
  RichAnswerChecklistItem,
  RichAnswerDocument,
  RichAnswerStatBlock,
  RichAnswerStatItem,
  RichAnswerTableBlock,
  RichAnswerTone,
} from "@moon/shared";

export const RICH_ANSWER_LANGUAGE = "moon-answer";
export const RICH_ANSWER_VERSION = 1;

export const RICH_ANSWER_MAX_BLOCKS = 8;
export const RICH_ANSWER_MAX_STAT_ITEMS = 6;
export const RICH_ANSWER_MAX_CHART_ITEMS = 12;
export const RICH_ANSWER_MAX_CHECKLIST_ITEMS = 20;
export const RICH_ANSWER_MAX_TABLE_ROWS = 50;
export const RICH_ANSWER_MAX_TABLE_COLUMNS = 6;
export const RICH_ANSWER_MAX_RAW_LENGTH = 64_000;

/** 各字段截断上限；测试直接引用这些常量。 */
export const RICH_ANSWER_LIMITS = {
  label: 80,
  value: 40,
  hint: 80,
  text: 200,
  cell: 200,
  title: 80,
  unit: 16,
} as const;

export type RichAnswerFailureReason =
  | "too-large"
  | "invalid-json"
  | "invalid-document"
  | "unsupported-version"
  | "invalid-blocks"
  | "empty-document";

export type RichAnswerParseResult =
  | { ok: true; document: RichAnswerDocument }
  | { ok: false; reason: RichAnswerFailureReason };

const TONES: readonly RichAnswerTone[] = [
  "neutral",
  "positive",
  "warning",
  "danger",
  "primary",
];

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function requiredText(value: unknown, limit: number): string | null {
  if (typeof value !== "string") {
    return null;
  }
  const text = value.trim();
  return text.length === 0 ? null : text.slice(0, limit);
}

function optionalText(value: unknown, limit: number): string | undefined {
  if (typeof value !== "string") {
    return undefined;
  }
  const text = value.trim();
  return text.length === 0 ? undefined : text.slice(0, limit);
}

function toneOf(value: unknown): RichAnswerTone {
  return typeof value === "string" &&
    (TONES as readonly string[]).includes(value)
    ? (value as RichAnswerTone)
    : "neutral";
}

function parseStatBlock(
  value: Record<string, unknown>,
): RichAnswerStatBlock | null {
  if (!Array.isArray(value.items)) {
    return null;
  }
  const items: RichAnswerStatItem[] = [];
  for (const raw of value.items.slice(0, RICH_ANSWER_MAX_STAT_ITEMS)) {
    if (!isRecord(raw)) {
      continue;
    }
    const label = requiredText(raw.label, RICH_ANSWER_LIMITS.label);
    const text = requiredText(raw.value, RICH_ANSWER_LIMITS.value);
    if (label === null || text === null) {
      continue;
    }
    const item: RichAnswerStatItem = { label, value: text, tone: toneOf(raw.tone) };
    const hint = optionalText(raw.hint, RICH_ANSWER_LIMITS.hint);
    if (hint !== undefined) {
      item.hint = hint;
    }
    items.push(item);
  }
  return items.length === 0 ? null : { type: "stat", items };
}

function parseChartBlock(
  value: Record<string, unknown>,
): RichAnswerChartBlock | null {
  if (value.kind !== "bar" || !Array.isArray(value.items)) {
    return null;
  }
  const items: RichAnswerChartItem[] = [];
  for (const raw of value.items.slice(0, RICH_ANSWER_MAX_CHART_ITEMS)) {
    if (!isRecord(raw)) {
      continue;
    }
    const label = requiredText(raw.label, RICH_ANSWER_LIMITS.label);
    const amount = raw.value;
    if (
      label === null ||
      typeof amount !== "number" ||
      !Number.isFinite(amount) ||
      amount < 0
    ) {
      continue;
    }
    items.push({ label, value: amount });
  }
  if (items.length === 0) {
    return null;
  }
  const block: RichAnswerChartBlock = { type: "chart", kind: "bar", items };
  const title = optionalText(value.title, RICH_ANSWER_LIMITS.title);
  if (title !== undefined) {
    block.title = title;
  }
  const unit = optionalText(value.unit, RICH_ANSWER_LIMITS.unit);
  if (unit !== undefined) {
    block.unit = unit;
  }
  return block;
}

function parseChecklistBlock(
  value: Record<string, unknown>,
): RichAnswerChecklistBlock | null {
  if (!Array.isArray(value.items)) {
    return null;
  }
  const items: RichAnswerChecklistItem[] = [];
  for (const raw of value.items.slice(0, RICH_ANSWER_MAX_CHECKLIST_ITEMS)) {
    if (!isRecord(raw)) {
      continue;
    }
    const text = requiredText(raw.text, RICH_ANSWER_LIMITS.text);
    if (text === null) {
      continue;
    }
    if (raw.done !== undefined && typeof raw.done !== "boolean") {
      continue;
    }
    const item: RichAnswerChecklistItem = { text };
    if (typeof raw.done === "boolean") {
      item.done = raw.done;
    }
    items.push(item);
  }
  if (items.length === 0) {
    return null;
  }
  const block: RichAnswerChecklistBlock = { type: "checklist", items };
  const title = optionalText(value.title, RICH_ANSWER_LIMITS.title);
  if (title !== undefined) {
    block.title = title;
  }
  return block;
}

function tableCell(value: unknown): string | null {
  if (typeof value === "string") {
    return value.slice(0, RICH_ANSWER_LIMITS.cell);
  }
  if (typeof value === "number" || typeof value === "boolean") {
    return String(value);
  }
  if (value === null || value === undefined) {
    return "";
  }
  return null;
}

function parseTableBlock(
  value: Record<string, unknown>,
): RichAnswerTableBlock | null {
  if (!Array.isArray(value.columns) || !Array.isArray(value.rows)) {
    return null;
  }
  const columnCount = value.columns.length;
  if (columnCount === 0 || columnCount > RICH_ANSWER_MAX_TABLE_COLUMNS) {
    return null;
  }
  const columns: string[] = [];
  for (const raw of value.columns) {
    const column = requiredText(raw, RICH_ANSWER_LIMITS.label);
    if (column === null) {
      return null;
    }
    columns.push(column);
  }
  const rows: string[][] = [];
  for (const rawRow of value.rows.slice(0, RICH_ANSWER_MAX_TABLE_ROWS)) {
    if (!Array.isArray(rawRow) || rawRow.length !== columnCount) {
      return null;
    }
    const cells: string[] = [];
    for (const rawCell of rawRow) {
      const cell = tableCell(rawCell);
      if (cell === null) {
        return null;
      }
      cells.push(cell);
    }
    rows.push(cells);
  }
  return { type: "table", columns, rows };
}

function parseBlock(value: unknown): RichAnswerBlock | null {
  if (!isRecord(value)) {
    return null;
  }
  switch (value.type) {
    case "stat":
      return parseStatBlock(value);
    case "chart":
      return parseChartBlock(value);
    case "checklist":
      return parseChecklistBlock(value);
    case "table":
      return parseTableBlock(value);
    default:
      return null;
  }
}

/** 解析 `moon-answer` 围栏内容；失败返回稳定原因，供渲染层回退原文。 */
export function parseRichAnswer(raw: string): RichAnswerParseResult {
  if (raw.length > RICH_ANSWER_MAX_RAW_LENGTH) {
    return { ok: false, reason: "too-large" };
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return { ok: false, reason: "invalid-json" };
  }
  if (!isRecord(parsed)) {
    return { ok: false, reason: "invalid-document" };
  }
  if (parsed.version !== RICH_ANSWER_VERSION) {
    return { ok: false, reason: "unsupported-version" };
  }
  if (!Array.isArray(parsed.blocks) || parsed.blocks.length === 0) {
    return { ok: false, reason: "invalid-blocks" };
  }
  const blocks: RichAnswerBlock[] = [];
  for (const candidate of parsed.blocks.slice(0, RICH_ANSWER_MAX_BLOCKS)) {
    const block = parseBlock(candidate);
    if (block !== null) {
      blocks.push(block);
    }
  }
  if (blocks.length === 0) {
    return { ok: false, reason: "empty-document" };
  }
  return { ok: true, document: { version: RICH_ANSWER_VERSION, blocks } };
}
