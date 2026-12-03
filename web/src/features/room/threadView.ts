import type { Message } from "@moon/shared";

/** 主时间线消息：话题回复只在检查器里展示。 */
export function mainlineMessages(messages: readonly Message[]): Message[] {
  return messages.filter((message) => message.threadRootId == null);
}

/** 某个话题根下的回复，按 seq、id 稳定排序。 */
export function threadMessages(
  messages: readonly Message[],
  rootId: number,
): Message[] {
  return messages
    .filter((message) => message.threadRootId === rootId)
    .slice()
    .sort((left, right) => left.seq - right.seq || left.id - right.id);
}

/**
 * 话题回复数：服务端根计数与本地已加载回复数取大。
 *
 * 面板未打开时只有服务端计数；打开后流式/最终消息会进入本地数组，
 * 取大可避免服务端计数尚未刷新时回复数回退。
 */
export function buildThreadReplyCounts(
  messages: readonly Message[],
): Map<number, number> {
  const serverCounts = new Map<number, number>();
  const localCounts = new Map<number, number>();
  for (const message of messages) {
    if (message.threadRootId == null) {
      const count = message.threadReplyCount ?? 0;
      serverCounts.set(
        message.id,
        Math.max(serverCounts.get(message.id) ?? 0, count),
      );
      continue;
    }
    localCounts.set(
      message.threadRootId,
      (localCounts.get(message.threadRootId) ?? 0) + 1,
    );
  }
  const counts = new Map<number, number>();
  for (const rootId of new Set([
    ...serverCounts.keys(),
    ...localCounts.keys(),
  ])) {
    const count = Math.max(
      serverCounts.get(rootId) ?? 0,
      localCounts.get(rootId) ?? 0,
    );
    if (count > 0) {
      counts.set(rootId, count);
    }
  }
  return counts;
}

/** 消息所属话题根；主线消息返回自身 id，便于统一打开线程。 */
export function threadRootIdOf(message: Message): number {
  return message.threadRootId ?? message.id;
}
