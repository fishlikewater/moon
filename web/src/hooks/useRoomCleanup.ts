import { useCallback, useEffect, useRef, useState } from "react";
import type { MessageCleanupPreview } from "@moon/shared";
import { api, errorMessage } from "../api/client";
import { parseKeepRecent } from "../pages/roomCleanup";
import { formatCleanupResult } from "../pages/roomCleanupResult";

export interface UseRoomCleanupOptions {
  roomId: number | null;
  reloadMessages: () => Promise<void>;
}

const EMPTY_PREVIEW: MessageCleanupPreview = {
  deleting: 0,
  keeping: 0,
  eligible: 0,
  hidden: 0,
};

/** 清理历史对话框：服务端预览、焦点/Esc/提交/结果。 */
export function useRoomCleanup({
  roomId,
  reloadMessages,
}: UseRoomCleanupOptions) {
  const [cleanupOpen, setCleanupOpen] = useState(false);
  const [keepRecentInput, setKeepRecentInput] = useState("0");
  const [cleaning, setCleaning] = useState(false);
  const [cleanupError, setCleanupError] = useState<string | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [preview, setPreview] = useState<MessageCleanupPreview>(EMPTY_PREVIEW);
  const [cleanupResult, setCleanupResult] = useState<string | null>(null);
  const cleanupInputRef = useRef<HTMLInputElement | null>(null);

  const openCleanup = useCallback(() => {
    setKeepRecentInput("0");
    setCleanupError(null);
    setPreviewError(null);
    setPreview(EMPTY_PREVIEW);
    setCleanupResult(null);
    setCleanupOpen(true);
  }, []);

  const closeCleanup = useCallback(() => {
    if (cleaning) {
      return;
    }
    setCleanupOpen(false);
    setCleanupError(null);
    setPreviewError(null);
  }, [cleaning]);

  const changeKeepRecent = useCallback((value: string) => {
    setKeepRecentInput(value);
    setCleanupError(null);
    setPreviewError(null);
  }, []);

  // 预览与提交共用服务端口径；输入非法时不发请求。
  useEffect(() => {
    if (!cleanupOpen || roomId === null) {
      return;
    }
    const keepRecent = parseKeepRecent(keepRecentInput);
    if (keepRecent === null) {
      setPreviewLoading(false);
      setPreviewError("请输入 0 到 5000 之间的整数");
      return;
    }
    let cancelled = false;
    setPreviewLoading(true);
    setPreviewError(null);
    void (async () => {
      try {
        const next = await api.messages.cleanupPreview(roomId, keepRecent);
        if (!cancelled) {
          setPreview(next);
        }
      } catch (cause) {
        if (!cancelled) {
          setPreviewError(errorMessage(cause));
        }
      } finally {
        if (!cancelled) {
          setPreviewLoading(false);
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [cleanupOpen, roomId, keepRecentInput]);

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

  /** 房间重载：关闭对话框并清空输入、预览与结果。 */
  const reset = useCallback(() => {
    setCleanupOpen(false);
    setKeepRecentInput("0");
    setCleaning(false);
    setCleanupError(null);
    setPreviewError(null);
    setPreviewLoading(false);
    setPreview(EMPTY_PREVIEW);
    setCleanupResult(null);
  }, []);

  return {
    cleanupOpen,
    keepRecentInput,
    cleaning,
    cleanupError,
    previewError,
    previewLoading,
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
