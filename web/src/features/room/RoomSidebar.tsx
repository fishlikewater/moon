import type { KeyboardEvent, RefObject } from "react";
import { Link } from "react-router-dom";
import type {
  Agent,
  CollaborationAssignment,
  CollaborationBatch,
  ContextPreview,
  Discussion,
  Message,
  QueueJob,
  QueueSnapshot,
  Room,
  RoomFiles,
} from "@moon/shared";
import { errorMessage } from "../../api/client";
import { AgentAvatar } from "../../components/AgentAvatar";
import { formatFileSize } from "../../components/attachmentView";
import {
  assignmentStatusLabel,
  collaborationStatusLabel,
  formatCollaborationRound,
  type CollaborationAssignmentCounts,
} from "../../components/collaborationView";
import {
  formatContextMetric,
  formatContextSummary,
} from "../../components/contextView";
import {
  discussionStatusLabel,
  formatDiscussionRound,
  isResumableDiscussion,
  plainDiscussionSummary,
} from "../../components/discussionView";
import { fileDownloadUrl } from "../../components/filesView";
import { formatElapsed } from "../../components/messageView";
import { queueHeadline } from "../../components/queueView";
import {
  ROOM_SIDE_TABS,
  type RoomSideTab,
} from "../../components/roomSidebarTabs";
import { downloadAuthorized } from "../../hooks/useAuthorizedResource";
import type { ActiveRun } from "../../hooks/roomChatReducer";
import { noMentionModeLabel } from "./noMentionMode";
import { RoomQueueList } from "./RoomQueueList";

export interface RoomSidebarMember {
  id: number;
  name: string;
  builtinRole: Agent["builtinRole"];
}

export interface RoomRunningRun extends ActiveRun {
  name: string;
  elapsedMs: number;
}

export interface RoomSidebarProps {
  room: Room | null;
  connected: boolean;
  members: ReadonlyArray<RoomSidebarMember>;
  builtinModerator: RoomSidebarMember | null;
  sideTab: RoomSideTab;
  onSideTabChange: (tab: RoomSideTab) => void;
  onSideTabKeyDown: (event: KeyboardEvent<HTMLButtonElement>) => void;
  closeButtonRef: RefObject<HTMLButtonElement | null>;
  onClose: () => void;
  permissionSaving: boolean;
  onChangePermissionMode: (mode: Room["permissionMode"]) => void;
  contextAgentId: number | null;
  contextPreview: ContextPreview | null;
  contextLoading: boolean;
  runningRuns: ReadonlyArray<RoomRunningRun>;
  onOpenRun: (runId?: number) => void;
  discussion: Discussion | null;
  discussionRunning: boolean;
  discussionParticipantNames: string;
  discussionStopReason: string | null;
  stoppingDiscussion: boolean;
  resumingDiscussion: boolean;
  onStopDiscussion: () => void;
  onResumeDiscussion: () => void;
  collaboration: CollaborationBatch | null;
  collaborationCounts: CollaborationAssignmentCounts;
  collaborationRunning: boolean;
  collaborationRoundAssignments: ReadonlyArray<CollaborationAssignment>;
  collaborationSummary: string;
  agentNameById: ReadonlyMap<number, string>;
  stoppingCollaboration: boolean;
  collaborationStopReason: string | null;
  onStopCollaboration: () => void;
  queue: QueueSnapshot | null;
  queueNotice: string | null;
  queueError: boolean;
  queuePauseBusy: boolean;
  queueStepBusy: boolean;
  queueStopAllBusy: boolean;
  onToggleQueuePaused: () => void;
  onStepQueue: () => void;
  onStopAllQueue: () => void;
  messages: Message[];
  now: number;
  cancellingQueueJobId: number | null;
  promotingQueueJobId: number | null;
  movingQueueJobId: number | null;
  editingQueueJobId: number | null;
  queueEditSaving: boolean;
  onCancelJob: (jobId: number) => void;
  onPromoteJob: (jobId: number) => void;
  onMoveJob: (jobId: number, direction: "up" | "down") => void;
  onEditJob: (job: QueueJob) => void;
  roomId: number;
  files: RoomFiles | null;
  filesError: string | null;
  onRefreshFiles: () => void;
  onFilesError: (message: string) => void;
  onInsertMention: (name: string) => void;
}

const PERMISSION_MODE_LABELS: Record<Room["permissionMode"], string> = {
  plan: "计划模式",
  auto: "自主模式",
  full: "完全访问",
};

const PERMISSION_MODE_HINTS: Record<Room["permissionMode"], string> = {
  plan: "只读规划，不写文件",
  auto: "可读写，危险操作受拦截",
  full: "无审批、无沙箱",
};

/** 房间右侧浮层：概览、队列、文件与成员面板；数据与回调由页面提供。 */
export function RoomSidebar({
  room,
  connected,
  members,
  builtinModerator,
  sideTab,
  onSideTabChange,
  onSideTabKeyDown,
  closeButtonRef,
  onClose,
  permissionSaving,
  onChangePermissionMode,
  contextAgentId,
  contextPreview,
  contextLoading,
  runningRuns,
  onOpenRun,
  discussion,
  discussionRunning,
  discussionParticipantNames,
  discussionStopReason,
  stoppingDiscussion,
  resumingDiscussion,
  onStopDiscussion,
  onResumeDiscussion,
  collaboration,
  collaborationCounts,
  collaborationRunning,
  collaborationRoundAssignments,
  collaborationSummary,
  agentNameById,
  stoppingCollaboration,
  collaborationStopReason,
  onStopCollaboration,
  queue,
  queueNotice,
  queueError,
  queuePauseBusy,
  queueStepBusy,
  queueStopAllBusy,
  onToggleQueuePaused,
  onStepQueue,
  onStopAllQueue,
  messages,
  now,
  cancellingQueueJobId,
  promotingQueueJobId,
  movingQueueJobId,
  editingQueueJobId,
  queueEditSaving,
  onCancelJob,
  onPromoteJob,
  onMoveJob,
  onEditJob,
  roomId,
  files,
  filesError,
  onRefreshFiles,
  onFilesError,
  onInsertMention,
}: RoomSidebarProps) {
  const queueWaitingCount =
    queue?.jobs.filter((job) => job.state === "waiting").length ?? 0;
  const queueRunningCount =
    queue?.jobs.filter((job) => job.state === "running").length ?? 0;
  const queueActionBusy =
    queuePauseBusy ||
    queueStepBusy ||
    queueStopAllBusy ||
    movingQueueJobId !== null;
  return (
  <aside id="room-side" className="room-side" aria-label="房间侧栏">
    <div className="room-side-top">
      <span>房间面板</span>
      <button
        ref={closeButtonRef}
        type="button"
        className="btn btn-ghost btn-sm"
        onClick={() => onClose()}
      >
        关闭
      </button>
    </div>
    <div className="room-side-tabs" role="tablist" aria-label="房间侧栏">
      {ROOM_SIDE_TABS.map((tab) => {
        const count =
          tab.id === "members"
            ? members.length
            : tab.id === "queue"
              ? (queue?.jobs.length ?? 0)
              : 0;
        return (
          <button
            key={tab.id}
            id={`room-side-tab-${tab.id}`}
            type="button"
            role="tab"
            className="room-side-tab"
            aria-selected={sideTab === tab.id}
            aria-controls={`room-side-panel-${tab.id}`}
            tabIndex={sideTab === tab.id ? 0 : -1}
            onClick={() => onSideTabChange(tab.id)}
            onKeyDown={onSideTabKeyDown}
          >
            {tab.label}
            {count > 0 && (
              <span className="room-side-tab-count">{count}</span>
            )}
          </button>
        );
      })}
    </div>

    {discussion !== null && (
      <section
        className={`room-side-section discussion-banner is-${discussion.status}`}
        aria-label="房间讨论状态"
      >
        <div className="discussion-main">
          <p className="discussion-topic">{discussion.topic}</p>
          <div className="discussion-meta">
            <span
              className={`status-pill discussion-status ${discussion.status}`}
            >
              {discussionStatusLabel(discussion.status)}
            </span>
            <span>
              {formatDiscussionRound(
                discussion.currentRound,
                discussion.maxRounds,
              )}
            </span>
            <span>参与者：{discussionParticipantNames}</span>
            {discussionStopReason !== null && (
              <span>结束原因：{discussionStopReason}</span>
            )}
          </div>
          {discussion.summary !== null &&
            discussion.summary.trim() !== "" && (
              <p
                className="discussion-summary"
                title={discussion.summary}
              >
                {plainDiscussionSummary(discussion.summary)}
              </p>
            )}
        </div>
        {(discussionRunning ||
          isResumableDiscussion(discussion.status)) && (
          <div className="discussion-actions">
            {discussionRunning && (
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={() => void onStopDiscussion()}
                disabled={stoppingDiscussion}
              >
                {stoppingDiscussion ? "停止中…" : "停止讨论"}
              </button>
            )}
            {isResumableDiscussion(discussion.status) && (
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={() => void onResumeDiscussion()}
                disabled={resumingDiscussion}
              >
                {resumingDiscussion ? "继续中…" : "继续讨论"}
              </button>
            )}
          </div>
        )}
      </section>
    )}

    <div
      id="room-side-panel-overview"
      role="tabpanel"
      aria-labelledby="room-side-tab-overview"
      className="room-side-tabpanel"
      hidden={sideTab !== "overview"}
    >
    <section className="room-side-section">
      <header className="room-side-head">
        <h2>房间状态</h2>
        <span className={connected ? "live on" : "live off"}>
          {connected ? "实时已连接" : "重连中…"}
        </span>
      </header>
      <dl className="room-side-facts">
        {builtinModerator !== null && (
          <div>
            <dt>主持人</dt>
            <dd>{builtinModerator.name}</dd>
          </div>
        )}
        <div>
          <dt>回复模式</dt>
          <dd>
            {room === null
              ? "仅 @ 成员回复"
              : noMentionModeLabel(room.noMentionMode)}
          </dd>
        </div>
        {room !== null && (
          <div>
            <dt>讨论上限</dt>
            <dd>{room.discussionMaxRounds} 轮</dd>
          </div>
        )}
        {room !== null && (
          <div>
            <dt>权限模式</dt>
            <dd>
              <select
                className="room-side-select"
                aria-label="房间权限模式"
                value={room.permissionMode}
                disabled={permissionSaving}
                onChange={(event) => {
                  void onChangePermissionMode(
                    event.target.value as Room["permissionMode"],
                  );
                }}
              >
                {(["plan", "auto", "full"] as const).map((mode) => (
                  <option key={mode} value={mode}>
                    {PERMISSION_MODE_LABELS[mode]}
                  </option>
                ))}
              </select>
              <span className="room-side-note">
                {permissionSaving
                  ? "保存中…"
                  : PERMISSION_MODE_HINTS[room.permissionMode]}
              </span>
            </dd>
          </div>
        )}
        {room !== null && (
          <div>
            <dt>工作目录</dt>
            <dd>
              <span className="room-side-path" title={room.workspaceDirs.join("\n")}>
                {room.workspaceDir}
              </span>
              {room.workspaceDirs.length > 1 && (
                <span className="room-side-note">
                  另有 {room.workspaceDirs.length - 1} 个附加目录
                </span>
              )}
            </dd>
          </div>
        )}
        <div>
          <dt>成员</dt>
          <dd>{members.length} 名</dd>
        </div>
      </dl>
    </section>

    {contextAgentId === null ? (
      <section className="room-side-section">
        <header className="room-side-head">
          <h2>上下文</h2>
        </header>
        <p className="muted small">添加成员后显示</p>
      </section>
    ) : contextPreview === null ? (
      contextLoading ? (
        <section className="room-side-section">
          <header className="room-side-head">
            <h2>上下文</h2>
            <span className="room-side-note">估算</span>
          </header>
          <p className="muted small">正在估算…</p>
        </section>
      ) : null
    ) : (
      <section className="room-side-section">
        <header className="room-side-head">
          <h2>上下文</h2>
          <span className="room-side-note">估算</span>
        </header>
        <div className="context-card">
          <p className="context-metric">
            {formatContextMetric(contextPreview)}
          </p>
          <p className="context-summary">
            {formatContextSummary(contextPreview)}
          </p>
          <p className="context-budget">
            预算 {contextPreview.budgetChars} 字
            {contextPreview.enabled ? "" : " · 压缩已关闭"}
          </p>
          <Link className="context-settings" to="/settings">
            调整预算
          </Link>
        </div>
      </section>
    )}

    {(runningRuns.length > 0 || collaboration !== null) && (
      <section className="room-side-section">
        <header className="room-side-head">
          <h2>实时状态</h2>
        </header>
        <div className="room-live" aria-label="房间实时状态">
          {runningRuns.length > 0 && (
            <section className="live-card" aria-label="正在运行的成员">
              <header className="live-card-head">
                <span className="live-dot" aria-hidden="true" />
                <strong className="live-card-title">正在运行</strong>
                <span className="live-card-count">
                  {runningRuns.length}
                </span>
              </header>
              <div className="live-run-list">
                {runningRuns.map((run) => (
                  <button
                    key={run.messageId}
                    type="button"
                    className="live-run-item"
                    title="查看这次运行的实时细节"
                    onClick={() => onOpenRun(run.runId)}
                  >
                    <span className="live-run-name">{run.name}</span>
                    <span className="live-run-time">
                      {formatElapsed(run.elapsedMs)}
                    </span>
                  </button>
                ))}
              </div>
            </section>
          )}

          {collaboration !== null && (
            <section
              className={`live-card live-collab is-${collaboration.status}`}
              aria-label="房间委派批次状态"
            >
              <header className="live-card-head">
                <strong className="live-card-title">委派批次</strong>
                <span
                  className={`status-pill collaboration-status ${collaboration.status}`}
                >
                  {collaborationStatusLabel(collaboration.status)}
                </span>
                <span className="live-meta">
                  {formatCollaborationRound(
                    collaboration.currentRound,
                    collaboration.maxRounds,
                  )}
                </span>
                <span className="live-counts" aria-label="本轮指派统计">
                  {collaborationCounts.running > 0 && (
                    <span className="live-count is-running">
                      {collaborationCounts.running} 进行中
                    </span>
                  )}
                  {collaborationCounts.queued > 0 && (
                    <span className="live-count is-queued">
                      {collaborationCounts.queued} 排队中
                    </span>
                  )}
                  {collaborationCounts.succeeded > 0 && (
                    <span className="live-count is-succeeded">
                      {collaborationCounts.succeeded} 成功
                    </span>
                  )}
                  {collaborationCounts.failed > 0 && (
                    <span className="live-count is-failed">
                      {collaborationCounts.failed} 失败
                    </span>
                  )}
                  {collaborationCounts.total === 0 && (
                    <span className="live-count">暂无指派</span>
                  )}
                </span>
                {collaborationRunning && collaboration.stopRequested && (
                  <span className="live-note">
                    已请求停止，本轮结束后生效
                  </span>
                )}
                {collaborationStopReason !== null && (
                  <span className="live-note">
                    结束原因：{collaborationStopReason}
                  </span>
                )}
                {collaborationRunning && (
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm live-action"
                    onClick={() => void onStopCollaboration()}
                    disabled={
                      stoppingCollaboration ||
                      collaboration.stopRequested
                    }
                  >
                    {stoppingCollaboration
                      ? "停止中…"
                      : collaboration.stopRequested
                        ? "等待本轮结束"
                        : "停止委派"}
                  </button>
                )}
              </header>
              {collaborationRoundAssignments.length > 0 && (
                <div className="live-members" aria-label="本轮成员状态">
                  {collaborationRoundAssignments.map((assignment) => (
                    <span
                      key={assignment.id}
                      className={`collaboration-member is-${assignment.status}`}
                    >
                      <span className="collaboration-member-name">
                        {agentNameById.get(assignment.agentId) ??
                          `智能体#${assignment.agentId}`}
                      </span>
                      <span className="collaboration-member-status">
                        {assignmentStatusLabel(assignment.status)}
                      </span>
                    </span>
                  ))}
                </div>
              )}
              {collaborationSummary !== "" && (
                <p className="live-summary">{collaborationSummary}</p>
              )}
            </section>
          )}
        </div>
      </section>
    )}

    </div>

    <section
      id="room-side-panel-queue"
      role="tabpanel"
      aria-labelledby="room-side-tab-queue"
      className="room-side-section"
      aria-label="房间队列"
      hidden={sideTab !== "queue"}
    >
      <header className="room-side-head">
        <h2>队列</h2>
        <div className="queue-head-actions">
          <span className="room-side-note">
            {queue === null
              ? "读取中…"
              : queueHeadline(queue.jobs, queue.paused, queue.busy)}
          </span>
          {queue?.paused && queueWaitingCount > 0 && (
            <button
              type="button"
              className="btn btn-ghost btn-sm queue-step"
              onClick={() => void onStepQueue()}
              disabled={queue === null || queueActionBusy}
            >
              {queueStepBusy ? "放行中…" : "继续下一位"}
            </button>
          )}
          {queueWaitingCount + queueRunningCount > 0 && (
            <button
              type="button"
              className="btn btn-ghost btn-sm queue-stop-all"
              onClick={() => void onStopAllQueue()}
              disabled={queue === null || queueActionBusy}
            >
              {queueStopAllBusy ? "停止中…" : "停止全部"}
            </button>
          )}
          <button
            type="button"
            className="btn btn-ghost btn-sm queue-pause"
            onClick={() => void onToggleQueuePaused()}
            disabled={queue === null || queueActionBusy}
          >
            {queuePauseBusy
              ? "处理中…"
              : queue?.paused
                ? "恢复队列"
                : "暂停队列"}
          </button>
        </div>
      </header>
      {queueNotice !== null && (
        <p className="queue-notice" role="alert">
          {queueNotice}
        </p>
      )}
      {queueError && (
        <p className="queue-note">
          {queue === null ? "队列刷新失败" : "队列刷新失败，显示上次结果"}
        </p>
      )}
      {queue?.paused && (
        <p className="queue-paused">
          队列已暂停，恢复后继续执行；运行中的任务不受影响。
        </p>
      )}
      {queue === null ? (
        <p className="muted small">正在读取队列…</p>
      ) : (
        <RoomQueueList
          queue={queue}
          messages={messages}
          now={now}
          cancellingJobId={cancellingQueueJobId}
          promotingJobId={promotingQueueJobId}
          movingJobId={movingQueueJobId}
          editingJobId={editingQueueJobId}
          editingBusy={queueEditSaving}
          onCancel={(jobId) => void onCancelJob(jobId)}
          onPromote={(jobId) => void onPromoteJob(jobId)}
          onMove={(jobId, direction) => void onMoveJob(jobId, direction)}
          onEdit={onEditJob}
        />
      )}
    </section>

    <section
      id="room-side-panel-files"
      role="tabpanel"
      aria-labelledby="room-side-tab-files"
      className="room-side-section"
      aria-label="房间文件"
      hidden={sideTab !== "files"}
    >
      <header className="room-side-head">
        <h2>文件</h2>
        <button
          type="button"
          className="btn btn-ghost btn-sm"
          onClick={() => onRefreshFiles()}
        >
          刷新
        </button>
      </header>
      {filesError !== null && (
        <p className="queue-note" role="alert">
          {filesError}
        </p>
      )}
      {files === null ? (
        <p className="muted small">正在读取文件…</p>
      ) : files.roots.length === 0 ? (
        <p className="muted small">工作区暂无文件</p>
      ) : (
        <div className="files-roots">
          {files.roots.map((root) => (
            <section
              key={root.id}
              className="files-root"
              aria-label={root.label}
            >
              <div className="files-root-head">
                <span className="files-root-label">{root.label}</span>
                <span className="files-root-count">{root.files.length}</span>
              </div>
              <p className="files-root-path" title={root.path}>
                {root.path}
              </p>
              {root.files.length === 0 ? (
                <p className="muted small">暂无文件</p>
              ) : (
                <ul className="files-list">
                  {root.files.map((file) => {
                    const downloadUrl = fileDownloadUrl(
                      roomId,
                      root.id,
                      file.path,
                    );
                    return (
                      <li key={file.path} className="file-row">
                        <a
                          className="file-link"
                          href={downloadUrl}
                          download
                          title={file.path}
                          onClick={(event) => {
                            event.preventDefault();
                            void downloadAuthorized(
                              downloadUrl,
                              file.path,
                            ).catch((cause) => {
                              onFilesError(errorMessage(cause));
                            });
                          }}
                        >
                          {file.path}
                        </a>
                        <span className="file-meta">
                          {formatFileSize(file.size)}
                        </span>
                      </li>
                    );
                  })}
                </ul>
              )}
              {root.truncated && (
                <p className="files-truncated">仅显示前 200 个文件</p>
              )}
            </section>
          ))}
        </div>
      )}
    </section>

    {members.length > 0 && (
      <section
        id="room-side-panel-members"
        role="tabpanel"
        aria-labelledby="room-side-tab-members"
        className="room-side-section"
        hidden={sideTab !== "members"}
      >
        <header className="room-side-head">
          <h2>成员</h2>
          <span className="muted small">{members.length} 名</span>
        </header>
        <div className="room-side-members">
          {members.map((member) => (
            <button
              key={member.id}
              type="button"
              className={
                member.builtinRole === "moderator"
                  ? "mention-chip is-moderator"
                  : "mention-chip"
              }
              onClick={() => onInsertMention(member.name)}
              title={`插入 @${member.name}`}
            >
              <AgentAvatar
                id={member.id}
                name={member.name}
                size="sm"
              />
              @{member.name}
              {member.builtinRole === "moderator" && (
                <span className="badge badge-moderator">主持人</span>
              )}
            </button>
          ))}
        </div>
      </section>
    )}
  </aside>
  );
}
