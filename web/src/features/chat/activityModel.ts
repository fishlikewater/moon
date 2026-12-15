import type { RunActivity } from "@moon/shared";

/** 工具卡状态：成功、失败、运行中、未完成（运行中断时没有结果活动）。 */
export type ToolCardStatus = "ok" | "failed" | "running" | "unfinished";

/** 工具类别：决定标签、图标与统计口径；other 作为摘要分组边界。 */
export type ToolCategory = "run" | "explore" | "change" | "other";

export interface ReasoningEntry {
  kind: "reasoning";
  key: string;
  /** 合并后的思考文本。 */
  text: string;
  /** 合并的活动条数。 */
  count: number;
  at: number;
}

export interface ToolCardEntry {
  kind: "tool";
  key: string;
  name: string;
  /** 参数摘要：开始活动的明细（原始值，保留兼容）。 */
  summary: string | null;
  /** 参数 JSON 文本；新数据完整保存，旧数据可能为截断字符串。 */
  input: string | null;
  status: ToolCardStatus;
  /** 结果明细：结束活动的明细（原始值，保留兼容）。 */
  result: string | null;
  at: number;
  /** 按 ACP kind 或工具名启发式判定的类别。 */
  category: ToolCategory;
  /** 清洗后的输入参数（剔除 kind/status 元数据）；无法解析时为 null。 */
  args: Record<string, unknown> | null;
  /** 截断或非对象导致无法解析为参数的原始输入文本。 */
  rawInputText: string | null;
  /** 清洗后的参数摘要文本（旧 content JSON/元数据会被过滤）。 */
  summaryText: string | null;
  /** 清洗后的结果文本。 */
  resultText: string | null;
}

export interface MetaEntry {
  kind: "meta";
  key: string;
  activity: RunActivity;
  at: number;
}

export interface LegacyEntry {
  kind: "legacy";
  key: string;
  activity: RunActivity;
  at: number;
}

export type ActivityGroupEntry =
  | ReasoningEntry
  | ToolCardEntry
  | MetaEntry
  | LegacyEntry;

export interface ActivityGroupModel {
  entries: ActivityGroupEntry[];
  /** 去重后的原始活动条数。 */
  activityCount: number;
  /** 结构化工具卡片数（含未配对卡片与无 id 卡片）。 */
  toolCount: number;
}

export interface ParsedToolInput {
  /** 剔除 kind/status 元数据后的参数对象；为空或非对象时为 null。 */
  args: Record<string, unknown> | null;
  /** 无法解析为参数对象时的原始文本（旧数据截断 JSON、字符串或数组）。 */
  rawText: string | null;
  /** ACP 工具元数据里的 kind（execute/read/edit/...）；缺失为 null。 */
  kind: string | null;
}

export type ActivitySummaryEntry = ReasoningEntry | ToolCardEntry;

/** 渲染块：单个条目或连续摘要条目组成的分组（≥2 才成组）。 */
export type ActivityRenderBlock =
  | { kind: "entry"; key: string; entry: ActivityGroupEntry }
  | { kind: "group"; key: string; entries: ActivitySummaryEntry[] };

export interface ActivitySummaryStatistics {
  explore: number;
  run: number;
  changeFiles: number;
  changeUnresolved: number;
  /** 是否存在可统计工具（全为思考时为 false，文案兜底「思考」）。 */
  hasTools: boolean;
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isMetadataOnlyRecord(record: Record<string, unknown>): boolean {
  const keys = Object.keys(record);
  return keys.length > 0 && keys.every((key) => key === "kind" || key === "status");
}

function normalize(activities: readonly RunActivity[]): RunActivity[] {
  const bySeq = new Map<number, RunActivity>();
  for (const activity of activities) {
    bySeq.set(activity.seq, activity);
  }
  return [...bySeq.values()].sort((left, right) => left.seq - right.seq);
}

/** 旧活动没有结构化字段：回退为标题+明细，不做配对。 */
function isLegacyTool(activity: RunActivity): boolean {
  return (
    activity.kind === "tool" &&
    activity.toolCallId === undefined &&
    activity.toolName === undefined &&
    activity.input === undefined &&
    activity.ok === undefined
  );
}

/** 工具名优先取结构化字段，其次从标题解析，最后退回标题。 */
export function toolCardName(activity: RunActivity): string {
  const structured = activity.toolName?.trim();
  if (structured !== undefined && structured !== "") {
    return structured;
  }
  const start = /^调用\s+(.+)$/.exec(activity.title);
  if (start !== null) {
    return start[1]!;
  }
  const end = /^(.+?)\s+(?:完成|失败)$/.exec(activity.title);
  if (end !== null) {
    return end[1]!;
  }
  return activity.title;
}

/** 解析工具输入 JSON；剔除 kind/status 元数据，旧数据截断内容保留原文。 */
export function parseToolInput(input: string | null): ParsedToolInput {
  if (input === null || input.trim() === "") {
    return { args: null, rawText: null, kind: null };
  }
  const trimmed = input.trim();
  try {
    const parsed: unknown = JSON.parse(trimmed);
    if (isPlainRecord(parsed)) {
      const kind = typeof parsed.kind === "string" ? parsed.kind : null;
      const rest: Record<string, unknown> = {};
      for (const [key, value] of Object.entries(parsed)) {
        if (key === "kind" || key === "status") {
          continue;
        }
        rest[key] = value;
      }
      return {
        args: Object.keys(rest).length > 0 ? rest : null,
        rawText: null,
        kind,
      };
    }
    if (typeof parsed === "string") {
      const text = parsed.trim();
      return { args: null, rawText: text === "" ? null : text, kind: null };
    }
    return { args: null, rawText: trimmed, kind: null };
  } catch {
    return { args: null, rawText: trimmed, kind: null };
  }
}

/**
 * 清洗工具明细文本：兼容旧数据里 content 数组 JSON 与元数据 JSON，
 * 其余文本原样返回；空文本返回 null。
 */
export function extractReadableToolText(text: string | null): string | null {
  if (text === null) {
    return null;
  }
  const trimmed = text.trim();
  if (trimmed === "") {
    return null;
  }
  if (!trimmed.startsWith("[") && !trimmed.startsWith("{")) {
    return trimmed;
  }
  try {
    const parsed: unknown = JSON.parse(trimmed);
    if (Array.isArray(parsed)) {
      const parts: string[] = [];
      for (const item of parsed) {
        if (typeof item === "string") {
          const value = item.trim();
          if (value !== "") {
            parts.push(value);
          }
          continue;
        }
        if (!isPlainRecord(item)) {
          continue;
        }
        if (item.type === "content" && isPlainRecord(item.content)) {
          const value = item.content.text;
          if (typeof value === "string" && value.trim() !== "") {
            parts.push(value.trim());
          }
          continue;
        }
        if (item.type === "text" && typeof item.text === "string") {
          const value = item.text.trim();
          if (value !== "") {
            parts.push(value);
          }
        }
      }
      if (parts.length > 0) {
        return parts.join("\n");
      }
      return null;
    }
    if (isPlainRecord(parsed)) {
      if (isMetadataOnlyRecord(parsed)) {
        return null;
      }
      const keys = Object.keys(parsed);
      if (typeof parsed.text === "string" && keys.length === 1) {
        const value = parsed.text.trim();
        return value === "" ? null : value;
      }
      // 后端 summarize_tool_payload 会把带 kind/status 的参数对象序列化；展示时剔除元数据。
      if (keys.some((key) => key === "kind" || key === "status")) {
        const rest: Record<string, unknown> = {};
        for (const [key, value] of Object.entries(parsed)) {
          if (key !== "kind" && key !== "status") {
            rest[key] = value;
          }
        }
        return Object.keys(rest).length > 0 ? JSON.stringify(rest) : null;
      }
    }
  } catch {
    // 旧数据截断或普通文本：按原文展示。
  }
  return trimmed;
}

const ACP_KIND_CATEGORY: Readonly<Record<string, ToolCategory>> = {
  execute: "run",
  read: "explore",
  search: "explore",
  fetch: "explore",
  edit: "change",
  delete: "change",
  move: "change",
};

const CHANGE_HINTS = new Set([
  "edit",
  "write",
  "patch",
  "create",
  "delete",
  "remove",
  "move",
  "rename",
]);
const RUN_HINTS = new Set([
  "shell",
  "bash",
  "zsh",
  "terminal",
  "command",
  "exec",
  "execute",
  "run",
  "console",
  "powershell",
  "cmd",
]);
const EXPLORE_HINTS = new Set([
  "read",
  "glob",
  "grep",
  "search",
  "find",
  "list",
  "ls",
  "fetch",
  "web",
  "http",
  "browse",
  "view",
  "cat",
]);

/** 工具分类：优先 ACP kind，缺失或未覆盖时按工具名启发式判定。 */
export function resolveToolCategory(
  name: string,
  argsKind?: string | null,
): ToolCategory {
  const kind = argsKind?.trim().toLowerCase() ?? "";
  const mapped = ACP_KIND_CATEGORY[kind];
  if (mapped !== undefined) {
    return mapped;
  }
  const lower = name.trim().toLowerCase();
  if (lower === "") {
    return "other";
  }
  const tokens = lower.split(/[^a-z0-9]+/).filter(Boolean);
  if (
    tokens.some((token) => CHANGE_HINTS.has(token)) ||
    lower.includes("apply_patch") ||
    lower.includes("write") ||
    lower.includes("edit")
  ) {
    return "change";
  }
  if (
    tokens.some((token) => RUN_HINTS.has(token)) ||
    lower.includes("shell") ||
    lower.includes("bash")
  ) {
    return "run";
  }
  if (
    tokens.some((token) => EXPLORE_HINTS.has(token)) ||
    lower.includes("read") ||
    lower.includes("fetch") ||
    lower.includes("search") ||
    lower.includes("glob")
  ) {
    return "explore";
  }
  return "other";
}

function pickFirstString(
  args: Record<string, unknown> | null,
  keys: readonly string[],
): string | null {
  if (args === null) {
    return null;
  }
  for (const key of keys) {
    const value = args[key];
    if (typeof value === "string" && value.trim() !== "") {
      return value.trim();
    }
  }
  return null;
}

/** 工具行主摘要文本：命令/路径/查询等真实参数，缺失时回退清洗后的 start 明细。 */
export function toolSummaryText(entry: ToolCardEntry): string | null {
  const { args } = entry;
  const summary = entry.summaryText;
  if (entry.category === "run") {
    return pickFirstString(args, ["command", "cmd", "script"]) ?? summary;
  }
  if (entry.category === "explore") {
    return (
      pickFirstString(args, ["file_path", "path", "pattern", "query", "url"]) ??
      summary
    );
  }
  if (entry.category === "change") {
    return pickFirstString(args, ["file_path", "path"]) ?? summary;
  }
  if (args !== null) {
    for (const value of Object.values(args)) {
      if (typeof value === "string" && value.trim() !== "") {
        return value.trim();
      }
    }
  }
  return summary;
}

/** 工具单行展示文本：other 类别保留工具名与参数，避免丢失身份。 */
export function toolDisplayText(entry: ToolCardEntry): string {
  const summary = toolSummaryText(entry);
  if (summary === null || summary === "") {
    return entry.name;
  }
  if (entry.category === "other" && summary !== entry.name) {
    return `${entry.name} ${summary}`;
  }
  return summary;
}

/** 运行命令：展开面板优先展示完整命令原文（ZCode Execute 面板语义）。 */
export function toolCommandText(entry: ToolCardEntry): string | null {
  if (entry.category !== "run") {
    return null;
  }
  return pickFirstString(entry.args, ["command", "cmd", "script"]);
}

/** 展开面板的参数区：非命令工具展示清洗后的参数 JSON 或截断原文。 */
export function toolArgsText(entry: ToolCardEntry): string | null {
  if (entry.args !== null) {
    return JSON.stringify(entry.args, null, 2);
  }
  return entry.rawInputText;
}

function deriveToolFields(
  activity: RunActivity,
  name: string,
): Pick<
  ToolCardEntry,
  "category" | "args" | "rawInputText" | "summaryText"
> {
  const parsed = parseToolInput(activity.input ?? null);
  return {
    category: resolveToolCategory(name, parsed.kind),
    args: parsed.args,
    rawInputText: parsed.rawText,
    summaryText: extractReadableToolText(activity.detail),
  };
}

/**
 * 把一次运行的活动整理成组：连续 reasoning 合并、工具按 toolCallId 配对、
 * 用量/提示/审批作为元信息，无结构化字段的旧工具活动回退为 legacy。
 *
 * 纯函数：不修改输入，不读取时间。
 */
export function buildActivityGroups(
  activities: readonly RunActivity[],
  running: boolean,
): ActivityGroupModel {
  const entries: ActivityGroupEntry[] = [];
  const openCards = new Map<string, ToolCardEntry>();
  let activityCount = 0;
  let toolCount = 0;

  for (const activity of normalize(activities)) {
    activityCount += 1;

    if (activity.kind === "reasoning") {
      const text = (activity.detail ?? "").trim();
      const previous = entries.at(-1);
      if (previous !== undefined && previous.kind === "reasoning") {
        previous.count += 1;
        if (text !== "") {
          previous.text = previous.text === "" ? text : `${previous.text}\n${text}`;
        }
      } else {
        entries.push({
          kind: "reasoning",
          key: `reasoning:${activity.seq}`,
          text,
          count: 1,
          at: activity.at,
        });
      }
      continue;
    }

    if (activity.kind !== "tool") {
      entries.push({
        kind: "meta",
        key: `meta:${activity.seq}`,
        activity,
        at: activity.at,
      });
      continue;
    }

    if (isLegacyTool(activity)) {
      entries.push({
        kind: "legacy",
        key: `legacy:${activity.seq}`,
        activity,
        at: activity.at,
      });
      continue;
    }

    const callId = activity.toolCallId;
    const isEnd = activity.ok !== undefined;

    if (isEnd && callId !== undefined) {
      const card = openCards.get(callId);
      if (card !== undefined) {
        openCards.delete(callId);
        card.status = activity.ok ? "ok" : "failed";
        card.result = activity.detail;
        card.resultText = extractReadableToolText(activity.detail);
        if (card.input === null && activity.input !== undefined) {
          card.input = activity.input;
          const derived = deriveToolFields(
            { ...activity, detail: card.summary },
            card.name,
          );
          card.category = derived.category;
          card.args = derived.args;
          card.rawInputText = derived.rawInputText;
        }
        continue;
      }
    }

    if (!isEnd && callId !== undefined) {
      const existing = openCards.get(callId);
      if (existing !== undefined) {
        // 同一调用的重复开始事件：保留首张卡片，只补全缺失参数。
        existing.summary ??= activity.detail;
        existing.summaryText ??= extractReadableToolText(activity.detail);
        existing.input ??= activity.input ?? null;
        if (existing.args === null && existing.input !== null) {
          const derived = deriveToolFields(
            { ...activity, input: existing.input, detail: existing.summary },
            existing.name,
          );
          existing.category = derived.category;
          existing.args = derived.args;
          existing.rawInputText = derived.rawInputText;
        }
        continue;
      }
    }

    const name = toolCardName(activity);
    const derived = deriveToolFields(activity, name);
    const card: ToolCardEntry = {
      kind: "tool",
      key: callId !== undefined ? `tool:${callId}` : `tool:${activity.seq}`,
      name,
      summary: isEnd ? null : activity.detail,
      input: activity.input ?? null,
      status: isEnd
        ? activity.ok
          ? "ok"
          : "failed"
        : running
          ? "running"
          : "unfinished",
      result: isEnd ? activity.detail : null,
      at: activity.at,
      category: derived.category,
      args: derived.args,
      rawInputText: derived.rawInputText,
      summaryText: isEnd ? null : derived.summaryText,
      resultText: isEnd ? extractReadableToolText(activity.detail) : null,
    };
    entries.push(card);
    toolCount += 1;
    if (!isEnd && callId !== undefined) {
      openCards.set(callId, card);
    }
  }

  return { entries, activityCount, toolCount };
}

/** 摘要条目：思考与分类非 other 的工具；other/legacy/meta 是分组边界。 */
export function isSummaryEntry(entry: ActivityGroupEntry): entry is ActivitySummaryEntry {
  if (entry.kind === "reasoning") {
    return true;
  }
  return entry.kind === "tool" && entry.category !== "other";
}

/** 把条目序列整理为渲染块：连续摘要条目 ≥2 合成一组，单条直接成行。 */
export function groupActivityEntries(
  entries: readonly ActivityGroupEntry[],
): ActivityRenderBlock[] {
  const blocks: ActivityRenderBlock[] = [];
  let current: ActivitySummaryEntry[] = [];
  const flush = () => {
    if (current.length === 0) {
      return;
    }
    if (current.length >= 2) {
      const first = current[0]!;
      blocks.push({ kind: "group", key: `group:${first.key}`, entries: current });
    } else {
      const entry = current[0]!;
      blocks.push({ kind: "entry", key: entry.key, entry });
    }
    current = [];
  };
  for (const entry of entries) {
    if (isSummaryEntry(entry)) {
      current.push(entry);
    } else {
      flush();
      blocks.push({ kind: "entry", key: entry.key, entry });
    }
  }
  flush();
  return blocks;
}

function normalizeToolPath(path: string): string {
  const normalized = path.trim().replace(/\\/g, "/");
  if (normalized === "") {
    return "";
  }
  const rootMatch = normalized.match(/^([A-Za-z]:\/|\/)/);
  const root = rootMatch?.[1] ?? "";
  const parts: string[] = [];
  for (const part of normalized.slice(root.length).split("/")) {
    if (!part || part === ".") {
      continue;
    }
    if (part === ".." && parts.length > 0 && parts.at(-1) !== "..") {
      parts.pop();
    } else if (part !== ".." || root === "") {
      parts.push(part);
    }
  }
  return root + parts.join("/");
}

/** 统计一组摘要条目：查阅/执行计数、修改文件去重计数（无路径记未解析）。 */
export function summarizeActivityGroup(
  entries: readonly ActivitySummaryEntry[],
): ActivitySummaryStatistics {
  let explore = 0;
  let run = 0;
  let changeUnresolved = 0;
  const files = new Set<string>();
  for (const entry of entries) {
    if (entry.kind !== "tool") {
      continue;
    }
    if (entry.category === "explore") {
      explore += 1;
      continue;
    }
    if (entry.category === "run") {
      run += 1;
      continue;
    }
    if (entry.category === "change") {
      const path =
        pickFirstString(entry.args, ["file_path", "path"]) ?? "";
      const normalized = normalizeToolPath(path);
      if (normalized === "") {
        changeUnresolved += 1;
      } else {
        files.add(normalized);
      }
    }
  }
  const changeFiles = files.size;
  return {
    explore,
    run,
    changeFiles,
    changeUnresolved,
    hasTools: explore + run + changeFiles + changeUnresolved > 0,
  };
}

/** 统计文案：完成态带「已」前缀；修改按文件去重计数，无路径记未解析次数。 */
export function formatGroupStatistics(
  entries: readonly ActivitySummaryEntry[],
  completed: boolean,
): string {
  const stats = summarizeActivityGroup(entries);
  const parts: string[] = [];
  if (stats.explore > 0) {
    parts.push(
      completed ? `已查阅 ${stats.explore} 项` : `查阅 ${stats.explore} 项`,
    );
  }
  if (stats.run > 0) {
    parts.push(
      completed ? `已执行 ${stats.run} 命令` : `执行 ${stats.run} 命令`,
    );
  }
  if (stats.changeFiles > 0) {
    parts.push(
      completed
        ? `已修改 ${stats.changeFiles} 文件`
        : `修改 ${stats.changeFiles} 文件`,
    );
  }
  if (stats.changeUnresolved > 0) {
    parts.push(
      completed
        ? `已修改 ${stats.changeUnresolved} 次（路径未知）`
        : `修改 ${stats.changeUnresolved} 次（路径未知）`,
    );
  }
  if (parts.length === 0) {
    return "思考";
  }
  return parts.join("，");
}

/** 分组代表图标类别：修改 > 执行 > 查阅 > 思考（对齐 ZCode 优先级）。 */
export function pickGroupIconCategory(
  entries: readonly ActivitySummaryEntry[],
): "change" | "run" | "explore" | "reasoning" {
  let hasExplore = false;
  let hasRun = false;
  let hasChange = false;
  for (const entry of entries) {
    if (entry.kind !== "tool") {
      continue;
    }
    if (entry.category === "change") {
      hasChange = true;
    } else if (entry.category === "run") {
      hasRun = true;
    } else if (entry.category === "explore") {
      hasExplore = true;
    }
  }
  if (hasChange) {
    return "change";
  }
  if (hasRun) {
    return "run";
  }
  if (hasExplore) {
    return "explore";
  }
  return "reasoning";
}
