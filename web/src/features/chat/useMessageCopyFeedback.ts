import { useCallback, useEffect, useRef, useState } from "react";
import type { Message } from "@moon/shared";
import { buildMessageLink } from "../../components/messageContextMenu";

/**
 * 直聊消息复制/链接的短时反馈：成功与失败都展示 1.5 秒后复位。
 *
 * 反馈状态按消息 id 区分，同一时间最多一条消息带反馈。
 */
export function useMessageCopyFeedback(): {
  copiedId: number | null;
  copiedLinkId: number | null;
  copyFailedId: number | null;
  copyLinkFailedId: number | null;
  copyText: (message: Message) => Promise<void>;
  copyLink: (message: Message) => Promise<void>;
} {
  const [copiedId, setCopiedId] = useState<number | null>(null);
  const [copiedLinkId, setCopiedLinkId] = useState<number | null>(null);
  const [copyFailedId, setCopyFailedId] = useState<number | null>(null);
  const [copyLinkFailedId, setCopyLinkFailedId] = useState<number | null>(null);
  const timerRef = useRef<number | null>(null);

  useEffect(
    () => () => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
      }
    },
    [],
  );

  const flash = useCallback(
    (kind: "text" | "link" | "text-failed" | "link-failed", messageId: number) => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
      }
      setCopiedId(kind === "text" ? messageId : null);
      setCopiedLinkId(kind === "link" ? messageId : null);
      setCopyFailedId(kind === "text-failed" ? messageId : null);
      setCopyLinkFailedId(kind === "link-failed" ? messageId : null);
      timerRef.current = window.setTimeout(() => {
        setCopiedId(null);
        setCopiedLinkId(null);
        setCopyFailedId(null);
        setCopyLinkFailedId(null);
      }, 1500);
    },
    [],
  );

  const copyText = useCallback(
    async (message: Message): Promise<void> => {
      try {
        await navigator.clipboard.writeText(message.content);
        flash("text", message.id);
      } catch {
        flash("text-failed", message.id);
      }
    },
    [flash],
  );

  const copyLink = useCallback(
    async (message: Message): Promise<void> => {
      try {
        await navigator.clipboard.writeText(
          buildMessageLink(
            window.location.origin,
            window.location.pathname,
            message.id,
          ),
        );
        flash("link", message.id);
      } catch {
        flash("link-failed", message.id);
      }
    },
    [flash],
  );

  return {
    copiedId,
    copiedLinkId,
    copyFailedId,
    copyLinkFailedId,
    copyText,
    copyLink,
  };
}
