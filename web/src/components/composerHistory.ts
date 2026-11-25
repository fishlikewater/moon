import type { Message } from "@moon/shared";

/** 历史回溯结果；cursor=-1 表示已回到进入历史前的草稿。 */
export interface PromptHistoryStep {
  cursor: number;
  draft: string;
  text: string;
}

/** 边聊引用草稿：折叠空白、截断 500 字，只预填不发送。 */
export function sideChatDraft(excerpt: string): string {
  const chars = Array.from(excerpt.replace(/\s+/g, " ").trim());
  const clipped =
    chars.length <= 500 ? chars.join("") : `${chars.slice(0, 500).join("")}…`;
  return `> ${clipped}\n\n`;
}

/**
 * 最近 N 条用户提示，最新在前。
 *
 * 跳过空白消息并合并相邻重复；更早的相同内容仍保留，便于回看上下文。
 */
export function buildPromptHistory(messages: Message[], limit = 20): string[] {
  const history: string[] = [];
  for (
    let index = messages.length - 1;
    index >= 0 && history.length < limit;
    index -= 1
  ) {
    const message = messages[index];
    if (message.senderType !== "user") {
      continue;
    }
    const text = message.content.trim();
    if (text === "") {
      continue;
    }
    if (history[history.length - 1] === text) {
      continue;
    }
    history.push(text);
  }
  return history;
}

/**
 * 在历史中前进/后退一步。
 *
 * `cursor=-1` 表示未进入历史；ArrowUp 从最新（0）向更早递增，ArrowDown
 * 递减并在越过最新时恢复进入历史前保存的 `draft`。返回 null 表示不处理。
 */
export function stepPromptHistory(
  history: string[],
  cursor: number,
  draft: string,
  direction: "up" | "down",
): PromptHistoryStep | null {
  if (history.length === 0) {
    return null;
  }
  if (direction === "up") {
    if (cursor >= history.length - 1) {
      return null;
    }
    const next = cursor < 0 ? 0 : cursor + 1;
    return { cursor: next, draft, text: history[next] };
  }
  if (cursor < 0) {
    return null;
  }
  const next = cursor - 1;
  return { cursor: next, draft, text: next < 0 ? draft : history[next] };
}
