import { memo, useCallback, useEffect, useMemo, useState } from "react";
import {
  Link,
  useLocation,
  useNavigate,
  useParams,
  useSearchParams,
} from "react-router-dom";
import type { Agent, Message } from "@moon/shared";
import { AgentAvatar } from "../components/AgentAvatar";
import { ChatSkeleton } from "../components/layout/ChatSkeleton";
import { sideChatDraft } from "../components/composerHistory";
import { useRoomChat } from "../hooks/useRoomChat";
import {
  latestReadableMessageId,
  useRoomReadState,
} from "../hooks/useRoomReadState";
import { useDirectComposer } from "../hooks/useDirectComposer";
import { parseRoomId, useDirectRoomLoader } from "../hooks/useDirectRoomLoader";
import { useDirectSessionActions } from "../hooks/useDirectSessionActions";
import {
  DirectChatView,
  MessageRow,
  projectChatTimeline,
  useMessageCopyFeedback,
} from "../features/chat";

/** 输入是否允许发送：非发送中，且草稿或附件至少有一项。 */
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
  const [searchParams, setSearchParams] = useSearchParams();
  const [jumpToMessageId, setJumpToMessageId] = useState<number | null>(null);
  const [flashMessageId, setFlashMessageId] = useState<number | null>(null);

  const { room, setRoom, agent, loading, error, setError } =
    useDirectRoomLoader(roomId);
  const chat = useRoomChat(roomId, {
    onError: setError,
    collectActivities: true,
    deferScrollSettle: true,
  });
  // 直聊与房间共用读位规则：前台 + 焦点 + 贴底 1 秒后才推进。
  const latestReadableId = useMemo(
    () => latestReadableMessageId(chat.messages),
    [chat.messages],
  );
  useRoomReadState(roomId, {
    listRef: chat.listRef,
    latestMessageId: latestReadableId,
    enabled: chat.connected,
    onServerState: (state) => chat.syncUnseenCount(state.unreadCount),
    onRead: chat.markSeen,
  });
  const activeRun = useMemo(
    () =>
      agent === null
        ? undefined
        : Object.values(chat.activeRuns).find(
            (run) => run.agentId === agent.id,
          ),
    [chat.activeRuns, agent],
  );
  const composer = useDirectComposer({
    roomId,
    messages: chat.messages,
    mergeMessage: chat.mergeMessage,
    activeRunId: activeRun?.runId ?? null,
  });
  const session = useDirectSessionActions({
    roomId,
    room,
    setRoom,
    setError,
    clearDraft: composer.clearDraft,
    navigate,
    reloadMessages: chat.reloadMessages,
    runningCount: chat.runningCount,
  });

  const timeline = useMemo(
    () =>
      projectChatTimeline({
        messages: composer.displayMessages,
        runIdByMessageId: chat.runIdByMessageId,
        runDurations: chat.runDurations,
        activitiesByRun: chat.activitiesByRun,
      }),
    [
      composer.displayMessages,
      chat.runIdByMessageId,
      chat.runDurations,
      chat.activitiesByRun,
    ],
  );
  const inspectRun = useCallback(
    (runId: number) => navigate(`/rooms/${roomId}/runs/${runId}`),
    [navigate, roomId],
  );

  // 命令面板/搜索跳转：历史加载后定位并高亮一次，随后清理参数。
  useEffect(() => {
    if (chat.historyLoading) {
      return;
    }
    const raw = searchParams.get("messageId");
    if (raw === null) {
      return;
    }
    const id = Number(raw);
    if (Number.isSafeInteger(id)) {
      setJumpToMessageId(id);
      setFlashMessageId(id);
    }
    const next = new URLSearchParams(searchParams);
    next.delete("messageId");
    setSearchParams(next, { replace: true });
  }, [chat.historyLoading, searchParams, setSearchParams]);

  useEffect(() => {
    if (flashMessageId === null) {
      return;
    }
    const timer = window.setTimeout(() => {
      setFlashMessageId(null);
      setJumpToMessageId(null);
    }, 1200);
    return () => window.clearTimeout(timer);
  }, [flashMessageId]);

  /** 点击建议：填入草稿、聚焦输入框并关闭建议条。 */
  const applySuggestion = (text: string) => {
    composer.setDraft(text);
    chat.dismissSuggestion();
    composer.focusTextarea();
  };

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
    composer.setDraft(sideChatDraft(sideChat.excerpt));
    composer.resetHistory();
    navigate(location.pathname, { replace: true, state: null });
    composer.focusTextarea();
  }, [
    location.pathname,
    location.state,
    navigate,
    roomId,
    composer.setDraft,
    composer.resetHistory,
    composer.focusTextarea,
  ]);

  if (loading || chat.historyLoading) {
    return (
      <section className="page">
        <ChatSkeleton />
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
    <DirectChatView
      agent={agent}
      room={room}
      roomId={roomId}
      navigate={navigate}
      rows={timeline}
      activeRuns={chat.activeRuns}
      runDurations={chat.runDurations}
      chat={chat}
      composer={composer}
      session={session}
      scroll={{
        listRef: chat.listRef,
        onScroll: chat.onListScroll,
        onLayoutChange: chat.onMessageLayout,
        onGeometryChange: chat.beginGeometrySettle,
        onUserScroll: chat.endGeometrySettle,
        stickToBottom: chat.stickToBottom,
        unseenCount: chat.unseenCount,
        onJumpToLatest: chat.jumpToLatest,
      }}
      canSend={
        agent.status !== "paused" &&
        canSendDirectMessage(
          composer.draft,
          composer.pendingAttachments.length,
          composer.sending,
        )
      }
      running={activeRun !== undefined}
      paused={agent.status === "paused"}
      suggestion={chat.suggestion}
      onUseSuggestion={applySuggestion}
      onDismissSuggestion={chat.dismissSuggestion}
      onInspectRun={inspectRun}
      jumpToMessageId={jumpToMessageId}
      flashMessageId={flashMessageId}
      empty={<DirectEmptyState agent={agent} />}
    />
  );
}
