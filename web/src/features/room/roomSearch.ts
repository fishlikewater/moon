/** 房间内搜索的纯逻辑：结果项构建与键盘索引。 */

import type { SearchMessageHit } from "@moon/shared";

export interface RoomSearchItem {
  id: string;
  messageId: number;
  /** 服务端片段，命中区间用 \u0001/\u0002 标记。 */
  snippet: string;
  senderName: string | null;
  createdAt: number;
}

export function buildRoomSearchItems(
  hits: readonly SearchMessageHit[],
): RoomSearchItem[] {
  return hits.map((hit) => ({
    id: `search-message-${hit.messageId}`,
    messageId: hit.messageId,
    snippet: hit.snippet,
    senderName: hit.senderName,
    createdAt: hit.createdAt,
  }));
}

/** 上下键循环；空列表返回 0。 */
export function nextResultIndex(
  current: number,
  length: number,
  delta: number,
): number {
  if (length <= 0) {
    return 0;
  }
  return ((current + delta) % length + length) % length;
}
