import type {
  ActivityView,
  ChatMessageView,
  Message,
  RunActivity,
  TimelineEntry,
} from "@moon/shared";
import { groupMessages } from "../../components/messageView";

/** 投影输入：消息已按 seq 合并，活动按 runId 分组。 */
export interface ProjectionInput {
  messages: readonly Message[];
  runIdByMessageId?: Readonly<Record<number, number>>;
  runDurations?: Readonly<Record<number, number>>;
  activitiesByRun?: Readonly<Record<number, readonly RunActivity[]>>;
}

function pad(value: number): string {
  return String(value).padStart(2, "0");
}

/** 本地时区的日键，用于插入日期分隔；不使用 seq（清理后可能回退）。 */
export function dayKeyOf(at: number): string {
  const date = new Date(at);
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

/**
 * 日期分隔文案：今天/昨天/YYYY年M月D日。
 *
 * `now` 由调用方传入，便于测试固定时间与避免渲染期间读取多次 Date.now()。
 */
export function formatDayLabel(at: number, now: number): string {
  const day = dayKeyOf(at);
  if (day === dayKeyOf(now)) {
    return "今天";
  }
  if (day === dayKeyOf(now - 24 * 60 * 60 * 1000)) {
    return "昨天";
  }
  const date = new Date(at);
  return `${date.getFullYear()}年${date.getMonth() + 1}月${date.getDate()}日`;
}

function normalizeActivities(
  activities: readonly RunActivity[],
): RunActivity[] {
  const bySeq = new Map<number, RunActivity>();
  for (const activity of activities) {
    bySeq.set(activity.seq, activity);
  }
  return [...bySeq.values()].sort((left, right) => left.seq - right.seq);
}

function activityRow(
  runId: number,
  activities: readonly RunActivity[],
): TimelineEntry | null {
  const normalized = normalizeActivities(activities);
  if (normalized.length === 0) {
    return null;
  }
  const view: ActivityView = {
    runId,
    activities: normalized,
    at: normalized[0]!.at,
  };
  return { kind: "activities", key: `run:${runId}`, ...view };
}

/**
 * 把消息与活动投影为时间线行。
 *
 * - 日期行按 `message.createdAt` 的本地日插入；日期行后的首条消息强制不续接。
 * - `runId` 优先取消息持久化字段，历史流式占位才回退到 `runIdByMessageId`。
 * - 活动组按运行锚定到该运行首个最终回复之前，步骤先于回答展示；没有回复时
 *   追加到该运行最后一条可见消息之后；没有消息的运行追加到末尾。
 * - 纯函数：不修改输入，不读取当前时间。
 */
export function projectChatTimeline(input: ProjectionInput): TimelineEntry[] {
  const { messages } = input;
  if (messages.length === 0) {
    return [];
  }

  const grouped = groupMessages(messages);
  const rows: TimelineEntry[] = [];
  const lastMessageRowIndexByRun = new Map<number, number>();
  const firstReplyRowIndexByRun = new Map<number, number>();
  let previousDay: string | null = null;

  for (const { message, isContinuation } of grouped) {
    const dayKey = dayKeyOf(message.createdAt);
    const dayChanged = dayKey !== previousDay;
    if (dayChanged) {
      rows.push({
        kind: "date",
        key: `day:${dayKey}`,
        dayKey,
        at: message.createdAt,
      });
      previousDay = dayKey;
    }

    const runId =
      message.runId ?? input.runIdByMessageId?.[message.id] ?? null;
    const durationMs =
      runId === null ? null : (input.runDurations?.[runId] ?? null);
    const rowIndex = rows.length;
    const view: ChatMessageView = {
      message,
      isContinuation: isContinuation && !dayChanged,
      runId,
      durationMs,
    };
    rows.push({ kind: "message", key: `msg:${message.id}`, ...view });
    if (runId !== null) {
      lastMessageRowIndexByRun.set(runId, rowIndex);
      if (message.kind === "reply" && !firstReplyRowIndexByRun.has(runId)) {
        firstReplyRowIndexByRun.set(runId, rowIndex);
      }
    }
  }

  if (input.activitiesByRun === undefined) {
    return rows;
  }

  const insertBefore = new Map<number, TimelineEntry[]>();
  const insertAfter = new Map<number, TimelineEntry[]>();
  const tail: TimelineEntry[] = [];
  const push = (
    map: Map<number, TimelineEntry[]>,
    index: number,
    row: TimelineEntry,
  ) => {
    const bucket = map.get(index);
    if (bucket === undefined) {
      map.set(index, [row]);
    } else {
      bucket.push(row);
    }
  };
  for (const [rawRunId, activities] of Object.entries(
    input.activitiesByRun,
  )) {
    const runId = Number(rawRunId);
    const row = activityRow(runId, activities);
    if (row === null) {
      continue;
    }
    const replyIndex = firstReplyRowIndexByRun.get(runId);
    if (replyIndex !== undefined) {
      push(insertBefore, replyIndex, row);
      continue;
    }
    const lastIndex = lastMessageRowIndexByRun.get(runId);
    if (lastIndex === undefined) {
      tail.push(row);
    } else {
      push(insertAfter, lastIndex, row);
    }
  }

  const byActivityTime = (left: TimelineEntry, right: TimelineEntry) =>
    left.kind === "activities" && right.kind === "activities"
      ? left.at === right.at
        ? (left.runId ?? 0) - (right.runId ?? 0)
        : left.at - right.at
      : 0;

  const result: TimelineEntry[] = [];
  for (let index = 0; index < rows.length; index += 1) {
    const before = insertBefore.get(index);
    if (before !== undefined) {
      result.push(...before.sort(byActivityTime));
    }
    result.push(rows[index]!);
    const after = insertAfter.get(index);
    if (after !== undefined) {
      result.push(...after.sort(byActivityTime));
    }
  }
  result.push(...tail.sort(byActivityTime));
  return result;
}
