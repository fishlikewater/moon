import type { ContextMenuItem } from "./contextMenuCore";
import { REACTION_EMOJIS } from "./messageInteractions";

export type MessageMenuOptions = {
  canReply: boolean;
  canReact: boolean;
  /** 可打开/开始话题；直聊与线程回复为 false。 */
  canThread?: boolean;
  /** 可单条软删；结构化与已删除消息为 false。 */
  canDelete?: boolean;
  runId: number | null;
  /** 智能体消息的成员名；提供时菜单增加「与 <成员> 边聊」。 */
  sideChatLabel?: string | null;
};

export type MessageMenuHandlers = {
  onReply: () => void;
  onCopy: () => void;
  onCopyLink: () => void;
  onToggleReaction: (emoji: string) => void;
  onOpenThread?: () => void;
  onDelete?: () => void;
  onInspectRun: () => void;
  onSideChat?: () => void;
};

/** 消息锚点与消息 article 的 `id` 保持一致：`#message-<id>`。 */
export function buildMessageLink(
  origin: string,
  pathname: string,
  messageId: number,
): string {
  const base = origin.endsWith("/") ? origin.slice(0, -1) : origin;
  return `${base}${pathname}#message-${messageId}`;
}

/**
 * 房间与直聊共用同一菜单构造函数：房间多出回复与表情，直聊只有复制类项；
 * 执行详情取决于 runId，分隔符只在后面确实有项时加入。
 */
export function buildMessageMenuItems(
  options: MessageMenuOptions,
  handlers: MessageMenuHandlers,
): ContextMenuItem[] {
  const items: ContextMenuItem[] = [];
  if (options.canReply) {
    items.push({
      kind: "item",
      id: "reply",
      label: "回复",
      onSelect: handlers.onReply,
    });
  }
  if (options.canThread && handlers.onOpenThread !== undefined) {
    items.push({
      kind: "item",
      id: "thread",
      label: "在话题中回复",
      onSelect: handlers.onOpenThread,
    });
  }
  if (
    options.sideChatLabel != null &&
    options.sideChatLabel.trim() !== "" &&
    handlers.onSideChat !== undefined
  ) {
    items.push({
      kind: "item",
      id: "side-chat",
      label: `与 ${options.sideChatLabel} 边聊`,
      onSelect: handlers.onSideChat,
    });
  }
  items.push({
    kind: "item",
    id: "copy",
    label: "复制文本",
    onSelect: handlers.onCopy,
  });
  items.push({
    kind: "item",
    id: "copy-link",
    label: "复制消息链接",
    onSelect: handlers.onCopyLink,
  });
  if (options.canDelete && handlers.onDelete !== undefined) {
    items.push({
      kind: "item",
      id: "delete",
      label: "删除消息",
      danger: true,
      onSelect: handlers.onDelete,
    });
  }
  if (options.canReact) {
    items.push({ kind: "separator", id: "sep-actions" });
    for (const emoji of REACTION_EMOJIS) {
      items.push({
        kind: "item",
        id: `reaction:${emoji}`,
        label: emoji,
        onSelect: () => handlers.onToggleReaction(emoji),
      });
    }
  }
  if (options.runId !== null) {
    items.push({ kind: "separator", id: "sep-inspect" });
    items.push({
      kind: "item",
      id: "inspect-run",
      label: "执行详情",
      onSelect: handlers.onInspectRun,
    });
  }
  return items;
}
