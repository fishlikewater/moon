import { useEffect, useMemo, useState } from "react";
import {
  Link,
  useNavigate,
  useParams,
  useSearchParams,
} from "react-router-dom";
import type { Message, QueueJob } from "@moon/shared";
import ApprovalCard from "../components/ApprovalCard";
import OrphanedInteractionCard from "../components/OrphanedInteractionCard";
import { canEditQueueJob } from "../components/queueView";
import SessionPanel from "../components/SessionPanel";
import { api, errorMessage } from "../api/client";
import { buildRoomChrome, useRoomChrome } from "../components/layout/roomChrome";
import { ChatSkeleton } from "../components/layout/ChatSkeleton";
import { useRoomChat } from "../hooks/useRoomChat";
import { useRoomCleanup } from "../hooks/useRoomCleanup";
import { useRoomComposer } from "../hooks/useRoomComposer";
import { useRoomContextPreview } from "../hooks/useRoomContextPreview";
import { useRoomDiscussion } from "../hooks/useRoomDiscussion";
import { useRoomFiles } from "../hooks/useRoomFiles";
import { useRoomLoader } from "../hooks/useRoomLoader";
import { useRoomMembers } from "../hooks/useRoomMembers";
import { useRoomMessageInteractions } from "../hooks/useRoomMessageInteractions";
import { useRoomMessageView } from "../hooks/useRoomMessageView";
import {
  latestReadableMessageId,
  useRoomReadState,
} from "../hooks/useRoomReadState";
import { deviceScope } from "../runtime";
import { canReviewCollaboration } from "../components/collaborationView";
import { useRoomPermission } from "../hooks/useRoomPermission";
import { useRoomQueue } from "../hooks/useRoomQueue";
import { useRoomSidebar } from "../hooks/useRoomSidebar";
import { useRoomThread } from "../hooks/useRoomThread";
import {
  HistoryIcon,
  PanelIcon,
  SessionsIcon,
  SettingsIcon,
  TrashIcon,
} from "../features/room/roomIcons";
import { CleanupDialog } from "../features/room/CleanupDialog";
import { RoomSearchPanel } from "../features/room/RoomSearchPanel";
import { RoomSettingsDrawer } from "../features/room/RoomSettingsDrawer";
import { RoomSidebar } from "../features/room/RoomSidebar";
import { RoomTimeline } from "../features/room/RoomTimeline";
import { RoomComposer } from "../features/room/RoomComposer";
import { ThreadPanel } from "../features/room/ThreadPanel";
import { buildThreadReplyCounts } from "../features/room/threadView";
import { MessageRow } from "../features/chat";
import { RoomQueueList } from "../features/room/RoomQueueList";
export { MessageRow as MessageCard };
export { RoomQueueList };
export type { RoomQueueListProps } from "../features/room/RoomQueueList";

// 合并与房间过滤属于聊天状态机（useRoomChat），这里保留原导出位置。
export { isEventForRoom, mergeMessages } from "../hooks/useRoomChat";

/** 消息筛选分组：按钮只切换类别，成员下拉是更细的覆盖条件。 */
/**
 * 房间聊天页：历史消息 + 实时增量 + 发送框。
 *
 * 服务端状态（房间/成员/历史消息）通过 API client 获取；
 * 实时增量由 `useRoomEvents` 推入同一份本地消息列表，按 id 合并去重。
 */
export default function RoomPage() {
  const { id } = useParams<{ id: string }>();
  const navigate = useNavigate();
  const roomId =
    id !== undefined && /^\d+$/.test(id) && Number(id) > 0 ? Number(id) : null;
  const { setChrome } = useRoomChrome();

  const [error, setError] = useState<string | null>(null);
  const [sessionPanelOpen, setSessionPanelOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchParams, setSearchParams] = useSearchParams();
  const [editingQueueJobId, setEditingQueueJobId] = useState<number | null>(
    null,
  );
  const [queueEditSaving, setQueueEditSaving] = useState(false);
  const [composerResetToken, setComposerResetToken] = useState(0);

  const {
    sidebarOpen,
    setSidebarOpen,
    sideTab,
    setSideTab,
    sideCloseRef,
    sideToggleRef,
    onSideTabKeyDown,
    openRunPage,
  } = useRoomSidebar({ roomId, navigate });

  const { room, agents, loading, attachmentLimits, snapshots, setRoom } =
    useRoomLoader({ roomId, setError });

  const agentNameById = useMemo(() => {
    const map = new Map<number, string>();
    for (const agent of agents) {
      map.set(agent.id, agent.name);
    }
    return map;
  }, [agents]);

  const {
    discussion,
    collaboration,
    discussionError,
    collaborationError,
    stoppingDiscussion,
    resumingDiscussion,
    stoppingCollaboration,
    collaborationActionBusy,
    discussionRunning,
    discussionParticipantNames,
    discussionStopReason,
    collaborationRunning,
    collaborationCounts,
    collaborationStopReason,
    collaborationSummary,
    reset: resetDiscussionState,
    initialize: initializeDiscussionState,
    refreshSnapshots: refreshDiscussionSnapshots,
    applyState: applyDiscussionState,
    stopDiscussion,
    resumeDiscussion,
    stopCollaboration,
    continueCollaboration,
    skipCollaborationStep,
    reworkCollaborationStep,
  } = useRoomDiscussion({ roomId, agentNameById, onError: setError });

  useEffect(() => {
    if (snapshots !== null) {
      initializeDiscussionState(snapshots.discussion, snapshots.collaboration);
    }
  }, [snapshots, initializeDiscussionState]);

  // 聊天状态机（消息/运行/实时事件）由 hook 承担；讨论与委派快照由 useRoomDiscussion 持有。
  const {
    messages,
    setMessages,
    messagesRef,
    activeRuns,
    runDurations,
    runIdByMessageId,
    activitiesByRun,
    announcement,
    unseenCount,
    pendingInteractions,
    orphanedInteractions,
    retryInteraction,
    abandonInteraction,
    suggestion,
    dismissSuggestion,
    resolveInteraction,
    stickToBottom,
    runningCount,
    contextRefreshKey,
    queueRefreshKey,
    filesRefreshKey,
    historyLoading,
    connected,
    refreshQueue,
    refreshFiles,
    listRef: messageListRef,
    onListScroll: handleMessageListScroll,
    onMessageLayout: handleMessageLayoutChange,
    jumpToLatest,
    resetStick,
    mergeMessage,
    reloadMessages,
    syncUnseenCount,
    markSeen,
  } = useRoomChat(roomId, {
    // 房间时间线在运行末尾展示活动组；活动按 run 累积，不逐条触发消息重绘。
    collectActivities: true,
    // 讨论/委派快照按 updatedAt 丢弃迟到广播，与重拉保持同一规则。
    // task 快照由任务页消费，房间页不保留副本。
    onState: applyDiscussionState,
    onResync: refreshDiscussionSnapshots,
    onError: setError,
  });

  // 已读只在页面可见、窗口有焦点且贴底停留 1 秒后推进；未读以服务端为准。
  const latestReadableId = useMemo(
    () => latestReadableMessageId(messages),
    [messages],
  );
  useRoomReadState(roomId, {
    listRef: messageListRef,
    latestMessageId: latestReadableId,
    enabled: connected,
    onServerState: (state) => syncUnseenCount(state.unreadCount),
    onRead: markSeen,
  });

  const {
    queue,
    queueError,
    queueNotice,
    cancellingQueueJobId,
    promotingQueueJobId,
    queuePauseBusy,
    queueStepBusy,
    queueStopAllBusy,
    movingQueueJobId,
    reset: resetQueueState,
    cancelQueueJob,
    toggleQueuePaused,
    promoteQueueJob,
    stepQueue,
    stopAllQueue,
    moveQueueJob,
  } = useRoomQueue({
    roomId,
    refreshKey: queueRefreshKey,
    onRefresh: refreshQueue,
  });

  const { files, filesError, setFilesError } = useRoomFiles({
    roomId,
    refreshKey: filesRefreshKey,
  });

  const {
    copiedMessageId,
    copiedLinkMessageId,
    reactionBusyId,
    flashMessageId,
    messageNotice,
    setMessageNotice,
    reset: resetInteractions,
    startSideChat,
    copyMessage,
    copyMessageLink,
    toggleReaction,
    jumpToMessage,
  } = useRoomMessageInteractions({
    roomId,
    messagesRef,
    setMessages,
    navigate,
  });

  const {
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
    reset: resetCleanupState,
  } = useRoomCleanup({ roomId, reloadMessages });



  // 房间名与返回入口收进应用顶栏，页内不再渲染大标题。
  useEffect(() => {
    setChrome(buildRoomChrome(room, roomId));
    return () => setChrome(null);
  }, [room, roomId, setChrome]);



  const { permissionSaving, changePermissionMode } = useRoomPermission({
    room,
    setRoom,
    setError,
  });


  const { members, mentionNames, builtinModerator, contextAgentId } =
    useRoomMembers({ room, agents, agentNameById });

  const {
    now,
    messageFilter,
    agentFilter,
    changeMessageFilter,
    changeAgentFilter,
    resetFilters,
    senderName,
    messageById,
    mainlineMessages,
    groupedMessages,
    runningRuns,
  } = useRoomMessageView({
    messages,
    moderatorId: builtinModerator?.id ?? null,
    agentNameById,
    activeRuns,
    runningCount,
    activitiesByRun,
    runIdByMessageId,
    resetStick,
  });

  useEffect(() => {
    if (roomId === null) {
      return;
    }
    resetCleanupState();
    resetQueueState();
    resetInteractions();
    resetDiscussionState();
    setEditingQueueJobId(null);
    setQueueEditSaving(false);
    setComposerResetToken((token) => token + 1);
    setSearchOpen(false);
    resetFilters();
  }, [
    roomId,
    resetCleanupState,
    resetQueueState,
    resetInteractions,
    resetDiscussionState,
    resetFilters,
  ]);

  // 命令面板/外部链接定位：页面与历史都就绪后跳转一次，并清理一次性参数。
  useEffect(() => {
    if (loading || historyLoading) {
      return;
    }
    const raw = searchParams.get("messageId");
    if (raw === null) {
      return;
    }
    const id = Number(raw);
    if (Number.isSafeInteger(id)) {
      if (messages.some((message) => message.id === id)) {
        jumpToMessage(id);
      } else {
        setMessageNotice("该消息不在当前视图（可能已被筛选或清理）");
      }
    }
    const next = new URLSearchParams(searchParams);
    next.delete("messageId");
    setSearchParams(next, { replace: true });
  }, [
    loading,
    historyLoading,
    messages,
    searchParams,
    setSearchParams,
    jumpToMessage,
    setMessageNotice,
  ]);

  const composer = useRoomComposer({
    roomId,
    members,
    discussionRunning,
    editingQueueJobId,
    setEditingQueueJobId,
    queueEditSaving,
    setQueueEditSaving,
    attachmentLimits,
    dismissSuggestion,
    messages: mainlineMessages,
    mergeMessage,
    reloadMessages,
    refreshQueue,
    onNotice: setMessageNotice,
    resetToken: composerResetToken,
  });

  const { contextPreview, contextLoading } = useRoomContextPreview({
    roomId,
    agentId: contextAgentId,
    refreshKey: contextRefreshKey,
  });

  const thread = useRoomThread({
    roomId,
    messages,
    mergeMessage,
    refreshKey: contextRefreshKey,
    onError: setMessageNotice,
  });
  const threadReplyCounts = useMemo(
    () => buildThreadReplyCounts(messages),
    [messages],
  );

  useEffect(() => {
    thread.close();
  }, [roomId, thread.close]);

  const openThread = (message: Message) => {
    setSettingsOpen(false);
    thread.open(message.id);
  };

  const deleteMessage = async (message: Message) => {
    if (roomId === null) {
      return;
    }
    const replyCount = threadReplyCounts.get(message.id) ?? 0;
    const prompt =
      replyCount > 0
        ? `删除根消息？话题内的 ${replyCount} 条回复会保留。`
        : "删除这条消息？";
    if (!window.confirm(prompt)) {
      return;
    }
    try {
      const updated = await api.messages.remove(roomId, message.id);
      mergeMessage(updated);
    } catch (cause) {
      setMessageNotice(errorMessage(cause));
    }
  };

  const restoreMessage = async (message: Message) => {
    if (roomId === null) {
      return;
    }
    try {
      const updated = await api.messages.restore(roomId, message.id);
      mergeMessage(updated);
    } catch (cause) {
      setMessageNotice(errorMessage(cause));
    }
  };

  const messageForQueueJob = (job: QueueJob): Message | undefined => {
    if (job.messageId === null) {
      return undefined;
    }
    return messages.find((message) => message.id === job.messageId);
  };

  const startQueueJobEdit = (job: QueueJob) => {
    const message = messageForQueueJob(job);
    if (!canEditQueueJob(job, message) || message === undefined) {
      return;
    }
    setEditingQueueJobId(job.id);
    composer.beginQueueJobEdit(message);
  };

  const cancelQueueJobEdit = () => {
    setEditingQueueJobId(null);
    composer.restoreAfterQueueJobEdit();
  };

  if (loading || historyLoading) {
    return (
      <section className="page">
        <ChatSkeleton />
      </section>
    );
  }

  if (error !== null || roomId === null) {
    return (
      <section className="page">
        <p className="banner error" role="alert">
          {error ?? "非法的房间地址"}
        </p>
        <Link className="back-link" to="/rooms">
          返回房间列表
        </Link>
      </section>
    );
  }

  return (
    <section className="page room-page page-fixed">
      <p className="sr-only" role="status" aria-live="polite">
        {announcement}
      </p>

      <div className={`room-layout${sidebarOpen ? " side-open" : ""}`}>
        <div className="room-main">
          <div
            className="room-rail"
            role="toolbar"
            aria-label="房间操作"
            aria-orientation="vertical"
          >
            <button
              type="button"
              className="room-rail-button"
              title="运行记录"
              aria-label="运行记录"
              onClick={() => openRunPage()}
            >
              <HistoryIcon />
            </button>
            <button
              type="button"
              className="room-rail-button"
              title="会话"
              aria-label="会话"
              onClick={() => setSessionPanelOpen(true)}
            >
              <SessionsIcon />
            </button>
            <button
              type="button"
              className="room-rail-button"
              title="房间设置"
              aria-label="房间设置"
              aria-expanded={settingsOpen}
              onClick={() => setSettingsOpen(true)}
            >
              <SettingsIcon />
            </button>
            <button
              type="button"
              className="room-rail-button is-danger"
              title="清理历史"
              aria-label="清理历史"
              onClick={openCleanup}
            >
              <TrashIcon />
            </button>
            <button
              ref={sideToggleRef}
              type="button"
              className="room-rail-button"
              title={sidebarOpen ? "收起侧栏" : "展开侧栏"}
              aria-label={sidebarOpen ? "收起侧栏" : "展开侧栏"}
              aria-expanded={sidebarOpen}
              aria-controls="room-side"
              onClick={() => setSidebarOpen((open) => !open)}
            >
              <PanelIcon />
            </button>
          </div>

          {discussionError !== null && (
            <p className="banner error" role="alert">
              {discussionError}
            </p>
          )}

          {collaborationError !== null && (
            <p className="banner error" role="alert">
              {collaborationError}
            </p>
          )}

      {searchOpen && (
        <RoomSearchPanel
          roomId={roomId}
          onJump={jumpToMessage}
          onClose={() => setSearchOpen(false)}
        />
      )}

      <div className="chat-shell">
        <div className="chat-panel">
          <RoomTimeline
            room={room}
            messages={mainlineMessages}
            groupedMessages={groupedMessages}
            messageById={messageById}
            agentNameById={agentNameById}
            builtinModeratorId={builtinModerator?.id ?? null}
            mentionNames={mentionNames}
            runDurations={runDurations}
            runIdByMessageId={runIdByMessageId}
            activitiesByRun={activitiesByRun}
            activeRuns={activeRuns}
            senderName={senderName}
            messageFilter={messageFilter}
            agentFilter={agentFilter}
            members={members}
            onMessageFilterChange={changeMessageFilter}
            onAgentFilterChange={changeAgentFilter}
            listRef={messageListRef}
            onScroll={handleMessageListScroll}
            onLayoutChange={handleMessageLayoutChange}
            stickToBottom={stickToBottom}
            unseenCount={unseenCount}
            onJumpToLatest={jumpToLatest}
            copiedMessageId={copiedMessageId}
            copiedLinkMessageId={copiedLinkMessageId}
            reactionBusyId={reactionBusyId}
            flashMessageId={flashMessageId}
            onInspectRun={openRunPage}
            onReply={composer.startReply}
            onOpenThread={openThread}
            onDeleteMessage={deleteMessage}
            onRestoreMessage={restoreMessage}
            threadReplyCounts={threadReplyCounts}
            onSideChat={startSideChat}
            onCopy={copyMessage}
            onCopyLink={copyMessageLink}
            onToggleReaction={toggleReaction}
            onJumpToMessage={jumpToMessage}
            onOpenSearch={() => setSearchOpen(true)}
            searchOpen={searchOpen}
          />

          {collaboration && collaboration.roomId === roomId && canReviewCollaboration(collaboration) && (
              <section className="banner banner-info" aria-label="分工待复核">
                <span className="banner-content">本轮已结束，等待启动复核</span>
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  disabled={deviceScope() === "read_only" || collaborationActionBusy || stoppingCollaboration}
                  onClick={() => void continueCollaboration()}
                >
                  开始轮次复核
                </button>
              </section>
            )}

          <ApprovalCard
            pending={pendingInteractions}
            onSelect={resolveInteraction}
          />

          <OrphanedInteractionCard
            records={orphanedInteractions}
            onRetry={retryInteraction}
            onAbandon={abandonInteraction}
          />

          {composer.composerError !== null && (
            <p className="banner error" role="alert">
              {composer.composerError}
            </p>
          )}

          {messageNotice !== null && (
            <p className="banner error" role="alert">
              {messageNotice}
            </p>
          )}

          <RoomComposer
            editingQueueJobId={editingQueueJobId}
            queueEditSaving={queueEditSaving}
            onCancelQueueJobEdit={cancelQueueJobEdit}
            attachmentInputRef={composer.attachmentInputRef}
            onFilesPicked={composer.addAttachments}
            pendingAttachments={composer.pendingAttachments}
            onRemoveAttachment={composer.removePendingAttachment}
            sending={composer.sending}
            suggestion={suggestion}
            onUseSuggestion={composer.applySuggestion}
            onDismissSuggestion={dismissSuggestion}
            discussionRunning={discussionRunning}
            replyTo={composer.replyTo}
            replyToName={
              composer.replyTo === null ? "" : senderName(composer.replyTo)
            }
            onCancelReply={() => composer.setReplyTo(null)}
            textareaRef={composer.textareaRef}
            draft={composer.draft}
            onChange={composer.handleComposerChange}
            onKeyDown={composer.handleComposerKeyDown}
            onPaste={composer.handleComposerPaste}
            onCursorChange={composer.setCursor}
            onSubmit={composer.send}
            onDrop={composer.handleComposerDrop}
            room={room}
            completionOpen={composer.completionOpen}
            completionKind={composer.completionKind}
            completionOptions={composer.completionOptions}
            activeCompletionIndex={composer.activeCompletionIndex}
            onApplyCompletion={composer.applyCompletion}
            uploading={composer.uploading}
          />
        </div>
      </div>

        </div>

        <RoomSidebar
          room={room}
          connected={connected}
          members={members}
          builtinModerator={builtinModerator}
          sideTab={sideTab}
          onSideTabChange={setSideTab}
          onSideTabKeyDown={onSideTabKeyDown}
          closeButtonRef={sideCloseRef}
          onClose={() => setSidebarOpen(false)}
          permissionSaving={permissionSaving}
          onChangePermissionMode={changePermissionMode}
          contextAgentId={contextAgentId}
          contextPreview={contextPreview}
          contextLoading={contextLoading}
          runningRuns={runningRuns}
          onOpenRun={openRunPage}
          discussion={discussion}
          discussionRunning={discussionRunning}
          discussionParticipantNames={discussionParticipantNames}
          discussionStopReason={discussionStopReason}
          stoppingDiscussion={stoppingDiscussion}
          resumingDiscussion={resumingDiscussion}
          onStopDiscussion={stopDiscussion}
          onResumeDiscussion={resumeDiscussion}
          collaboration={collaboration}
          collaborationCounts={collaborationCounts}
          collaborationRunning={collaborationRunning}
          collaborationSummary={collaborationSummary}
          agentNameById={agentNameById}
          stoppingCollaboration={stoppingCollaboration}
          collaborationActionBusy={collaborationActionBusy}
          collaborationStopReason={collaborationStopReason}
          onStopCollaboration={stopCollaboration}
          onContinueCollaboration={() => void continueCollaboration()}
          onSkipCollaborationStep={() => void skipCollaborationStep()}
          onReworkCollaborationStep={(note) =>
            void reworkCollaborationStep(note)
          }
          queue={queue}
          queueNotice={queueNotice}
          queueError={queueError}
          queuePauseBusy={queuePauseBusy}
          queueStepBusy={queueStepBusy}
          queueStopAllBusy={queueStopAllBusy}
          onToggleQueuePaused={toggleQueuePaused}
          onStepQueue={stepQueue}
          onStopAllQueue={stopAllQueue}
          messages={messages}
          now={now}
          cancellingQueueJobId={cancellingQueueJobId}
          promotingQueueJobId={promotingQueueJobId}
          movingQueueJobId={movingQueueJobId}
          editingQueueJobId={editingQueueJobId}
          queueEditSaving={queueEditSaving}
          onCancelJob={cancelQueueJob}
          onPromoteJob={promoteQueueJob}
          onMoveJob={moveQueueJob}
          onEditJob={startQueueJobEdit}
          roomId={roomId}
          files={files}
          filesError={filesError}
          onRefreshFiles={() => void refreshFiles()}
          onFilesError={setFilesError}
          onInsertMention={composer.insertMention}
        />
      </div>

      {sidebarOpen && (
        <button
          type="button"
          className="room-side-backdrop"
          aria-label="关闭房间侧栏"
          onClick={() => setSidebarOpen(false)}
        />
      )}

      {cleanupResult !== null && (
        <p className="banner success" role="status">
          {cleanupResult}
        </p>
      )}

      {sessionPanelOpen && (
        <SessionPanel
          roomId={roomId}
          members={members}
          onClose={() => setSessionPanelOpen(false)}
        />
      )}

      {settingsOpen && room !== null && (
        <RoomSettingsDrawer
          open
          room={room}
          agents={agents}
          onClose={() => setSettingsOpen(false)}
          onSaved={setRoom}
          onDeleted={() => navigate("/rooms")}
          onOpenCleanup={() => {
            setSettingsOpen(false);
            openCleanup();
          }}
        />
      )}

      {thread.rootId !== null && (
        <ThreadPanel
          open
          rootId={thread.rootId}
          root={thread.root}
          replies={thread.replies}
          messageById={messageById}
          agentNameById={agentNameById}
          builtinModeratorId={builtinModerator?.id ?? null}
          senderName={senderName}
          runIdByMessageId={runIdByMessageId}
          runDurations={runDurations}
          loading={thread.loading}
          sending={thread.sending}
          error={thread.error}
          draft={thread.draft}
          onDraftChange={thread.setDraft}
          onSend={() => void thread.send()}
          onClose={thread.close}
          onInspectRun={openRunPage}
          onCopy={copyMessage}
          onCopyLink={copyMessageLink}
          onToggleReaction={toggleReaction}
          onDeleteMessage={deleteMessage}
          onRestoreMessage={restoreMessage}
        />
      )}

      {cleanupOpen && (
        <CleanupDialog
          keepRecentInput={keepRecentInput}
          cleaning={cleaning}
          preview={preview}
          previewLoading={previewLoading}
          error={cleanupError ?? previewError}
          inputRef={cleanupInputRef}
          onKeepRecentChange={changeKeepRecent}
          onClose={closeCleanup}
          onSubmit={() => void submitCleanup()}
        />
      )}
    </section>
  );
}
