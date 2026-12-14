import { Fragment, type RefObject } from "react";
import type { Message, Room, RunActivity } from "@moon/shared";
import { shouldShowRoundDivider } from "../../components/collaborationView";
import type { GroupedMessage, MessageFilter } from "../../components/messageView";
import { ActivityGroup, MessageRow } from "../chat";
import { MessageRail } from "./MessageRail";
import { ChevronDownIcon } from "./roomIcons";

const MESSAGE_FILTERS: ReadonlyArray<{ key: MessageFilter; label: string }> = [
  { key: "all", label: "全部" },
  { key: "moderator", label: "主持人" },
  { key: "members", label: "成员" },
  { key: "system", label: "系统" },
];

export interface RoomTimelineMember {
  id: number;
  name: string;
}

export interface RoomTimelineProps {
  room: Room | null;
  messages: readonly Message[];
  groupedMessages: readonly GroupedMessage[];
  messageById: ReadonlyMap<number, Message>;
  agentNameById: ReadonlyMap<number, string>;
  builtinModeratorId: number | null;
  mentionNames: readonly string[];
  runDurations: Readonly<Record<number, number>>;
  runIdByMessageId: Readonly<Record<number, number>>;
  /** 运行 id → 本次连接收到的活动；历史运行没有活动。 */
  activitiesByRun: Readonly<Record<number, readonly RunActivity[]>>;
  /** 正在运行的运行集合；活动组据此显示运行中尾随。 */
  activeRuns: Readonly<Record<number, unknown>>;
  senderName: (message: Message) => string;
  messageFilter: MessageFilter;
  agentFilter: number | null;
  members: ReadonlyArray<RoomTimelineMember>;
  onMessageFilterChange: (filter: MessageFilter) => void;
  onAgentFilterChange: (agentId: number | null) => void;
  listRef: RefObject<HTMLDivElement | null>;
  onScroll: () => void;
  onLayoutChange: () => void;
  stickToBottom: boolean;
  unseenCount: number;
  onJumpToLatest: () => void;
  copiedMessageId: number | null;
  copiedLinkMessageId: number | null;
  reactionBusyId: number | null;
  flashMessageId: number | null;
  onInspectRun: (runId: number) => void;
  onReply: (message: Message) => void;
  onOpenThread?: (message: Message) => void;
  onDeleteMessage?: (message: Message) => void;
  onRestoreMessage?: (message: Message) => void;
  /** 根消息 id → 回复数；缺省时使用消息自带的 threadReplyCount。 */
  threadReplyCounts?: ReadonlyMap<number, number>;
  onSideChat: (message: Message) => void;
  onCopy: (message: Message) => void;
  onCopyLink: (message: Message) => void;
  onToggleReaction: (messageId: number, emoji: string) => void;
  onJumpToMessage: (messageId: number) => void;
  /** 打开房间内搜索面板；面板状态由页面持有。 */
  onOpenSearch: () => void;
  searchOpen: boolean;
}

/** 房间消息时间线：筛选、轮次分隔、消息卡与回到最新；滚动状态由页面持有。 */
export function RoomTimeline({
  room,
  messages,
  groupedMessages,
  messageById,
  agentNameById,
  builtinModeratorId,
  mentionNames,
  runDurations,
  runIdByMessageId,
  activitiesByRun,
  activeRuns,
  senderName,
  messageFilter,
  agentFilter,
  members,
  onMessageFilterChange,
  onAgentFilterChange,
  listRef,
  onScroll,
  onLayoutChange,
  stickToBottom,
  unseenCount,
  onJumpToLatest,
  copiedMessageId,
  copiedLinkMessageId,
  reactionBusyId,
  flashMessageId,
  onInspectRun,
  onReply,
  onOpenThread,
  onDeleteMessage,
  onRestoreMessage,
  threadReplyCounts,
  onSideChat,
  onCopy,
  onCopyLink,
  onToggleReaction,
  onJumpToMessage,
  onOpenSearch,
  searchOpen,
}: RoomTimelineProps) {
  // 步骤流锚定到该运行首个可见最终回复之前；没有回复时放在最后一条可见消息之后。
  // 锚点被筛选隐藏时不显示该运行的步骤。
  const stepsBeforeRow = new Map<number, number>();
  const stepsAfterRow = new Map<number, number>();
  {
    const firstReplyRowByRun = new Map<number, number>();
    const lastRowByRun = new Map<number, number>();
    groupedMessages.forEach(({ message }, index) => {
      const runId = message.runId ?? runIdByMessageId[message.id] ?? null;
      if (runId === null) {
        return;
      }
      lastRowByRun.set(runId, index);
      if (message.kind === "reply" && !firstReplyRowByRun.has(runId)) {
        firstReplyRowByRun.set(runId, index);
      }
    });
    for (const [rawRunId, activities] of Object.entries(activitiesByRun)) {
      if (activities.length === 0) {
        continue;
      }
      const runId = Number(rawRunId);
      const replyRow = firstReplyRowByRun.get(runId);
      if (replyRow !== undefined) {
        stepsBeforeRow.set(replyRow, runId);
        continue;
      }
      const lastRow = lastRowByRun.get(runId);
      if (lastRow !== undefined) {
        stepsAfterRow.set(lastRow, runId);
      }
    }
  }

  return (
    <>
  <div className="message-filter" role="toolbar" aria-label="消息筛选">
    {MESSAGE_FILTERS.map((filter) => {
      const active = messageFilter === filter.key && agentFilter === null;
      return (
        <button
          key={filter.key}
          type="button"
          className={active ? "filter-chip is-active" : "filter-chip"}
          aria-pressed={active}
          onClick={() => {
            onMessageFilterChange(filter.key);
          }}
        >
          {filter.label}
        </button>
      );
    })}
    <label className="message-filter-agent">
      <span className="sr-only">按成员筛选</span>
      <select
        value={agentFilter === null ? "" : String(agentFilter)}
        onChange={(event) => {
          const value = event.target.value;
          if (value === "") {
            onAgentFilterChange(null);
            return;
          }
          onAgentFilterChange(Number(value));
        }}
      >
        <option value="">全部成员</option>
        {members.map((member) => (
          <option key={member.id} value={member.id}>
            @{member.name}
          </option>
        ))}
      </select>
    </label>
    <button
      type="button"
      className="filter-chip room-search-toggle"
      aria-label="搜索消息"
      aria-expanded={searchOpen}
      onClick={onOpenSearch}
    >
      搜索
    </button>
  </div>

  <div
    className="message-list"
    ref={listRef}
    onScroll={onScroll}
  >
    {messages.length === 0 ? (
      <div className="empty-state">
        <p>
          {room?.noMentionMode === "moderator"
            ? "直接发送消息即可：内置主持人会判断直接回答、委派成员或创建任务；输入 @ 可指定成员。"
            : room?.noMentionMode === "all"
              ? "直接发送消息即可：所有伙伴会按顺序依次回复；输入 @ 可指定成员。"
              : "还没有消息。输入「@成员名 + 内容」即可让智能体在该房间工作目录中开工；需要讨论时请 @主持人 说明主题。"}
        </p>
      </div>
    ) : groupedMessages.length === 0 ? (
      <div className="empty-state">
        <p>当前筛选没有消息。</p>
        <button
          type="button"
          className="btn btn-secondary btn-sm"
          onClick={() => {
            onMessageFilterChange("all");
            onAgentFilterChange(null);
          }}
        >
          清除筛选
        </button>
      </div>
    ) : (
      groupedMessages.map(({ message, isContinuation }, index) => {
        const name = senderName(message);
        const replyToId =
          message.replyToMessageId ??
          message.discussion?.replyToMessageId ??
          null;
        const quoted =
          replyToId === null ? undefined : messageById.get(replyToId);
        const previous =
          index === 0 ? null : groupedMessages[index - 1]!.message;
        const showRoundDivider = shouldShowRoundDivider(
          message,
          previous,
        );
        const round = message.collaboration?.round ?? null;
        const threadReplyCount =
          threadReplyCounts?.get(message.id) ??
          message.threadReplyCount ??
          0;
        const runId =
          message.runId ?? runIdByMessageId[message.id] ?? null;
        const beforeRunId = stepsBeforeRow.get(index);
        const beforeActivities =
          beforeRunId === undefined ? undefined : activitiesByRun[beforeRunId];
        const afterRunId = stepsAfterRow.get(index);
        const afterActivities =
          afterRunId === undefined ? undefined : activitiesByRun[afterRunId];
        return (
          <Fragment key={message.id}>
            {showRoundDivider && round !== null && (
              <div className="round-divider" role="separator">
                <span>第 {round} 轮</span>
              </div>
            )}
            {beforeRunId !== undefined &&
              beforeActivities !== undefined &&
              beforeActivities.length > 0 && (
                <ActivityGroup
                  activities={beforeActivities}
                  running={activeRuns[beforeRunId] !== undefined}
                />
              )}
            <MessageRow
              message={message}
              name={name}
              isContinuation={isContinuation && !showRoundDivider}
              isModerator={
                builtinModeratorId !== null &&
                message.senderAgentId === builtinModeratorId
              }
              moderatorId={builtinModeratorId}
              agentNameById={agentNameById}
              quoted={quoted}
              quotedName={quoted === undefined ? null : senderName(quoted)}
              replyToId={replyToId}
              mentionNames={mentionNames}
              durationMs={
                runId === null ? null : (runDurations[runId] ?? null)
              }
              runId={runId}
              onInspectRun={onInspectRun}
              onReply={onReply}
              onOpenThread={onOpenThread}
              onDelete={onDeleteMessage}
              onRestore={onRestoreMessage}
              threadReplyCount={threadReplyCount}
              // 已软删的话题根在主时间线标记为「根消息已删除」，回复仍在面板可读。
              deletedLabel={
                threadReplyCount > 0 ? "根消息已删除" : undefined
              }
              onSideChat={onSideChat}
              onCopy={onCopy}
              onCopyLink={onCopyLink}
              onToggleReaction={onToggleReaction}
              onJumpToMessage={onJumpToMessage}
              copied={copiedMessageId === message.id}
              copiedLink={copiedLinkMessageId === message.id}
              reactionBusy={reactionBusyId === message.id}
              flash={flashMessageId === message.id}
              onLayoutChange={onLayoutChange}
            />
            {afterRunId !== undefined &&
              afterActivities !== undefined &&
              afterActivities.length > 0 && (
                <ActivityGroup
                  activities={afterActivities}
                  running={activeRuns[afterRunId] !== undefined}
                />
              )}
          </Fragment>
        );
      })
    )}
  </div>

  <MessageRail
    messages={groupedMessages.map((item) => item.message)}
    flashMessageId={flashMessageId}
    onJump={onJumpToMessage}
  />

  {!stickToBottom && (
    <button
      type="button"
      className="jump-latest"
      onClick={onJumpToLatest}
      aria-label={
        unseenCount > 0
          ? `回到最新，${unseenCount} 条未读`
          : "回到最新"
      }
      title="回到最新"
    >
      <ChevronDownIcon />
      {unseenCount > 0 && (
        <span className="jump-latest-count">
          {unseenCount > 99 ? "99+" : unseenCount}
        </span>
      )}
    </button>
  )}
      </>
  );
}
