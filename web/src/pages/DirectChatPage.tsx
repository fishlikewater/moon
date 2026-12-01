import {
  memo,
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
import { Link, useLocation, useNavigate, useParams } from "react-router-dom";
import type { Agent, Message, Room } from "@moon/shared";
import { api, errorMessage } from "../api/client";
import { AgentAvatar } from "../components/AgentAvatar";
import ApprovalCard from "../components/ApprovalCard";
import {
  DEFAULT_ATTACHMENT_LIMITS,
  filterPendingFiles,
  isImageAttachment,
} from "../components/attachmentView";
import {
  buildPromptHistory,
  sideChatDraft,
  stepPromptHistory,
} from "../components/composerHistory";
import { useRoomChrome } from "../components/layout/roomChrome";
import SessionPanel from "../components/SessionPanel";
import { useRoomChat } from "../hooks/useRoomChat";
import {
  ChatTimeline,
  Composer,
  DirectDeleteDialog,
  DirectSideFacts,
  MessageRow,
  projectChatTimeline,
  useMessageCopyFeedback,
  useDirectDraft,
  type PendingAttachment,
} from "../features/chat";
import {
  appendOptimistic,
  markOptimisticFailed,
  optimisticBaseline,
  reconcileOptimistic,
  removeOptimistic,
  visibleOptimisticMessages,
  type PendingSend,
} from "../features/chat/optimistic";
import {
  ClearIcon,
  HistoryIcon,
  PanelIcon,
  SessionsIcon,
  TrashIcon,
} from "../features/chat/icons";
import { changeDirectPermissionMode } from "./directChatPermission";
import {
  SendKeyTracker,
  sendSignature,
  uploadAndSendMessage,
} from "../api/sendMessage";



function parseRoomId(raw: string | undefined): number | null {
  if (raw === undefined || !/^\d+$/.test(raw)) {
    return null;
  }
  const value = Number(raw);
  return Number.isSafeInteger(value) && value > 0 ? value : null;
}

/** 发送按钮可用性：非发送中且有正文或附件。 */
export function canSendDirectMessage(
  draft: string,
  attachmentCount: number,
  sending: boolean,
): boolean {
  return !sending && (draft.trim() !== "" || attachmentCount > 0);
}

interface DirectMessageProps {
  message: Message;
  agent: Agent;
  runId: number | null;
  isContinuation?: boolean;
  onInspectRun: (runId: number) => void;
  onLayoutChange: () => void;
}

const DIRECT_EMPTY_NAMES: ReadonlyMap<number, string> = new Map();
const DIRECT_EMPTY_MENTIONS: readonly string[] = [];
const DIRECT_NOOP = () => {};

/** 直聊消息：薄包装共享 MessageRow，保留既有导出与测试入口。 */
export const DirectMessage = memo(function DirectMessage({
  message,
  agent,
  runId,
  isContinuation = false,
  onInspectRun,
  onLayoutChange,
}: DirectMessageProps) {
  const {
    copiedId,
    copiedLinkId,
    copyFailedId,
    copyLinkFailedId,
    copyText,
    copyLink,
  } = useMessageCopyFeedback();
  return (
    <MessageRow
      message={message}
      name={message.senderType === "user" ? "我" : agent.name}
      isContinuation={isContinuation}
      isModerator={false}
      moderatorId={null}
      agentNameById={DIRECT_EMPTY_NAMES}
      quoted={undefined}
      quotedName={null}
      replyToId={null}
      mentionNames={DIRECT_EMPTY_MENTIONS}
      durationMs={null}
      runId={runId}
      onInspectRun={onInspectRun}
      onReply={DIRECT_NOOP}
      onSideChat={DIRECT_NOOP}
      onCopy={(item) => void copyText(item)}
      onCopyLink={(item) => void copyLink(item)}
      onToggleReaction={DIRECT_NOOP}
      onJumpToMessage={DIRECT_NOOP}
      copied={copiedId === message.id}
      copiedLink={copiedLinkId === message.id}
      copyFailed={copyFailedId === message.id}
      copyLinkFailed={copyLinkFailedId === message.id}
      reactionBusy={false}
      flash={false}
      onLayoutChange={onLayoutChange}
      canReply={false}
      canReact={false}
      canSideChat={false}
      alwaysShowActions
      direct
    />
  );
});

/** 空态引导：头像、人设与沙盒说明；无消息时渲染。 */
export function DirectEmptyState({ agent }: { agent: Agent }) {
  return (
    <div className="empty-state direct-empty">
      <AgentAvatar id={agent.id} name={agent.name} size="lg" />
      <p className="direct-empty-name">与 {agent.name} 对话</p>
      <p>{agent.persona}</p>
      <p className="muted">
        TA 在独立沙盒工作目录中工作，不影响智能体在其他房间的工作区。
        直接输入即可开始，无需 @ 成员。
      </p>
    </div>
  );
}

/**
 * 智能体直聊页：`/chat/room/:roomId`。
 *
 * 直聊是隐藏的单成员房间，消息、流式、会话、附件与运行详情都复用房间链路；
 * 页面只保留 1:1 需要的展示与操作，不渲染成员/讨论/委派入口。
 */
export default function DirectChatPage() {
  const { roomId: rawRoomId } = useParams<{ roomId: string }>();
  const roomId = parseRoomId(rawRoomId);
  const navigate = useNavigate();
  const location = useLocation();
  const { setChrome } = useRoomChrome();

  const [room, setRoom] = useState<Room | null>(null);
  const [agent, setAgent] = useState<Agent | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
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
  const [permissionSaving, setPermissionSaving] = useState(false);
  const [sessionPanelOpen, setSessionPanelOpen] = useState(false);
  const [clearOpen, setClearOpen] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [clearError, setClearError] = useState<string | null>(null);
  const [clearNotice, setClearNotice] = useState<string | null>(null);
  const [directSideOpen, setDirectSideOpen] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [deleteError, setDeleteError] = useState<string | null>(null);

  // 清屏统计只做短暂反馈；再次清屏会写入新提示并重置计时。
  useEffect(() => {
    if (clearNotice === null) {
      return;
    }
    const timer = window.setTimeout(() => setClearNotice(null), 4000);
    return () => window.clearTimeout(timer);
  }, [clearNotice]);

  const attachmentKeyRef = useRef(0);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const historyDraftRef = useRef("");
  const sendKeysRef = useRef(new SendKeyTracker());
  const sideToggleRef = useRef<HTMLButtonElement | null>(null);
  const sideCloseRef = useRef<HTMLButtonElement | null>(null);
  const sidebarWasOpenRef = useRef(false);
  const pendingAttachmentsRef = useRef<PendingAttachment[]>([]);
  const optimisticIdRef = useRef(0);
  const roomIdRef = useRef(roomId);

  const chat = useRoomChat(roomId, {
    onError: setError,
    collectActivities: true,
    deferScrollSettle: true,
  });
  const {
    messages,
    activeRuns,
    runningCount,
    announcement,
    unseenCount,
    stickToBottom,
    historyLoading,
    connected,
    listRef,
    onListScroll,
    onMessageLayout,
    jumpToLatest,
    mergeMessage,
    reloadMessages,
    suggestion,
    dismissSuggestion,
    runIdByMessageId,
    runDurations,
    activitiesByRun,
  } = chat;

  const activeRun = useMemo(
    () =>
      agent === null
        ? undefined
        : Object.values(activeRuns).find((run) => run.agentId === agent.id),
    [activeRuns, agent],
  );

  const displayMessages = useMemo(
    () => [...messages, ...visibleOptimisticMessages(optimisticMessages)],
    [messages, optimisticMessages],
  );

  const timeline = useMemo(
    () =>
      projectChatTimeline({
        messages: displayMessages,
        runIdByMessageId,
        runDurations,
        activitiesByRun,
      }),
    [displayMessages, runIdByMessageId, runDurations, activitiesByRun],
  );
  const inspectRun = useCallback(
    (runId: number) => navigate(`/rooms/${roomId}/runs/${runId}`),
    [navigate, roomId],
  );

  /** 点击建议：填入草稿、聚焦输入框并关闭建议条。 */
  const applySuggestion = (text: string) => {
    setDraft(text);
    dismissSuggestion();
    requestAnimationFrame(() => textareaRef.current?.focus());
  };

  const promptHistory = useMemo(
    () => buildPromptHistory(messages),
    [messages],
  );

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

  // 来自房间消息的边聊入口：预填引用后立即清掉路由 state，刷新不会重复。
  useEffect(() => {
    const state = location.state as
      | { sideChat?: { roomId?: number; messageId?: number; excerpt?: string } }
      | null;
    const sideChat = state?.sideChat;
    if (sideChat === undefined || typeof sideChat.excerpt !== "string") {
      return;
    }
    if (
      sideChat.roomId !== undefined &&
      roomId !== null &&
      sideChat.roomId !== roomId
    ) {
      navigate(location.pathname, { replace: true, state: null });
      return;
    }
    setDraft(sideChatDraft(sideChat.excerpt));
    setHistoryCursor(-1);
    historyDraftRef.current = "";
    navigate(location.pathname, { replace: true, state: null });
    requestAnimationFrame(() => textareaRef.current?.focus());
  }, [location.pathname, location.state, navigate, roomId]);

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

  // 直聊与智能体一一对应：从直聊列表里按 id 找到房间，再解析唯一成员。
  useEffect(() => {
    if (roomId === null) {
      setLoading(false);
      setError("非法的直聊地址");
      return;
    }

    let cancelled = false;
    setLoading(true);
    setError(null);
    setRoom(null);
    setAgent(null);
    void (async () => {
      try {
        const [directRooms, agents] = await Promise.all([
          api.rooms.list("direct"),
          api.agents.list(),
        ]);
        if (cancelled) {
          return;
        }
        const found = directRooms.find((candidate) => candidate.id === roomId);
        if (found === undefined) {
          setError("直聊不存在或已被删除");
          return;
        }
        const memberId = found.memberIds[0];
        const member =
          memberId === undefined
            ? null
            : (agents.find((candidate) => candidate.id === memberId) ?? null);
        if (member === null) {
          setError("直聊成员不存在");
          return;
        }
        setRoom(found);
        setAgent(member);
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
  }, [roomId]);

  // 顶栏只显示智能体身份；状态与操作收进右侧图标栏和抽屉。
  useEffect(() => {
    setChrome(
      agent === null
        ? null
        : {
            title: `与 ${agent.name} 对话`,
            backTo: "/agents",
            backLabel: "返回智能体",
          },
    );
    return () => setChrome(null);
  }, [agent, setChrome]);

  // 侧栏默认收起；打开时焦点进入浮层，关闭时还给 rail 开关，Esc 关闭。
  useEffect(() => {
    if (directSideOpen) {
      sidebarWasOpenRef.current = true;
      sideCloseRef.current?.focus();
      const closeOnEscape = (event: globalThis.KeyboardEvent) => {
        if (event.key === "Escape") {
          setDirectSideOpen(false);
        }
      };
      window.addEventListener("keydown", closeOnEscape);
      return () => window.removeEventListener("keydown", closeOnEscape);
    }
    if (sidebarWasOpenRef.current) {
      sidebarWasOpenRef.current = false;
      sideToggleRef.current?.focus();
    }
  }, [directSideOpen]);

  const confirmDelete = async () => {
    if (roomId === null || deleting || runningCount > 0) {
      return;
    }
    setDeleting(true);
    setDeleteError(null);
    try {
      await api.rooms.remove(roomId);
      clearDraft();
      navigate("/agents");
    } catch (cause) {
      setDeleteError(errorMessage(cause));
    } finally {
      setDeleting(false);
    }
  };

  const changePermissionMode = async (mode: Room["permissionMode"]) => {
    if (room === null || permissionSaving) {
      return;
    }
    setPermissionSaving(true);
    setError(null);
    try {
      const updated = await changeDirectPermissionMode(room, mode, {
        update: api.rooms.update,
      });
      if (updated !== null) {
        setRoom(updated);
      }
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setPermissionSaving(false);
    }
  };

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
    if (roomId === null || stopping || activeRun === undefined) {
      return;
    }
    setStopping(true);
    setComposerError(null);
    try {
      await api.runs.cancel(roomId, activeRun.runId);
    } catch (cause) {
      // 停止失败不本地清除运行态；让用户看到错误后重试。
      setComposerError(errorMessage(cause));
    } finally {
      setStopping(false);
    }
  };

  const submitClear = async () => {
    if (roomId === null || clearing) {
      return;
    }
    setClearing(true);
    setClearError(null);
    try {
      const result = await api.messages.cleanup(roomId, 0);
      setClearOpen(false);
      setClearNotice(
        `已清屏：删除 ${result.deleted} 条，隐藏 ${result.hidden} 条`,
      );
      await reloadMessages();
    } catch (cause) {
      setClearError(errorMessage(cause));
    } finally {
      setClearing(false);
    }
  };

  if (loading || historyLoading) {
    return (
      <section className="page">
        <p className="muted">加载中…</p>
      </section>
    );
  }

  if (error !== null || roomId === null || room === null || agent === null) {
    return (
      <section className="page">
        <p className="banner error" role="alert">
          {error ?? "直聊不可用"}
        </p>
        <Link className="back-link" to="/agents">
          返回智能体
        </Link>
      </section>
    );
  }

  return (
    <section className="page direct-page page-fixed">
      <p className="sr-only" role="status" aria-live="polite">
        {announcement}
      </p>

      <div className={`direct-layout${directSideOpen ? " side-open" : ""}`}>
        <div className="direct-main">
          <div
            className="direct-rail"
            role="toolbar"
            aria-label="对话操作"
            aria-orientation="vertical"
          >
            <button
              type="button"
              className="direct-rail-button"
              title="运行记录"
              aria-label="运行记录"
              onClick={() => navigate(`/rooms/${roomId}/runs`)}
            >
              <HistoryIcon />
            </button>
            <button
              type="button"
              className="direct-rail-button"
              title="会话"
              aria-label="会话"
              onClick={() => setSessionPanelOpen(true)}
            >
              <SessionsIcon />
            </button>
            <button
              type="button"
              className="direct-rail-button is-danger"
              title="清屏"
              aria-label="清屏"
              onClick={() => {
                setClearError(null);
                setClearNotice(null);
                setClearOpen(true);
              }}
            >
              <ClearIcon />
            </button>
            <button
              type="button"
              className="direct-rail-button is-danger"
              title="删除对话"
              aria-label="删除对话"
              onClick={() => {
                setDeleteError(null);
                setDeleteOpen(true);
              }}
            >
              <TrashIcon />
            </button>
            <button
              ref={sideToggleRef}
              type="button"
              className="direct-rail-button"
              title={directSideOpen ? "收起侧栏" : "展开侧栏"}
              aria-label={directSideOpen ? "收起侧栏" : "展开侧栏"}
              aria-expanded={directSideOpen}
              aria-controls="direct-side"
              onClick={() => setDirectSideOpen((open) => !open)}
            >
              <PanelIcon />
            </button>
          </div>

      <div className="chat-shell">
        <div className="chat-panel">
          <ChatTimeline
            rows={timeline}
            agent={agent}
            activeRuns={chat.activeRuns}
            runDurations={runDurations}
            onInspectRun={inspectRun}
            onLayoutChange={onMessageLayout}
            listRef={listRef}
            onScroll={onListScroll}
            onGeometryChange={chat.beginGeometrySettle}
            onUserScroll={chat.endGeometrySettle}
            empty={<DirectEmptyState agent={agent} />}
          />

          {!stickToBottom && (
            <button
              type="button"
              className="jump-latest"
              onClick={jumpToLatest}
              aria-label={
                unseenCount > 0
                  ? `回到最新，${unseenCount} 条未读`
                  : "回到最新"
              }
              title="回到最新"
            >
              ↓
              {unseenCount > 0 && (
                <span className="jump-latest-count">
                  {unseenCount > 99 ? "99+" : unseenCount}
                </span>
              )}
            </button>
          )}

          <ApprovalCard
            pending={chat.pendingInteractions}
            onSelect={chat.resolveInteraction}
          />

          {clearNotice !== null && (
            <p className="banner" role="status">
              {clearNotice}
            </p>
          )}

          {composerError !== null && (
            <p className="banner error" role="alert">
              {composerError}
            </p>
          )}

          <Composer
            agentName={agent.name}
            draft={draft}
            onChange={handleComposerChange}
            onKeyDown={handleComposerKeyDown}
            onPaste={handleComposerPaste}
            onSubmit={send}
            onDrop={handleComposerDrop}
            pendingAttachments={pendingAttachments}
            onPickFiles={addAttachments}
            onRemoveAttachment={removePendingAttachment}
            suggestion={suggestion}
            onUseSuggestion={applySuggestion}
            onDismissSuggestion={dismissSuggestion}
            sending={sending}
            uploading={uploading}
            running={activeRun !== undefined}
            stopping={stopping}
            onStop={() => void stopRun()}
            canSend={canSendDirectMessage(
              draft,
              pendingAttachments.length,
              sending,
            )}
            textareaRef={textareaRef}
          />
        </div>
      </div>

        </div>

        <aside id="direct-side" className="direct-side" aria-label="对话侧栏">
          <div className="room-side-top">
            <span>对话面板</span>
            <button
              ref={sideCloseRef}
              type="button"
              className="btn btn-ghost btn-sm"
              onClick={() => setDirectSideOpen(false)}
            >
              关闭
            </button>
          </div>
          <DirectSideFacts
            agent={agent}
            room={room}
            connected={connected}
            runningCount={runningCount}
            permissionSaving={permissionSaving}
            onChangePermission={(mode) => void changePermissionMode(mode)}
          />
        </aside>
      </div>

      {directSideOpen && (
        <button
          type="button"
          className="direct-side-backdrop"
          aria-label="关闭对话侧栏"
          onClick={() => setDirectSideOpen(false)}
        />
      )}

      {sessionPanelOpen && (
        <SessionPanel
          roomId={roomId}
          members={[
            {
              id: agent.id,
              name: agent.name,
              builtinRole: agent.builtinRole,
            },
          ]}
          onClose={() => setSessionPanelOpen(false)}
        />
      )}

      {clearOpen && (
        <div className="modal-layer">
          <div
            className="modal-card"
            role="dialog"
            aria-modal="true"
            aria-labelledby="direct-clear-title"
          >
            <header className="modal-head">
              <h2 id="direct-clear-title" className="card-title">
                清屏
              </h2>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                aria-label="关闭清屏对话框"
                onClick={() => setClearOpen(false)}
                disabled={clearing}
              >
                关闭
              </button>
            </header>
            <p className="muted">
              清屏会删除这段直聊的全部纯聊天消息与附件；运行记录与任务不受影响。
              有运行中的任务时无法清屏。
            </p>
            {clearError !== null && (
              <p className="banner error" role="alert">
                {clearError}
              </p>
            )}
            <div className="modal-actions">
              <button
                type="button"
                className="btn btn-secondary"
                onClick={() => setClearOpen(false)}
                disabled={clearing}
              >
                取消
              </button>
              <button
                type="button"
                className="btn btn-danger"
                onClick={() => void submitClear()}
                disabled={clearing}
              >
                {clearing ? "清理中…" : "确认清屏"}
              </button>
            </div>
          </div>
        </div>
      )}

      {deleteOpen && (
        <DirectDeleteDialog
          agentName={agent.name}
          runningCount={runningCount}
          deleting={deleting}
          error={deleteError}
          onCancel={() => setDeleteOpen(false)}
          onConfirm={() => void confirmDelete()}
        />
      )}
    </section>
  );
}
