/** 消息导航轨的纯逻辑：阈值、锚点过滤与摘要。 */

import type { Message } from "@moon/shared";

/** 少于该消息数不显示导航轨，避免短会话出现多余刻度。 */
export const MESSAGE_RAIL_MIN_TOTAL = 12;

/** 最多渲染的锚点数；超出保留最近的用户消息。 */
export const MESSAGE_RAIL_MAX_ANCHORS = 100;

/** 摘要最大字符数，超出截断并加省略号。 */
export const MESSAGE_RAIL_SUMMARY_CHARS = 40;

export interface MessageRailAnchor {
  id: number;
  summary: string;
}

/** 单行摘要：压缩空白、空内容回退、超长截断。 */
function summarize(content: string): string {
  const text = content.replace(/\s+/g, " ").trim();
  if (text === "") {
    return "（空消息）";
  }
  return text.length <= MESSAGE_RAIL_SUMMARY_CHARS
    ? text
    : `${text.slice(0, MESSAGE_RAIL_SUMMARY_CHARS)}…`;
}

/**
 * 从可见消息生成导航锚点。
 *
 * 只标记用户消息（对话锚点），跳过软删；总消息不足或锚点少于两个时
 * 不显示轨道。超过上限保留最近的锚点。
 */
export function messageRailAnchors(
  messages: readonly Message[],
): MessageRailAnchor[] {
  if (messages.length < MESSAGE_RAIL_MIN_TOTAL) {
    return [];
  }
  const anchors = messages
    .filter(
      (message) =>
        message.senderType === "user" && message.deletedAt == null,
    )
    .map((message) => ({
      id: message.id,
      summary: summarize(message.content),
    }));
  if (anchors.length < 2) {
    return [];
  }
  return anchors.slice(-MESSAGE_RAIL_MAX_ANCHORS);
}
