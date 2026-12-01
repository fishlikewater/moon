import type { Message, RunActivity } from "@moon/shared";
import { groupMessages } from "../../components/messageView";

/** 投影输入：消息已按 seq 合并，活动按 runId 分组。 */
export interface ProjectionInput {
  messages: readonly Message[];
  runIdByMessageId?: Readonly<Record<number, number>>;
  runDurations?: Readonly<Record<number, number>>;
  activitiesByRun?: Readonly<Record<number, readonly RunActivity[]>>;
}

export type ChatTimelineRow =
  | {
      kind: "date";
      key: string;
      dayKey: string;
      at: number;
    }
  | {
      kind: "message";
      key: string;
      message: Message;
      isContinuation: boolean;
      runId: number | null;
      durationMs: number | null;
    }
  | {
      kind: "activities";
      key: string;
      runId: number;
      activities: readonly RunActivity[];
      at: number;
    };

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
): ChatTimelineRow | null {
  const normalized = normalizeActivities(activities);
  if (normalized.length === 0) {
    return null;
  }
  return {
    kind: "activities",
    key: `run:${runId}`,
    runId,
    activities: normalized,
    at: normalized[0]!.at,
  };
}

/**
 * 把消息与活动投影为时间线行。
 *
 * - 日期行按 `message.createdAt` 的本地日插入；日期行后的首条消息强制不续接。
 * - `runId` 优先取消息持久化字段，历史流式占位才回退到 `runIdByMessageId`。
 * - 活动组按运行锚定到该运行最后一条可见消息之后；没有消息的运行追加到末尾。
 * - 纯函数：不修改输入，不读取当前时间。
 */
export function projectChatTimeline(input: ProjectionInput): ChatTimelineRow[] {
  const { messages } = input;
  if (messages.length === 0) {
    return [];
  }

  const grouped = groupMessages(messages);
  const rows: ChatTimelineRow[] = [];
  const lastMessageRowIndexByRun = new Map<number, number>();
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
    rows.push({
      kind: "message",
      key: `msg:${message.id}`,
      message,
      isContinuation: isContinuation && !dayChanged,
      runId,
      durationMs,
    });
    if (runId !== null) {
      lastMessageRowIndexByRun.set(runId, rowIndex);
    }
  }

  if (input.activitiesByRun === undefined) {
    return rows;
  }

  const insertions = new Map<number, ChatTimelineRow[]>();
  const tail: ChatTimelineRow[] = [];
  for (const [rawRunId, activities] of Object.entries(
    input.activitiesByRun,
  )) {
    const runId = Number(rawRunId);
    const row = activityRow(runId, activities);
    if (row === null) {
      continue;
    }
    const anchor = lastMessageRowIndexByRun.get(runId);
    if (anchor === undefined) {
      tail.push(row);
    } else {
      const bucket = insertions.get(anchor);
      if (bucket === undefined) {
        insertions.set(anchor, [row]);
      } else {
        bucket.push(row);
      }
    }
  }

  const byActivityTime = (left: ChatTimelineRow, right: ChatTimelineRow) =>
    left.kind === "activities" && right.kind === "activities"
      ? left.at === right.at
        ? (left.runId ?? 0) - (right.runId ?? 0)
        : left.at - right.at
      : 0;

  const result: ChatTimelineRow[] = [];
  for (let index = 0; index < rows.length; index += 1) {
    result.push(rows[index]!);
    const bucket = insertions.get(index);
    if (bucket !== undefined) {
      result.push(...bucket.sort(byActivityTime));
    }
  }
  result.push(...tail.sort(byActivityTime));
  return result;
}
