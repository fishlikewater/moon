import { useCallback, useEffect, useRef, useState } from "react";
import type { Message } from "@moon/shared";
import type { NavigateFunction } from "react-router-dom";
import { api, errorMessage } from "../api/client";
import {
  applyReactionToggle,
  summarizeReply,
} from "../components/messageInteractions";
import { buildMessageLink } from "../components/messageContextMenu";

export interface UseRoomMessageInteractionsOptions {
  roomId: number | null;
  messagesRef: { current: Message[] };
  setMessages: (updater: (current: Message[]) => Message[]) => void;
  navigate: NavigateFunction;
}

/** 消息交互：复制、复制链接、表情、跳转高亮、边聊与短时反馈。 */
export function useRoomMessageInteractions({
  roomId,
  messagesRef,
  setMessages,
  navigate,
}: UseRoomMessageInteractionsOptions) {
  const [copiedMessageId, setCopiedMessageId] = useState<number | null>(null);
  const [copiedLinkMessageId, setCopiedLinkMessageId] = useState<number | null>(
    null,
  );
  const [reactionBusyId, setReactionBusyId] = useState<number | null>(null);
  const [flashMessageId, setFlashMessageId] = useState<number | null>(null);
  const [messageNotice, setMessageNotice] = useState<string | null>(null);
  const reactionBusyRef = useRef<number | null>(null);

  // 复制与跳转高亮都是短时反馈，计时器随状态清理。
  useEffect(() => {
    if (copiedMessageId === null) {
      return;
    }
    const timer = window.setTimeout(() => setCopiedMessageId(null), 1500);
    return () => window.clearTimeout(timer);
  }, [copiedMessageId]);

  useEffect(() => {
    if (copiedLinkMessageId === null) {
      return;
    }
    const timer = window.setTimeout(() => setCopiedLinkMessageId(null), 1500);
    return () => window.clearTimeout(timer);
  }, [copiedLinkMessageId]);

  useEffect(() => {
    if (flashMessageId === null) {
      return;
    }
    const timer = window.setTimeout(() => setFlashMessageId(null), 1200);
    return () => window.clearTimeout(timer);
  }, [flashMessageId]);

  /** 房间重载：清空反馈与错误提示。 */
  const reset = useCallback(() => {
    setCopiedMessageId(null);
    setReactionBusyId(null);
    setFlashMessageId(null);
    setMessageNotice(null);
  }, []);

  // 边聊：复用或创建成员直聊，把引用原文交给直聊 composer 预填。
  const startSideChat = useCallback(
    async (message: Message) => {
      if (message.senderAgentId === null) {
        return;
      }
      setMessageNotice(null);
      try {
        const directRoom = await api.agents.directChat.create(
          message.senderAgentId,
        );
        const excerpt = summarizeReply(message.content, 500);
        navigate(`/chat/room/${directRoom.id}`, {
          state: {
            sideChat: {
              roomId: directRoom.id,
              messageId: message.id,
              excerpt,
            },
          },
        });
      } catch (cause) {
        setMessageNotice(errorMessage(cause));
      }
    },
    [navigate],
  );

  const copyMessage = useCallback(async (message: Message) => {
    try {
      await navigator.clipboard.writeText(message.content);
      setCopiedMessageId(message.id);
      setMessageNotice(null);
    } catch {
      setMessageNotice("复制失败，请手动选择文本");
    }
  }, []);

  const copyMessageLink = useCallback(async (message: Message) => {
    try {
      await navigator.clipboard.writeText(
        buildMessageLink(
          window.location.origin,
          window.location.pathname,
          message.id,
        ),
      );
      setCopiedLinkMessageId(message.id);
      setMessageNotice(null);
    } catch {
      setMessageNotice("复制链接失败，请检查剪贴板权限");
    }
  }, []);

  const toggleReaction = useCallback(
    async (messageId: number, emoji: string) => {
      if (roomId === null || reactionBusyRef.current !== null) {
        return;
      }
      const previous =
        messagesRef.current.find((message) => message.id === messageId)
          ?.reactions ?? [];
      // 先本地切换保证点击即时反馈，失败时回滚到服务端旧值。
      setMessages((current) =>
        current.map((message) =>
          message.id === messageId
            ? { ...message, reactions: applyReactionToggle(previous, emoji) }
            : message,
        ),
      );
      reactionBusyRef.current = messageId;
      setReactionBusyId(messageId);
      setMessageNotice(null);
      try {
        const { reactions } = await api.messages.toggleReaction(
          roomId,
          messageId,
          emoji,
        );
        setMessages((current) =>
          current.map((message) =>
            message.id === messageId
              ? { ...message, reactions }
              : message,
          ),
        );
      } catch (cause) {
        setMessages((current) =>
          current.map((message) =>
            message.id === messageId
              ? { ...message, reactions: previous }
              : message,
          ),
        );
        setMessageNotice(errorMessage(cause));
      } finally {
        reactionBusyRef.current = null;
        setReactionBusyId(null);
      }
    },
    [roomId, messagesRef, setMessages],
  );

  const jumpToMessage = useCallback((messageId: number) => {
    const target = document.getElementById(`message-${messageId}`);
    if (target === null) {
      setMessageNotice("原消息不在当前筛选结果中");
      return;
    }
    target.scrollIntoView?.({ behavior: "smooth", block: "center" });
    setFlashMessageId(messageId);
  }, []);

  return {
    copiedMessageId,
    copiedLinkMessageId,
    reactionBusyId,
    flashMessageId,
    messageNotice,
    setMessageNotice,
    reset,
    startSideChat,
    copyMessage,
    copyMessageLink,
    toggleReaction,
    jumpToMessage,
  };
}
