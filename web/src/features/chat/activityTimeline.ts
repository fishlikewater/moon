import type { RunActivity } from "@moon/shared";

/** 时间线上的消息锚点：行索引、消息时间与归属运行。 */
export interface ActivityTimelineMessage {
  /** 消息行在容器（投影行列表或可见消息列表）中的索引。 */
  index: number;
  /** 消息时间（毫秒）。 */
  at: number;
  /** 消息归属的运行；无归属时为 null。 */
  runId: number | null;
}

/** 活动分段：同一运行的一段连续活动及其插入锚点。 */
export interface ActivitySegmentPlan {
  runId: number;
  /** 段内活动（按 seq 去重升序）。 */
  activities: RunActivity[];
  /** 段首活动时间。 */
  at: number;
  /** 插入锚：位于该消息行之后；-1 表示位于所有消息之前。 */
  afterIndex: number;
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

/** 消息中最后一条 at <= 目标时间的行索引；无则 -1。 */
function lastMessageIndexAtOrBefore(
  messages: readonly ActivityTimelineMessage[],
  at: number,
): number {
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    const message = messages[index]!;
    if (message.at <= at) {
      return message.index;
    }
  }
  return -1;
}

/**
 * 把各运行的活动按消息时间线分段：
 *
 * - 同一运行的活动以该运行消息（`runId` 匹配的消息，按时间线顺序）为边界
 *   分段：`消息 at <= 活动 at` 视为消息在前（同毫秒消息优先于活动）；
 * - 每段插入锚为全部消息中最后一条 `at <= 段首活动 at` 的消息行，无则 -1
 *   （位于所有消息之前）。
 *
 * 纯函数：不修改输入，`messages` 按时间线行顺序传入。
 */
export function planActivitySegments(
  messages: readonly ActivityTimelineMessage[],
  activitiesByRun: Readonly<Record<number, readonly RunActivity[]>>,
): ActivitySegmentPlan[] {
  const plans: ActivitySegmentPlan[] = [];
  for (const [rawRunId, activities] of Object.entries(activitiesByRun)) {
    const runId = Number(rawRunId);
    const normalized = normalizeActivities(activities);
    if (normalized.length === 0) {
      continue;
    }
    const runMessages = messages.filter((message) => message.runId === runId);
    let current: RunActivity[] = [];
    // 初始哨兵与合法 boundary（-1 起）区分，第一条活动必开新段。
    let boundary = -2;
    const flush = () => {
      if (current.length === 0) {
        return;
      }
      const at = current[0]!.at;
      plans.push({
        runId,
        activities: current,
        at,
        afterIndex: lastMessageIndexAtOrBefore(messages, at),
      });
      current = [];
    };
    for (const activity of normalized) {
      let nextBoundary = -1;
      for (let index = 0; index < runMessages.length; index += 1) {
        if (runMessages[index]!.at <= activity.at) {
          nextBoundary = index;
        }
      }
      if (nextBoundary !== boundary) {
        flush();
        boundary = nextBoundary;
      }
      current.push(activity);
    }
    flush();
  }
  return plans;
}
