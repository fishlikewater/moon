import { useCallback, useEffect, useMemo, useState } from "react";
import type { Message } from "@moon/shared";
import { api, errorMessage } from "../api/client";
import { threadMessages } from "../features/room/threadView";

export interface UseRoomThreadOptions {
  roomId: number | null;
  messages: Message[];
  mergeMessage: (message: Message) => void;
  /** 主线历史重拉/清理后自增，用于重取当前话题。 */
  refreshKey: number;
  onError?: (message: string) => void;
}

/** 话题检查器状态：按根加载、合并实时消息、发送线程回复。 */
export function useRoomThread({
  roomId,
  messages,
  mergeMessage,
  refreshKey,
  onError,
}: UseRoomThreadOptions) {
  const [rootId, setRootId] = useState<number | null>(null);
  const [fetchedRoot, setFetchedRoot] = useState<Message | null>(null);
  const [loading, setLoading] = useState(false);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [draft, setDraft] = useState("");

  const open = useCallback((nextRootId: number) => {
    setRootId(nextRootId);
    setFetchedRoot(null);
    setError(null);
    setDraft("");
  }, []);

  const close = useCallback(() => {
    setRootId(null);
    setFetchedRoot(null);
    setError(null);
    setDraft("");
  }, []);

  useEffect(() => {
    if (roomId === null || rootId === null) {
      setLoading(false);
      return;
    }
    let cancelled = false;
    setLoading(true);
    setError(null);
    void (async () => {
      try {
        const response = await api.messages.thread(roomId, rootId);
        if (cancelled) {
          return;
        }
        setFetchedRoot(response.root);
        mergeMessage(response.root);
        for (const reply of response.replies) {
          mergeMessage(reply);
        }
      } catch (cause) {
        if (!cancelled) {
          setError(errorMessage(cause));
        }
      } finally {
        if (!cancelled) {
          setLoading(false);
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [roomId, rootId, refreshKey, mergeMessage]);

  const root = useMemo(() => {
    if (rootId === null) {
      return null;
    }
    return messages.find((message) => message.id === rootId) ?? fetchedRoot;
  }, [messages, rootId, fetchedRoot]);

  const replies = useMemo(
    () => (rootId === null ? [] : threadMessages(messages, rootId)),
    [messages, rootId],
  );

  const send = useCallback(async (): Promise<boolean> => {
    const content = draft.trim();
    if (roomId === null || rootId === null || content === "" || sending) {
      return false;
    }
    setSending(true);
    setError(null);
    try {
      const response = await api.messages.send(
        roomId,
        content,
        [],
        null,
        null,
        rootId,
      );
      mergeMessage(response.userMessage);
      setDraft("");
      return true;
    } catch (cause) {
      const message = errorMessage(cause);
      setError(message);
      onError?.(message);
      return false;
    } finally {
      setSending(false);
    }
  }, [roomId, rootId, draft, sending, mergeMessage, onError]);

  return {
    rootId,
    root,
    replies,
    loading,
    sending,
    error,
    draft,
    setDraft,
    open,
    close,
    send,
  };
}
