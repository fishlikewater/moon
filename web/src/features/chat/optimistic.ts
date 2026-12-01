import type { Message } from "@moon/shared";

/**
 * 一次尚未完成发送的本地消息。
 *
 * `message` 只用于时间线展示；`signature` 用于识别同一逻辑请求的重试，
 * `baselineId` 记录发送前的最大持久消息 id，服务端回显只有超过它才算本次结果。
 */
export interface PendingSend {
  message: Message;
  signature: string;
  baselineId: number;
  rawContent: string;
  attachmentCount: number;
}

/** 发送前持久消息的最大 id；没有历史时为 0。 */
export function optimisticBaseline(messages: readonly Message[]): number {
  let max = 0;
  for (const message of messages) {
    if (message.id > max) {
      max = message.id;
    }
  }
  return max;
}

/**
 * 追加乐观消息；同一签名的旧失败行由新尝试替换，避免重试后留下两条。
 */
export function appendOptimistic(
  current: readonly PendingSend[],
  pending: PendingSend,
): PendingSend[] {
  const kept = current.filter(
    (item) =>
      !(item.message.status === "failed" && item.signature === pending.signature),
  );
  return [...kept, pending];
}

/** 请求失败：保留行并标记失败，等待用户重试或修改。 */
export function markOptimisticFailed(
  current: readonly PendingSend[],
  localId: number,
): PendingSend[] {
  return current.map((item) =>
    item.message.id === localId
      ? { ...item, message: { ...item.message, status: "failed" } }
      : item,
  );
}

/** 请求成功：移除本地行，由服务端消息唯一接管。 */
export function removeOptimistic(
  current: readonly PendingSend[],
  localId: number,
): PendingSend[] {
  const next = current.filter((item) => item.message.id !== localId);
  return next.length === current.length ? [...current] : next;
}

/**
 * 服务端回显对账：发送前已存在的同文消息不能误删；只有 id 超过 baseline
 * 且正文、附件数量一致的真实用户消息才视为本次发送的结果。
 */
export function reconcileOptimistic(
  current: readonly PendingSend[],
  messages: readonly Message[],
): PendingSend[] {
  if (current.length === 0) {
    return [...current];
  }
  const next = current.filter(
    (pending) =>
      !messages.some(
        (message) =>
          message.id > pending.baselineId &&
          message.senderType === "user" &&
          message.content === pending.rawContent &&
          (message.attachments?.length ?? 0) === pending.attachmentCount,
      ),
  );
  return next.length === current.length ? [...current] : next;
}

/** 时间线只看消息本体；集合顺序即发送顺序。 */
export function visibleOptimisticMessages(
  current: readonly PendingSend[],
): Message[] {
  return current.map((item) => item.message);
}
