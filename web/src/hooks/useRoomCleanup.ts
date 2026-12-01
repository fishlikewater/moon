import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Message } from "@moon/shared";
import { api, errorMessage } from "../api/client";
import { cleanupPreview, parseKeepRecent } from "../pages/roomCleanup";
import { formatCleanupResult } from "../pages/roomCleanupResult";

export interface UseRoomCleanupOptions {
  roomId: number | null;
  messages: Message[];
  reloadMessages: () => Promise<void>;
}

/** 清理历史对话框：打开/预览/焦点/Esc/提交/结果。 */
export function useRoomCleanup({
  roomId,
  messages,
  reloadMessages,
}: UseRoomCleanupOptions) {
  const [cleanupOpen, setCleanupOpen] = useState(false);
  const [keepRecentInput, setKeepRecentInput] = useState("0");
  const [cleaning, setCleaning] = useState(false);
  const [cleanupError, setCleanupError] = useState<string | null>(null);
  const [cleanupResult, setCleanupResult] = useState<string | null>(null);
  const cleanupInputRef = useRef<HTMLInputElement | null>(null);

  const openCleanup = useCallback(() => {
    setKeepRecentInput("0");
    setCleanupError(null);
    setCleanupResult(null);
    setCleanupOpen(true);
  }, []);

  const closeCleanup = useCallback(() => {
    if (cleaning) {
      return;
    }
    setCleanupOpen(false);
    setCleanupError(null);
  }, [cleaning]);

  const changeKeepRecent = useCallback((value: string) => {
    setKeepRecentInput(value);
    setCleanupError(null);
  }, []);

  const preview = useMemo(
    () => cleanupPreview(messages, parseKeepRecent(keepRecentInput) ?? 0),
    [messages, keepRecentInput],
  );

  // 模态框打开时聚焦输入并支持 Escape 关闭。
  useEffect(() => {
    if (!cleanupOpen) {
      return;
    }
    cleanupInputRef.current?.focus();
    const handleKeyDown = (event: globalThis.KeyboardEvent): void => {
      if (event.key === "Escape") {
        closeCleanup();
      }
    };
    document.addEventListener("keydown", handleKeyDown);
    return () => document.removeEventListener("keydown", handleKeyDown);
  }, [cleanupOpen, closeCleanup]);

  const submitCleanup = useCallback(async () => {
    if (roomId === null) {
      return;
    }
    const keepRecent = parseKeepRecent(keepRecentInput);
    if (keepRecent === null) {
      setCleanupError("请输入 0 到 5000 之间的整数");
      return;
    }
    setCleaning(true);
    setCleanupError(null);
    try {
      const result = await api.messages.cleanup(roomId, keepRecent);
      setCleanupResult(formatCleanupResult(result));
      setCleanupOpen(false);
      await reloadMessages();
    } catch (cause) {
      setCleanupError(errorMessage(cause));
    } finally {
      setCleaning(false);
    }
  }, [keepRecentInput, reloadMessages, roomId]);

  /** 房间重载：关闭对话框并清空输入与结果。 */
  const reset = useCallback(() => {
    setCleanupOpen(false);
    setKeepRecentInput("0");
    setCleaning(false);
    setCleanupError(null);
    setCleanupResult(null);
  }, []);

  return {
    cleanupOpen,
    keepRecentInput,
    cleaning,
    cleanupError,
    cleanupResult,
    cleanupInputRef,
    preview,
    openCleanup,
    closeCleanup,
    changeKeepRecent,
    submitCleanup,
    reset,
  };
}
