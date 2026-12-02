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
import type { Agent, AgentStatus, Message } from "@moon/shared";
import { api, errorMessage } from "../api/client";
import {
  SendKeyTracker,
  sendSignature,
  uploadAndSendMessage,
} from "../api/sendMessage";
import {
  filterPendingFiles,
  isImageAttachment,
  type AttachmentLimits,
} from "../components/attachmentView";
import {
  buildPromptHistory,
  stepPromptHistory,
} from "../components/composerHistory";
import { composerKeyAction } from "../components/composerKeys";
import type { RoomPendingAttachment } from "../features/room/RoomComposer";

export interface RoomComposerMember {
  id: number;
  name: string;
  builtinRole: Agent["builtinRole"];
  /** 缺省视为 active；paused 成员在 @ 候选中置灰不可选。 */
  status?: AgentStatus;
}

interface RoomCompletionOption {
  key: string;
  label: string;
  description: string;
  insert: string;
  /** 置灰但保留可见；应用补全时跳过。 */
  disabled?: boolean;
}

interface ModeratorCommand {
  name: string;
  description: string;
  template: string;
}

/** `/` 命令只是一段可直接编辑的提示词模板，不读取工作区或执行命令。 */
const MODERATOR_COMMANDS: readonly ModeratorCommand[] = [
  {
    name: "计划",
    description: "拆解目标、验收标准与验证方式",
    template:
      "请为当前目标制定执行计划：\n- 目标：\n- 验收标准：\n- 验证方式：\n- 分工建议：\n",
  },
  {
    name: "委派",
    description: "安排成员并写清预期产出",
    template:
      "请安排合适的成员执行，并写清每位成员的预期产出、验收标准与复核方式。\n",
  },
  {
    name: "总结",
    description: "汇总进展、风险与下一步",
    template: "请总结当前进展、已完成项、未完成项、风险与下一步。\n",
  },
  {
    name: "评审",
    description: "安排复核并给出验收证据",
    template:
      "请安排成员复核当前产出，对照验收标准给出通过/不通过结论与可核对证据。\n",
  },
];

/**
 * @ 特殊 token：与后端提及解析一致，`@所有人` 展开全部成员（含内置主持人），
 * `@所有伙伴` 只展开普通成员（不含内置主持人）。
 */
const MENTION_SHORTCUTS: readonly RoomCompletionOption[] = [
  {
    key: "mention-all",
    label: "@所有人",
    description: "房间内全部成员（含主持人）",
    insert: "@所有人 ",
  },
  {
    key: "mention-partners",
    label: "@所有伙伴",
    description: "房间内全部普通成员（不含主持人）",
    insert: "@所有伙伴 ",
  },
];

/**
 * 找出光标前正在输入的 `@成员` 或 `/命令` token。
 *
 * 只识别以 @ 或 / 开头的连续非空白 token，避免把邮箱、路径等误判为补全。
 */
export function findCompletionTrigger(
  text: string,
  cursor: number,
): { kind: "mention" | "command"; start: number; end: number; query: string } | null {
  const clamped = Math.max(0, Math.min(cursor, text.length));
  const before = text.slice(0, clamped);
  let start = before.length;
  while (start > 0 && !/\s/.test(before[start - 1] ?? "")) {
    start -= 1;
  }
  const token = before.slice(start);

  if (token.startsWith("@")) {
    return { kind: "mention", start, end: clamped, query: token.slice(1) };
  }
  if (token.startsWith("/")) {
    return { kind: "command", start, end: clamped, query: token.slice(1) };
  }
  return null;
}

export interface UseRoomComposerOptions {
  roomId: number | null;
  members: readonly RoomComposerMember[];
  discussionRunning: boolean;
  editingQueueJobId: number | null;
  setEditingQueueJobId: (jobId: number | null) => void;
  queueEditSaving: boolean;
  setQueueEditSaving: (saving: boolean) => void;
  attachmentLimits: AttachmentLimits;
  dismissSuggestion: () => void;
  messages: Message[];
  mergeMessage: (message: Message) => void;
  reloadMessages: () => Promise<void>;
  refreshQueue: () => void;
  onNotice: (message: string | null) => void;
  /** 房间重新加载时递增；用于清空回复目标。 */
  resetToken: number;
}

/** 房间输入状态机：草稿、补全、附件、回复、编辑排队消息与发送。 */
export function useRoomComposer({
  roomId,
  members,
  discussionRunning,
  editingQueueJobId,
  setEditingQueueJobId,
  queueEditSaving,
  setQueueEditSaving,
  attachmentLimits,
  dismissSuggestion,
  messages,
  mergeMessage,
  reloadMessages,
  refreshQueue,
  onNotice,
  resetToken,
}: UseRoomComposerOptions) {
  const [draft, setDraft] = useState("");
  const [cursor, setCursor] = useState(0);
  const [historyCursor, setHistoryCursor] = useState(-1);
  const [completionIndex, setCompletionIndex] = useState(0);
  const [completionDismissed, setCompletionDismissed] = useState(false);
  const [sending, setSending] = useState(false);
  const [uploading, setUploading] = useState(false);
  const [composerError, setComposerError] = useState<string | null>(null);
  const [pendingAttachments, setPendingAttachments] = useState<
    RoomPendingAttachment[]
  >([]);
  const [replyTo, setReplyTo] = useState<Message | null>(null);

  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const attachmentInputRef = useRef<HTMLInputElement | null>(null);
  const attachmentKeyRef = useRef(0);
  const pendingAttachmentsRef = useRef<RoomPendingAttachment[]>([]);
  const historyDraftRef = useRef("");
  const sendKeysRef = useRef(new SendKeyTracker());
  const queueEditDraftBackup = useRef("");

  useEffect(() => {
    pendingAttachmentsRef.current = pendingAttachments;
  }, [pendingAttachments]);

  useEffect(() => {
    setReplyTo(null);
  }, [resetToken]);

  // 离开房间时释放仍未发送的图片预览 URL。
  useEffect(() => {
    return () => {
      for (const attachment of pendingAttachmentsRef.current) {
        if (attachment.previewUrl !== null) {
          URL.revokeObjectURL(attachment.previewUrl);
        }
      }
    };
  }, []);

  const clearPendingAttachments = useCallback(() => {
    for (const attachment of pendingAttachmentsRef.current) {
      if (attachment.previewUrl !== null) {
        URL.revokeObjectURL(attachment.previewUrl);
      }
    }
    setPendingAttachments([]);
  }, []);

  const addAttachments = useCallback(
    (files: FileList | File[]) => {
      if (sending || discussionRunning) {
        return;
      }
      const { accepted, errors } = filterPendingFiles(
        pendingAttachmentsRef.current.length,
        Array.from(files),
        attachmentLimits,
      );
      setComposerError(errors.length > 0 ? errors.join("；") : null);
      if (accepted.length === 0) {
        return;
      }
      const next = accepted.map((file) => {
        attachmentKeyRef.current += 1;
        return {
          key: `${Date.now()}-${attachmentKeyRef.current}`,
          file,
          previewUrl: isImageAttachment(file.type)
            ? URL.createObjectURL(file)
            : null,
        } satisfies RoomPendingAttachment;
      });
      setPendingAttachments((current) => [...current, ...next]);
    },
    [attachmentLimits, discussionRunning, sending],
  );

  const removePendingAttachment = (key: string) => {
    const target = pendingAttachmentsRef.current.find(
      (attachment) => attachment.key === key,
    );
    if (target?.previewUrl != null) {
      URL.revokeObjectURL(target.previewUrl);
    }
    setPendingAttachments((current) =>
      current.filter((attachment) => attachment.key !== key),
    );
  };

  const handleComposerPaste = (
    event: ClipboardEvent<HTMLTextAreaElement>,
  ) => {
    const files = event.clipboardData.files;
    if (files.length > 0) {
      event.preventDefault();
      addAttachments(files);
    }
  };

  const handleComposerDrop = (event: DragEvent<HTMLFormElement>) => {
    if (event.dataTransfer.files.length === 0) {
      return;
    }
    event.preventDefault();
    addAttachments(event.dataTransfer.files);
  };

  const promptHistory = useMemo(
    () => buildPromptHistory(messages),
    [messages],
  );

  const trigger = useMemo(
    () => findCompletionTrigger(draft, cursor),
    [draft, cursor],
  );

  const completionOptions = useMemo<RoomCompletionOption[]>(() => {
    if (trigger === null) {
      return [];
    }
    const query = trigger.query.trim().toLowerCase();

    if (trigger.kind === "mention") {
      const shortcuts = MENTION_SHORTCUTS.filter((option) =>
        option.label.slice(1).toLowerCase().includes(query),
      );
      return [
        ...shortcuts,
        ...members
          .filter((member) => member.name.toLowerCase().includes(query))
          .map((member) => {
            const paused = member.status === "paused";
            return {
              key: `mention-${member.id}`,
              label: `@${member.name}`,
              description: paused
                ? "已暂停，恢复后可 @"
                : member.builtinRole === "moderator"
                  ? "内置主持人 · 自动接管或编排"
                  : "房间成员",
              insert: `@${member.name} `,
              ...(paused ? { disabled: true } : {}),
            };
          }),
      ];
    }

    return MODERATOR_COMMANDS.filter(
      (command) =>
        command.name.toLowerCase().includes(query) ||
        command.description.toLowerCase().includes(query),
    ).map((command) => ({
      key: `command-${command.name}`,
      label: `/${command.name}`,
      description: command.description,
      insert: command.template,
    }));
  }, [trigger, members]);

  const completionOpen =
    trigger !== null && !completionDismissed && completionOptions.length > 0;
  const activeCompletionIndex = Math.min(
    completionIndex,
    Math.max(0, completionOptions.length - 1),
  );

  const commitDraft = (value: string, nextCursor: number) => {
    setDraft(value);
    setCursor(nextCursor);
    setCompletionDismissed(false);
    setCompletionIndex(0);
    requestAnimationFrame(() => {
      const textarea = textareaRef.current;
      if (textarea !== null) {
        textarea.focus();
        textarea.setSelectionRange(nextCursor, nextCursor);
      }
    });
  };

  const insertMention = (name: string) => {
    const next =
      draft === ""
        ? `@${name} `
        : `${draft.replace(/\s*$/, " ")}@${name} `;
    commitDraft(next, next.length);
  };

  const applyCompletion = (option: RoomCompletionOption) => {
    if (trigger === null || option.disabled) {
      return;
    }
    const next = `${draft.slice(0, trigger.start)}${option.insert}${draft.slice(trigger.end)}`;
    commitDraft(next, trigger.start + option.insert.length);
  };

  const handleComposerChange = (
    event: ChangeEvent<HTMLTextAreaElement>,
  ): void => {
    setDraft(event.target.value);
    setCursor(event.target.selectionStart);
    setCompletionDismissed(false);
    setCompletionIndex(0);
    setHistoryCursor(-1);
  };

  const handleComposerKeyDown = (
    event: KeyboardEvent<HTMLTextAreaElement>,
  ): void => {
    const historyAllowed =
      !event.shiftKey &&
      !event.nativeEvent.isComposing &&
      !completionOpen &&
      editingQueueJobId === null;
    if (historyAllowed && event.key === "ArrowUp") {
      // 首次进入要求输入为空；已在历史中时继续向上，不受回填文本影响。
      const canStartHistory = draft === "" && pendingAttachments.length === 0;
      if (historyCursor >= 0 || canStartHistory) {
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
          commitDraft(step.text, step.text.length);
          return;
        }
      }
    }
    if (
      historyAllowed &&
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
        commitDraft(step.text, step.text.length);
        return;
      }
    }
    const keyAction = composerKeyAction({
      key: event.key,
      shiftKey: event.shiftKey,
      isComposing: event.nativeEvent.isComposing,
      completionOpen,
    });
    if (keyAction === "send") {
      event.preventDefault();
      event.currentTarget.form?.requestSubmit();
      return;
    }
    if (keyAction === "completion") {
      event.preventDefault();
      const option = completionOptions[activeCompletionIndex];
      if (option !== undefined) {
        applyCompletion(option);
      }
      return;
    }
    if (keyAction === "newline" || !completionOpen) {
      return;
    }

    if (event.key === "ArrowDown") {
      event.preventDefault();
      setCompletionIndex((current) =>
        (current + 1) % completionOptions.length,
      );
      return;
    }
    if (event.key === "ArrowUp") {
      event.preventDefault();
      setCompletionIndex(
        (current) =>
          (current - 1 + completionOptions.length) %
          completionOptions.length,
      );
      return;
    }
    if (event.key === "Tab") {
      event.preventDefault();
      const option = completionOptions[activeCompletionIndex];
      if (option !== undefined) {
        applyCompletion(option);
      }
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      setCompletionDismissed(true);
    }
  };

  const send = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (roomId === null || sending || discussionRunning) {
      return;
    }
    if (editingQueueJobId !== null) {
      const content = draft.trim();
      if (content === "" || queueEditSaving) {
        return;
      }
      setQueueEditSaving(true);
      setComposerError(null);
      try {
        await api.rooms.patchQueueJob(roomId, editingQueueJobId, content);
        setEditingQueueJobId(null);
        setDraft("");
        setHistoryCursor(-1);
        historyDraftRef.current = "";
        refreshQueue();
        await reloadMessages();
      } catch (cause) {
        setComposerError(errorMessage(cause));
      } finally {
        setQueueEditSaving(false);
      }
      return;
    }
    const content = draft.trim();
    const attachments = pendingAttachmentsRef.current;
    if (content === "" && attachments.length === 0) {
      return;
    }

    setSending(true);
    setUploading(attachments.length > 0);
    setComposerError(null);
    const files = attachments.map((attachment) => attachment.file);
    const replyToId = replyTo?.id ?? null;
    const idempotencyKey = sendKeysRef.current.keyFor(
      sendSignature(content, files, replyToId),
    );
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
        { replyToId, idempotencyKey },
      );
      sendKeysRef.current.clear();
      mergeMessage(userMessage);
      refreshQueue();
      setDraft("");
      setHistoryCursor(-1);
      historyDraftRef.current = "";
      setReplyTo(null);
      clearPendingAttachments();
    } catch (cause) {
      setComposerError(errorMessage(cause));
    } finally {
      setUploading(false);
      setSending(false);
    }
  };

  const startReply = useCallback(
    (message: Message) => {
      setReplyTo(message);
      onNotice(null);
      textareaRef.current?.focus();
    },
    [onNotice],
  );

  /** 点击建议：填入草稿、聚焦输入框并关闭建议条。 */
  const applySuggestion = (text: string) => {
    setDraft(text);
    dismissSuggestion();
    requestAnimationFrame(() => textareaRef.current?.focus());
  };

  /** 队列编辑开始：备份当前草稿并回填消息内容。 */
  const beginQueueJobEdit = (message: Message) => {
    queueEditDraftBackup.current = draft;
    setDraft(message.content);
    setHistoryCursor(-1);
    historyDraftRef.current = "";
    setReplyTo(null);
    setComposerError(null);
    setCompletionDismissed(true);
    clearPendingAttachments();
    window.requestAnimationFrame(() => {
      const textarea = textareaRef.current;
      if (textarea !== null) {
        textarea.focus();
        textarea.setSelectionRange(
          message.content.length,
          message.content.length,
        );
      }
    });
  };

  /** 取消队列编辑：恢复进入编辑前的草稿。 */
  const restoreAfterQueueJobEdit = () => {
    setDraft(queueEditDraftBackup.current);
    setHistoryCursor(-1);
    historyDraftRef.current = "";
    setComposerError(null);
  };

  return {
    draft,
    cursor,
    setCursor,
    completionOpen,
    completionKind: trigger?.kind ?? null,
    completionOptions,
    activeCompletionIndex,
    pendingAttachments,
    sending,
    uploading,
    composerError,
    replyTo,
    setReplyTo,
    textareaRef,
    attachmentInputRef,
    handleComposerChange,
    handleComposerKeyDown,
    handleComposerPaste,
    handleComposerDrop,
    addAttachments,
    removePendingAttachment,
    clearPendingAttachments,
    applyCompletion,
    applySuggestion,
    startReply,
    insertMention,
    send,
    beginQueueJobEdit,
    restoreAfterQueueJobEdit,
  };
}
