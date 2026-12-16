import type {
  ActivityView,
  ChatMessageView,
  Message,
  RunActivity,
  TimelineEntry,
} from "@moon/shared";
import {
  groupMessages,
  shouldHideEmptyStreamingPlaceholder,
} from "../../components/messageView";
import {
  planActivitySegments,
  type ActivityTimelineMessage,
} from "./activityTimeline";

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

/**
 * 把消息与活动投影为时间线行。
 *
 * - 日期行按 `message.createdAt` 的本地日插入；日期行后的首条消息强制不续接。
 * - `runId` 优先取消息持久化字段，历史流式占位才回退到 `runIdByMessageId`。
 * - 所属运行已有非空活动时，空的 streaming 智能体占位在分组前过滤：不生成消息行
 *   与日期行，也不进入活动分段锚点（由活动组承担运行态；无活动时才保留初始
 *   「正在思考…」占位）。
 * - 活动按发生时间与消息交错：同一运行的活动以该运行消息为时间边界分段
 *   （同毫秒消息在前），每段插到最后一条 `at <= 段首活动 at` 的消息行之后；
 *   活动早于所有消息时位于行首之前。
 * - 纯函数：不修改输入，不读取当前时间。
 */
export function projectChatTimeline(input: ProjectionInput): TimelineEntry[] {
  const { messages } = input;
  if (messages.length === 0) {
    return [];
  }

  const visibleMessages = messages.filter((message) => {
    const runId =
      message.runId ?? input.runIdByMessageId?.[message.id] ?? null;
    const hasActivities =
      runId !== null && (input.activitiesByRun?.[runId]?.length ?? 0) > 0;
    return !shouldHideEmptyStreamingPlaceholder(message, hasActivities);
  });
  const grouped = groupMessages(visibleMessages);
  const rows: TimelineEntry[] = [];
  const messagePoints: ActivityTimelineMessage[] = [];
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
    messagePoints.push({ index: rowIndex, at: message.createdAt, runId });
  }

  if (input.activitiesByRun === undefined) {
    return rows;
  }

  const plans = planActivitySegments(messagePoints, input.activitiesByRun);
  if (plans.length === 0) {
    return rows;
  }

  const head: TimelineEntry[] = [];
  const insertAfter = new Map<number, TimelineEntry[]>();
  for (const plan of plans) {
    const view: ActivityView = {
      runId: plan.runId,
      activities: plan.activities,
      at: plan.at,
    };
    const row: TimelineEntry = {
      kind: "activities",
      key: `run:${plan.runId}:${plan.activities[0]!.seq}`,
      ...view,
    };
    if (plan.afterIndex < 0) {
      head.push(row);
      continue;
    }
    const bucket = insertAfter.get(plan.afterIndex);
    if (bucket === undefined) {
      insertAfter.set(plan.afterIndex, [row]);
    } else {
      bucket.push(row);
    }
  }

  const byActivityTime = (left: TimelineEntry, right: TimelineEntry) =>
    left.kind === "activities" && right.kind === "activities"
      ? left.at === right.at
        ? (left.runId ?? 0) - (right.runId ?? 0)
        : left.at - right.at
      : 0;

  const result: TimelineEntry[] = [...head.sort(byActivityTime)];
  for (let index = 0; index < rows.length; index += 1) {
    result.push(rows[index]!);
    const after = insertAfter.get(index);
    if (after !== undefined) {
      result.push(...after.sort(byActivityTime));
    }
  }
  return result;
}
