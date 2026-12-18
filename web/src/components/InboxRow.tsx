import { useState } from "react";
import { Link } from "react-router-dom";
import type { InboxItem, SnoozeUntil } from "@moon/shared";
import { AgentAvatar } from "./AgentAvatar";
import { formatRelativeTime } from "./layout/AppSidebar";

const REASON_LABELS: Record<InboxItem["reason"], string> = {
  approval: "待审批",
  question: "待回答",
  failed: "失败",
  running: "进行中",
  unread: "未读",
  review: "待验收",
  collaboration_review: "待复核",
  blocked: "已阻塞",
  candidate: "候选",
};

export interface InboxRowProps {
  item: InboxItem;
  now: number;
  busy: boolean;
  /** 只读设备：完成、稍后、重新运行与放弃禁用。 */
  readOnly?: boolean;
  onDone: (item: InboxItem) => void;
  onSnooze: (item: InboxItem, until: SnoozeUntil) => void;
  onRetry: (item: InboxItem) => void;
  onAbandon: (item: InboxItem) => void;
  onDecideCandidate: (item: InboxItem, action: "accept" | "ignore") => void;
}

/**
 * 收件箱行：房间、成员、原因、时间与动作。
 *
 * `pending` 交互只能回房间处理；`orphaned` 交互提供重新运行/放弃；
 * 完成与稍后只写收件箱覆盖状态。只读设备保留「去处理」入口，但禁用
 * 所有写动作，服务端仍会兜底拒绝。
 */
export function InboxRow({
  item,
  now,
  busy,
  readOnly = false,
  onDone,
  onSnooze,
  onRetry,
  onAbandon,
  onDecideCandidate,
}: InboxRowProps) {
  const [snoozeOpen, setSnoozeOpen] = useState(false);
  const pending = item.interactionStatus === "pending" || item.reason === "collaboration_review";
  const orphaned = item.interactionStatus === "orphaned";
  const candidate = item.reason === "candidate";
  const canDone =
    !candidate &&
    item.section !== "done" &&
    item.reason !== "running" &&
    !pending &&
    !orphaned;
  const canSnooze = !candidate && item.section !== "done";
  const target =
    item.taskId !== undefined
      ? `/tasks?taskId=${item.taskId}`
      : item.workflowRunId !== undefined
        ? "/workflows"
        : `/rooms/${item.roomId}`;
  const openLabel =
    item.taskId !== undefined
      ? "打开任务"
      : item.workflowRunId !== undefined
        ? "打开工作流"
        : "打开";
  const actionDisabled = busy || readOnly;
  const readOnlyHint = readOnly ? "只读设备无法操作" : undefined;

  const chooseSnooze = (until: SnoozeUntil) => {
    setSnoozeOpen(false);
    onSnooze(item, until);
  };

  return (
    <article className="inbox-row">
      {item.agentId !== null && item.agentName !== null && (
        <AgentAvatar id={item.agentId} name={item.agentName} size="sm" />
      )}
      <div className="inbox-row-main">
        <Link className="inbox-row-room" to={target}>
          {item.roomName}
        </Link>
        {item.title !== undefined && (
          <span className="inbox-row-title">{item.title}</span>
        )}
        {item.summary !== undefined && (
          <span className="inbox-row-summary">{item.summary}</span>
        )}
        <div className="inbox-row-meta">
          {item.agentName !== null && (
            <span className="inbox-row-agent">{item.agentName}</span>
          )}
          <span className={`inbox-reason inbox-reason--${item.reason}`}>
            {REASON_LABELS[item.reason]}
          </span>
          <span className="inbox-row-time">
            {formatRelativeTime(item.createdAt, now)}
          </span>
        </div>
      </div>
      {item.unreadCount > 0 && (
        <span className="inbox-row-unread" aria-label={`未读 ${item.unreadCount}`}>
          {item.unreadCount}
        </span>
      )}
      <div className="inbox-row-actions">
        {candidate && item.candidateId !== undefined && (
          <>
            <button
              type="button"
              className="btn btn-primary btn-sm"
              disabled={actionDisabled}
              title={readOnlyHint}
              onClick={() => onDecideCandidate(item, "accept")}
            >
              接受
            </button>
            <button
              type="button"
              className="btn btn-ghost btn-sm danger-text"
              disabled={actionDisabled}
              title={readOnlyHint}
              onClick={() => onDecideCandidate(item, "ignore")}
            >
              忽略
            </button>
          </>
        )}
        {pending && (
          <Link className="btn btn-primary btn-sm" to={target}>
            去处理
          </Link>
        )}
        {orphaned && (
          <>
            <button
              type="button"
              className="btn btn-primary btn-sm"
              disabled={actionDisabled}
              title={readOnlyHint}
              onClick={() => onRetry(item)}
            >
              重新运行
            </button>
            <button
              type="button"
              className="btn btn-ghost btn-sm danger-text"
              disabled={actionDisabled}
              title={readOnlyHint}
              onClick={() => onAbandon(item)}
            >
              放弃
            </button>
          </>
        )}
        {canDone && (
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            disabled={actionDisabled}
            title={readOnlyHint}
            onClick={() => onDone(item)}
          >
            完成
          </button>
        )}
        {canSnooze && (
          <div className="inbox-snooze">
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              aria-expanded={snoozeOpen}
              disabled={actionDisabled}
              title={readOnlyHint}
              onClick={() => setSnoozeOpen((open) => !open)}
            >
              稍后
            </button>
            {snoozeOpen && (
              <div className="inbox-snooze-menu" role="menu">
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => chooseSnooze("1h")}
                >
                  1 小时
                </button>
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => chooseSnooze("tomorrow")}
                >
                  明天
                </button>
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => chooseSnooze("next_week")}
                >
                  下周
                </button>
              </div>
            )}
          </div>
        )}
        {item.reason !== "collaboration_review" && (
          <Link className="btn btn-ghost btn-sm" to={target}>
            {openLabel}
          </Link>
        )}
      </div>
    </article>
  );
}
