import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ChangeEvent,
  type ClipboardEvent,
  type DragEvent,
  type FormEvent,
  type KeyboardEvent,
} from "react";
import type { Message } from "@moon/shared";
import { api, errorMessage } from "../api/client";
import {
  DEFAULT_ATTACHMENT_LIMITS,
  filterPendingFiles,
  isImageAttachment,
} from "../components/attachmentView";
import { buildPromptHistory, stepPromptHistory } from "../components/composerHistory";
import {
  appendOptimistic,
  markOptimisticFailed,
  optimisticBaseline,
  reconcileOptimistic,
  removeOptimistic,
  visibleOptimisticMessages,
  type PendingSend,
} from "../features/chat/optimistic";
import { useDirectDraft, type PendingAttachment } from "../features/chat";
import {
  SendKeyTracker,
  sendSignature,
  uploadAndSendMessage,
} from "../api/sendMessage";

export interface UseDirectComposerOptions {
  roomId: number | null;
  messages: Message[];
  mergeMessage: (message: Message) => void;
  /** 当前运行 id；停止按钮依赖，未运行时为 null。 */
  activeRunId: number | null;
}

export interface DirectComposer {
  draft: string;
  setDraft: (draft: string) => void;
  clearDraft: () => void;
  pendingAttachments: readonly PendingAttachment[];
  optimisticMessages: readonly PendingSend[];
  displayMessages: Message[];
  sending: boolean;
  uploading: boolean;
  stopping: boolean;
  composerError: string | null;
  setComposerError: (error: string | null) => void;
  addAttachments: (files: FileList | File[]) => void;
  removePendingAttachment: (key: string) => void;
  handleComposerPaste: (event: ClipboardEvent<HTMLTextAreaElement>) => void;
  handleComposerDrop: (event: DragEvent<HTMLFormElement>) => void;
  handleComposerChange: (event: ChangeEvent<HTMLTextAreaElement>) => void;
  handleComposerKeyDown: (event: KeyboardEvent<HTMLTextAreaElement>) => void;
  send: (event: FormEvent<HTMLFormElement>) => Promise<void>;
  stopRun: () => Promise<void>;
  focusTextarea: () => void;
  resetHistory: () => void;
  textareaRef: React.RefObject<HTMLTextAreaElement | null>;
}

/**
 * 直聊输入与发送：草稿历史、附件、乐观消息与停止运行。
 *
 * 发送成功以服务端消息替换乐观行；失败保留失败行、恢复草稿并显示错误，
 * 切房后异步完成的结果不再写回页面。
 */
export function useDirectComposer({
  roomId,
  messages,
  mergeMessage,
  activeRunId,
}: UseDirectComposerOptions): DirectComposer {
  const { draft, setDraft, clearDraft } = useDirectDraft(roomId);
  const [historyCursor, setHistoryCursor] = useState(-1);
  const [sending, setSending] = useState(false);
  const [uploading, setUploading] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [composerError, setComposerError] = useState<string | null>(null);
  const [pendingAttachments, setPendingAttachments] = useState<
    PendingAttachment[]
  >([]);
  const [optimisticMessages, setOptimisticMessages] = useState<PendingSend[]>(
    [],
  );

  const attachmentKeyRef = useRef(0);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const historyDraftRef = useRef("");
  const sendKeysRef = useRef(new SendKeyTracker());
  const pendingAttachmentsRef = useRef<PendingAttachment[]>([]);
  const optimisticIdRef = useRef(0);
  const roomIdRef = useRef(roomId);

  useEffect(() => {
    pendingAttachmentsRef.current = pendingAttachments;
  }, [pendingAttachments]);

  // 切房丢弃上一个房间的乐观行；异步发送完成时也据此避免把结果写进新房间。
  useEffect(() => {
    roomIdRef.current = roomId;
    setOptimisticMessages((previous) =>
      previous.length === 0 ? previous : [],
    );
  }, [roomId]);

  // 服务端回显可能早于 HTTP 响应；先按 baseline/正文对账，避免长时间双行。
  useEffect(() => {
    setOptimisticMessages((previous) => {
      const next = reconcileOptimistic(previous, messages);
      return next.length === previous.length ? previous : next;
    });
  }, [messages]);

  // 离开页面时释放仍未发送的图片预览 URL。
  useEffect(() => {
    return () => {
      for (const attachment of pendingAttachmentsRef.current) {
        if (attachment.previewUrl !== null) {
          URL.revokeObjectURL(attachment.previewUrl);
        }
      }
    };
  }, []);

  const displayMessages = useMemo(
    () => [...messages, ...visibleOptimisticMessages(optimisticMessages)],
    [messages, optimisticMessages],
  );

  const promptHistory = useMemo(
    () => buildPromptHistory(messages),
    [messages],
  );

  const focusTextarea = useCallback(() => {
    requestAnimationFrame(() => textareaRef.current?.focus());
  }, []);

  /** 外部替换草稿（如边聊预填）时关闭历史浏览状态。 */
  const resetHistory = useCallback(() => {
    setHistoryCursor(-1);
    historyDraftRef.current = "";
  }, []);

  const addAttachments = useCallback((files: FileList | File[]) => {
    const { accepted, errors } = filterPendingFiles(
      pendingAttachmentsRef.current.length,
      Array.from(files),
      DEFAULT_ATTACHMENT_LIMITS,
    );
    if (errors.length > 0) {
      setComposerError(errors[0] ?? null);
    }
    if (accepted.length === 0) {
      return;
    }
    setPendingAttachments((previous) => [
      ...previous,
      ...accepted.map((file) => ({
        key: `direct-attach-${attachmentKeyRef.current++}`,
        file,
        previewUrl: isImageAttachment(file.type)
          ? URL.createObjectURL(file)
          : null,
      })),
    ]);
  }, []);

  const removePendingAttachment = useCallback((key: string) => {
    setPendingAttachments((previous) => {
      const target = previous.find((attachment) => attachment.key === key);
      if (target?.previewUrl !== null && target?.previewUrl !== undefined) {
        URL.revokeObjectURL(target.previewUrl);
      }
      return previous.filter((attachment) => attachment.key !== key);
    });
  }, []);

  const clearPendingAttachments = useCallback(() => {
    for (const attachment of pendingAttachmentsRef.current) {
      if (attachment.previewUrl !== null) {
        URL.revokeObjectURL(attachment.previewUrl);
      }
    }
    setPendingAttachments([]);
  }, []);

  const handleComposerPaste = (event: ClipboardEvent<HTMLTextAreaElement>) => {
    const files = event.clipboardData.files;
    if (files.length > 0) {
      event.preventDefault();
      addAttachments(files);
    }
  };

  const handleComposerDrop = (event: DragEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (event.dataTransfer.files.length > 0) {
      addAttachments(event.dataTransfer.files);
    }
  };

  const handleComposerChange = (event: ChangeEvent<HTMLTextAreaElement>) => {
    setDraft(event.target.value);
    setHistoryCursor(-1);
  };

  const commitHistoryDraft = (text: string) => {
    setDraft(text);
    requestAnimationFrame(() => {
      const textarea = textareaRef.current;
      if (textarea !== null) {
        textarea.focus();
        textarea.setSelectionRange(text.length, text.length);
      }
    });
  };

  const handleComposerKeyDown = (
    event: KeyboardEvent<HTMLTextAreaElement>,
  ) => {
    // 首次进入要求输入为空；已在历史中时继续向上，不受回填文本影响。
    const canStartHistory =
      draft === "" && pendingAttachments.length === 0;
    if (
      !event.shiftKey &&
      !event.nativeEvent.isComposing &&
      event.key === "ArrowUp" &&
      (historyCursor >= 0 || canStartHistory)
    ) {
      if (historyCursor < 0) {
        historyDraftRef.current = draft;
      }
      const step = stepPromptHistory(
        promptHistory,
        historyCursor,
        historyDraftRef.current,
        "up",
      );
      if (step !== null) {
        event.preventDefault();
        setHistoryCursor(step.cursor);
        commitHistoryDraft(step.text);
        return;
      }
    }
    if (
      !event.shiftKey &&
      !event.nativeEvent.isComposing &&
      event.key === "ArrowDown" &&
      historyCursor >= 0
    ) {
      const step = stepPromptHistory(
        promptHistory,
        historyCursor,
        historyDraftRef.current,
        "down",
      );
      if (step !== null) {
        event.preventDefault();
        setHistoryCursor(step.cursor);
        commitHistoryDraft(step.text);
        return;
      }
    }
  };

  const send = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (roomId === null || sending) {
      return;
    }
    const content = draft.trim();
    const attachments = pendingAttachmentsRef.current;
    if (content === "" && attachments.length === 0) {
      return;
    }

    const files = attachments.map((attachment) => attachment.file);
    const signature = sendSignature(content, files, null);
    const idempotencyKey = sendKeysRef.current.keyFor(signature);
    const localId = --optimisticIdRef.current;
    const sendRoomId = roomId;
    const lastSeq = messages[messages.length - 1]?.seq ?? 0;
    const optimistic: PendingSend = {
      message: {
        id: localId,
        roomId,
        seq: lastSeq + 1,
        senderType: "user",
        senderAgentId: null,
        status: "streaming",
        kind: "reply",
        runId: null,
        content: content === "" ? "正在发送附件…" : content,
        taskId: null,
        createdAt: Date.now(),
      },
      signature,
      baselineId: optimisticBaseline(messages),
      rawContent: content,
      attachmentCount: files.length,
    };

    setSending(true);
    setUploading(attachments.length > 0);
    setComposerError(null);
    setOptimisticMessages((previous) =>
      appendOptimistic(previous, optimistic),
    );
    setDraft("");
    setHistoryCursor(-1);
    historyDraftRef.current = "";

    try {
      const userMessage = await uploadAndSendMessage(
        {
          upload: api.attachments.upload,
          send: api.messages.send,
          remove: api.attachments.remove,
        },
        roomId,
        content,
        files,
        { idempotencyKey },
      );
      sendKeysRef.current.clear();
      if (roomIdRef.current === sendRoomId) {
        setOptimisticMessages((previous) =>
          removeOptimistic(previous, localId),
        );
        mergeMessage(userMessage);
      }
      clearPendingAttachments();
    } catch (cause) {
      if (roomIdRef.current === sendRoomId) {
        setOptimisticMessages((previous) =>
          markOptimisticFailed(previous, localId),
        );
        setDraft(draft);
        setComposerError(errorMessage(cause));
      }
    } finally {
      setUploading(false);
      setSending(false);
    }
  };

  const stopRun = async () => {
    if (roomId === null || stopping || activeRunId === null) {
      return;
    }
    setStopping(true);
    setComposerError(null);
    try {
      await api.runs.cancel(roomId, activeRunId);
    } catch (cause) {
      // 停止失败不本地清除运行态；让用户看到错误后重试。
      setComposerError(errorMessage(cause));
    } finally {
      setStopping(false);
    }
  };

  return {
    draft,
    setDraft,
    clearDraft,
    pendingAttachments,
    optimisticMessages,
    displayMessages,
    sending,
    uploading,
    stopping,
    composerError,
    setComposerError,
    addAttachments,
    removePendingAttachment,
    handleComposerPaste,
    handleComposerDrop,
    handleComposerChange,
    handleComposerKeyDown,
    send,
    stopRun,
    focusTextarea,
    resetHistory,
    textareaRef,
  };
}
