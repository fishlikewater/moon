import type { ReactNode, RefObject } from "react";
import type { Agent, Room, RoomSuggestion, TimelineEntry } from "@moon/shared";
import type { NavigateFunction } from "react-router-dom";
import ApprovalCard from "../../components/ApprovalCard";
import OrphanedInteractionCard from "../../components/OrphanedInteractionCard";
import SessionPanel from "../../components/SessionPanel";
import type { useRoomChat } from "../../hooks/useRoomChat";
import type { DirectComposer } from "../../hooks/useDirectComposer";
import type { DirectSessionActions } from "../../hooks/useDirectSessionActions";
import { Composer } from "./Composer";
import { ChatTimeline } from "./ChatTimeline";
import { DirectDeleteDialog } from "./DirectDeleteDialog";
import { DirectSideFacts } from "./DirectSideFacts";
import {
  ClearIcon,
  HistoryIcon,
  PanelIcon,
  SessionsIcon,
  TrashIcon,
} from "./icons";

export interface DirectChatViewScroll {
  listRef: RefObject<HTMLDivElement | null>;
  onScroll: () => void;
  onLayoutChange: () => void;
  onGeometryChange?: () => void;
  onUserScroll?: (up: boolean) => void;
  stickToBottom: boolean;
  unseenCount: number;
  onJumpToLatest: () => void;
}

export interface DirectChatViewProps {
  agent: Agent;
  room: Room;
  roomId: number;
  navigate: NavigateFunction;
  rows: readonly TimelineEntry[];
  activeRuns: ReturnType<typeof useRoomChat>["activeRuns"];
  runDurations: Readonly<Record<number, number>>;
  chat: ReturnType<typeof useRoomChat>;
  composer: DirectComposer;
  session: DirectSessionActions;
  scroll: DirectChatViewScroll;
  canSend: boolean;
  running: boolean;
  /** 智能体已暂停：显示提示并禁用输入，停止运行仍可用。 */
  paused: boolean;
  suggestion: RoomSuggestion | null;
  onUseSuggestion: (text: string) => void;
  onDismissSuggestion: () => void;
  onInspectRun: (runId: number) => void;
  /** 命令面板/搜索跳转：定位并高亮指定消息。 */
  jumpToMessageId?: number | null;
  flashMessageId?: number | null;
  empty: ReactNode;
}

/** 直聊视图：装配轨道、时间线、侧栏与对话框；状态与事件全部来自页面 hooks。 */
export function DirectChatView({
  agent,
  room,
  roomId,
  navigate,
  rows,
  activeRuns,
  runDurations,
  chat,
  composer,
  session,
  scroll,
  canSend,
  running,
  paused,
  suggestion,
  onUseSuggestion,
  onDismissSuggestion,
  onInspectRun,
  jumpToMessageId,
  flashMessageId,
  empty,
}: DirectChatViewProps) {
  return (
    <section className="page direct-page page-fixed">
      <p className="sr-only" role="status" aria-live="polite">
        {chat.announcement}
      </p>

      <div className={`direct-layout${session.directSideOpen ? " side-open" : ""}`}>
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
              onClick={() => session.setSessionPanelOpen(true)}
            >
              <SessionsIcon />
            </button>
            <button
              type="button"
              className="direct-rail-button is-danger"
              title="清屏"
              aria-label="清屏"
              onClick={() => {
                session.setClearError(null);
                session.setClearNotice(null);
                session.setClearOpen(true);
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
                session.setDeleteError(null);
                session.setDeleteOpen(true);
              }}
            >
              <TrashIcon />
            </button>
            <button
              ref={session.sideToggleRef}
              type="button"
              className="direct-rail-button"
              title={session.directSideOpen ? "收起侧栏" : "展开侧栏"}
              aria-label={session.directSideOpen ? "收起侧栏" : "展开侧栏"}
              aria-expanded={session.directSideOpen}
              aria-controls="direct-side"
              onClick={() => session.setDirectSideOpen((open) => !open)}
            >
              <PanelIcon />
            </button>
          </div>

          <div className="chat-shell">
            <div className="chat-panel">
              <ChatTimeline
                rows={rows}
                agent={agent}
                activeRuns={activeRuns}
                runDurations={runDurations}
                onInspectRun={onInspectRun}
                onLayoutChange={scroll.onLayoutChange}
                listRef={scroll.listRef}
                onScroll={scroll.onScroll}
                onGeometryChange={scroll.onGeometryChange}
                onUserScroll={scroll.onUserScroll}
                jumpToMessageId={jumpToMessageId}
                flashMessageId={flashMessageId}
                empty={empty}
              />

              {!scroll.stickToBottom && (
                <button
                  type="button"
                  className="jump-latest"
                  onClick={scroll.onJumpToLatest}
                  aria-label={
                    scroll.unseenCount > 0
                      ? `回到最新，${scroll.unseenCount} 条未读`
                      : "回到最新"
                  }
                  title="回到最新"
                >
                  ↓
                  {scroll.unseenCount > 0 && (
                    <span className="jump-latest-count">
                      {scroll.unseenCount > 99 ? "99+" : scroll.unseenCount}
                    </span>
                  )}
                </button>
              )}

              <ApprovalCard
                pending={chat.pendingInteractions}
                onSelect={chat.resolveInteraction}
              />

              <OrphanedInteractionCard
                records={chat.orphanedInteractions}
                onRetry={chat.retryInteraction}
                onAbandon={chat.abandonInteraction}
              />

              {session.clearNotice !== null && (
                <p className="banner" role="status">
                  {session.clearNotice}
                </p>
              )}

              {composer.composerError !== null && (
                <p className="banner error" role="alert">
                  {composer.composerError}
                </p>
              )}

              {paused && (
                <p className="banner" role="status">
                  该智能体已暂停，恢复后可继续发送。
                </p>
              )}

              <Composer
                agentName={agent.name}
                draft={composer.draft}
                onChange={composer.handleComposerChange}
                onKeyDown={composer.handleComposerKeyDown}
                onPaste={composer.handleComposerPaste}
                onSubmit={composer.send}
                onDrop={composer.handleComposerDrop}
                pendingAttachments={composer.pendingAttachments}
                onPickFiles={composer.addAttachments}
                onRemoveAttachment={composer.removePendingAttachment}
                suggestion={suggestion}
                onUseSuggestion={onUseSuggestion}
                onDismissSuggestion={onDismissSuggestion}
                sending={composer.sending}
                uploading={composer.uploading}
                running={running}
                stopping={composer.stopping}
                onStop={() => void composer.stopRun()}
                canSend={canSend}
                disabled={paused}
                textareaRef={composer.textareaRef}
              />
            </div>
          </div>
        </div>

        <aside id="direct-side" className="direct-side" aria-label="对话侧栏">
          <div className="room-side-top">
            <span>对话面板</span>
            <button
              ref={session.sideCloseRef}
              type="button"
              className="btn btn-ghost btn-sm"
              onClick={() => session.setDirectSideOpen(false)}
            >
              关闭
            </button>
          </div>
          <DirectSideFacts
            agent={agent}
            room={room}
            connected={chat.connected}
            runningCount={chat.runningCount}
            permissionSaving={session.permissionSaving}
            onChangePermission={(mode) => void session.changePermissionMode(mode)}
          />
        </aside>
      </div>

      {session.directSideOpen && (
        <button
          type="button"
          className="direct-side-backdrop"
          aria-label="关闭对话侧栏"
          onClick={() => session.setDirectSideOpen(false)}
        />
      )}

      {session.sessionPanelOpen && (
        <SessionPanel
          roomId={roomId}
          members={[
            {
              id: agent.id,
              name: agent.name,
              builtinRole: agent.builtinRole,
            },
          ]}
          onClose={() => session.setSessionPanelOpen(false)}
        />
      )}

      {session.clearOpen && (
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
                onClick={() => session.setClearOpen(false)}
                disabled={session.clearing}
              >
                关闭
              </button>
            </header>
            <p className="muted">
              清屏会删除这段直聊的全部纯聊天消息与附件；运行记录与任务不受影响。
              有运行中的任务时无法清屏。
            </p>
            {session.clearError !== null && (
              <p className="banner error" role="alert">
                {session.clearError}
              </p>
            )}
            <div className="modal-actions">
              <button
                type="button"
                className="btn btn-secondary"
                onClick={() => session.setClearOpen(false)}
                disabled={session.clearing}
              >
                取消
              </button>
              <button
                type="button"
                className="btn btn-danger"
                onClick={() => void session.submitClear()}
                disabled={session.clearing}
              >
                {session.clearing ? "清理中…" : "确认清屏"}
              </button>
            </div>
          </div>
        </div>
      )}

      {session.deleteOpen && (
        <DirectDeleteDialog
          agentName={agent.name}
          runningCount={chat.runningCount}
          deleting={session.deleting}
          error={session.deleteError}
          onCancel={() => session.setDeleteOpen(false)}
          onConfirm={() => void session.confirmDelete()}
        />
      )}
    </section>
  );
}
