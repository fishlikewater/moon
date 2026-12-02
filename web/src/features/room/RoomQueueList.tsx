import type { Message, QueueJob, QueueSnapshot } from "@moon/shared";
import {
  canCancelQueueJob,
  canEditQueueJob,
  canPromoteQueueJob,
  formatWait,
  queueJobElapsed,
  queueJobExcerpt,
  queueKindLabel,
  queueStateLabel,
  sortQueueJobs,
} from "../../components/queueView";

export interface RoomQueueListProps {
  queue: QueueSnapshot;
  messages: Message[];
  now: number;
  cancellingJobId: number | null;
  promotingJobId: number | null;
  editingJobId: number | null;
  editingBusy: boolean;
  onCancel: (jobId: number) => void;
  onPromote: (jobId: number) => void;
  onEdit: (job: QueueJob) => void;
}

/** 队列项的时间文案：运行中/等待显示持续时长，终态显示实际耗时。 */
function queueJobTiming(job: QueueJob, now: number): string {
  if (job.state === "running") {
    return `已运行 ${formatWait(now - (job.startedAt ?? job.enqueuedAt))}`;
  }
  if (job.state === "waiting") {
    return `#${job.position} · 等待 ${formatWait(now - job.enqueuedAt)}`;
  }
  return `耗时 ${formatWait(queueJobElapsed(job))}`;
}

/** 队列列表：关联消息摘要与编辑/插队/取消的可用性。 */
export function RoomQueueList({
  queue,
  messages,
  now,
  cancellingJobId,
  promotingJobId,
  editingJobId,
  editingBusy,
  onCancel,
  onPromote,
  onEdit,
}: RoomQueueListProps) {
  if (queue.jobs.length === 0) {
    return (
      <p className="muted small">
        {queue.paused ? "队列已暂停，暂无任务" : "队列空闲"}
      </p>
    );
  }
  return (
    <ul className="queue-list">
      {sortQueueJobs(queue.jobs).map((job) => {
        const message = job.messageId === null
          ? undefined
          : messages.find((item) => item.id === job.messageId);
        const excerpt = queueJobExcerpt(job, messages);
        return (
          <li key={job.id} className={`queue-item is-${job.state}`}>
            <div className="queue-item-main">
              <span className={`queue-state is-${job.state}`}>
                {queueStateLabel(job.state)}
              </span>
              <span className="queue-agent" title={job.label}>
                {job.label}
              </span>
              <span className="queue-kind">{queueKindLabel(job.kind)}</span>
            </div>
            {excerpt !== null && (
              <p className="queue-item-excerpt" title={excerpt}>
                {excerpt}
              </p>
            )}
            <div className="queue-item-meta">
              <span>{queueJobTiming(job, now)}</span>
              <span className="queue-item-actions">
                {canPromoteQueueJob(job, queue.jobs) && (
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm queue-promote"
                    onClick={() => onPromote(job.id)}
                    disabled={promotingJobId !== null || editingJobId !== null}
                  >
                    {promotingJobId === job.id ? "插队中…" : "插队"}
                  </button>
                )}
                {canEditQueueJob(job, message) && (
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm queue-edit"
                    onClick={() => onEdit(job)}
                    disabled={
                      editingBusy ||
                      (editingJobId !== null && editingJobId !== job.id)
                    }
                  >
                    {editingJobId === job.id ? "编辑中" : "编辑"}
                  </button>
                )}
                {canCancelQueueJob(job) && (
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm queue-cancel"
                    onClick={() => onCancel(job.id)}
                    disabled={cancellingJobId !== null}
                  >
                    {cancellingJobId === job.id ? "取消中…" : "取消"}
                  </button>
                )}
              </span>
            </div>
          </li>
        );
      })}
    </ul>
  );
}
