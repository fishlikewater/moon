import type { Message } from "@moon/shared";

/** 前端与服务端共享的 keepRecent 上限副本（shared 是 CJS 产物，不加载运行时）。 */
export const MAX_KEEP_RECENT = 5_000;

/** 纯聊天消息：没有任务、讨论或委派关联，也不是话题根/回复。 */
export function isPureChatMessage(message: Message): boolean {
  return (
    message.taskId === null &&
    message.discussion == null &&
    message.collaboration == null &&
    message.threadRootId == null &&
    (message.threadReplyCount ?? 0) === 0
  );
}

/** 解析输入框：空串按 0；非法或越界返回 null。 */
export function parseKeepRecent(value: string): number | null {
  const trimmed = value.trim();
  if (trimmed === "") {
    return 0;
  }
  if (!/^\d+$/.test(trimmed)) {
    return null;
  }
  const parsed = Number(trimmed);
  if (
    !Number.isSafeInteger(parsed) ||
    parsed < 0 ||
    parsed > MAX_KEEP_RECENT
  ) {
    return null;
  }
  return parsed;
}
