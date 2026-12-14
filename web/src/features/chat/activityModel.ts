import type { RunActivity } from "@moon/shared";

/** 工具卡状态：成功、失败、运行中、未完成（运行中断时没有结果活动）。 */
export type ToolCardStatus = "ok" | "failed" | "running" | "unfinished";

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
  /** 参数摘要：开始活动的明细。 */
  summary: string | null;
  /** 参数 JSON 文本；超长时服务端已存为截断字符串。 */
  input: string | null;
  status: ToolCardStatus;
  /** 结果明细：结束活动的明细。 */
  result: string | null;
  at: number;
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
        if (card.input === null && activity.input !== undefined) {
          card.input = activity.input;
        }
        continue;
      }
    }

    if (!isEnd && callId !== undefined) {
      const existing = openCards.get(callId);
      if (existing !== undefined) {
        // 同一调用的重复开始事件：保留首张卡片，只补全缺失参数。
        existing.summary ??= activity.detail;
        existing.input ??= activity.input ?? null;
        continue;
      }
    }

    const card: ToolCardEntry = {
      kind: "tool",
      key: callId !== undefined ? `tool:${callId}` : `tool:${activity.seq}`,
      name: toolCardName(activity),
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
    };
    entries.push(card);
    toolCount += 1;
    if (!isEnd && callId !== undefined) {
      openCards.set(callId, card);
    }
  }

  return { entries, activityCount, toolCount };
}
