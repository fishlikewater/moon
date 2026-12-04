/**
 * 无主审批卡片：运行结束或进程重启后仍 pending 的审批已不可应答，
 * 只提供「重新运行」与「放弃」两个动作。状态完全以服务端为准。
 */

import { useState } from "react";
import type { InteractionRecord } from "@moon/shared";

function statusReason(record: InteractionRecord): string {
  switch (record.status) {
    case "orphaned":
      return "运行已结束，审批未处理";
    case "expired":
      return "审批已超时";
    case "cancelled":
      return "审批已取消";
    case "abandoned":
      return "审批已放弃";
    case "resolved":
      return "审批已完成";
    case "pending":
      return "等待应答";
  }
}

export interface OrphanedInteractionCardViewProps {
  records: InteractionRecord[];
  /** 正在处理的记录 id。 */
  submitting: Record<number, boolean>;
  error: string | null;
  onRetry: (record: InteractionRecord) => void;
  onAbandon: (record: InteractionRecord) => void;
}

/** 纯展示视图；不连 API，便于单测按钮与禁用状态。 */
export function OrphanedInteractionCardView({
  records,
  submitting,
  error,
  onRetry,
  onAbandon,
}: OrphanedInteractionCardViewProps) {
  if (records.length === 0) {
    return null;
  }
  return (
    <section className="approval-stack" aria-label="需要处理的审批">
      {records.map((record) => {
        const busy = submitting[record.id] === true;
        return (
          <div
            key={record.id}
            className="approval-card orphaned"
            role="group"
            aria-label={record.request.title}
            aria-busy={busy}
          >
            <div className="approval-head">
              <strong className="approval-title">
                {record.request.title}
              </strong>
              <span className="approval-timer expired">
                {statusReason(record)}
              </span>
            </div>
            {record.request.detail === null ? null : (
              <pre className="approval-detail">{record.request.detail}</pre>
            )}
            <div className="approval-actions">
              <button
                type="button"
                className="btn btn-sm btn-primary"
                disabled={busy}
                onClick={() => onRetry(record)}
              >
                重新运行
              </button>
              <button
                type="button"
                className="btn btn-sm btn-secondary"
                disabled={busy}
                onClick={() => onAbandon(record)}
              >
                放弃
              </button>
              {busy ? (
                <span className="approval-status" role="status">
                  处理中…
                </span>
              ) : null}
            </div>
          </div>
        );
      })}
      {error === null ? null : (
        <p className="approval-error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}

/** 容器：维护提交中与错误状态；成功后由调用方从列表移除记录。 */
export default function OrphanedInteractionCard({
  records,
  onRetry,
  onAbandon,
}: {
  records: InteractionRecord[];
  onRetry: (interactionId: number) => Promise<void>;
  onAbandon: (interactionId: number) => Promise<void>;
}) {
  const [submitting, setSubmitting] = useState<Record<number, boolean>>({});
  const [error, setError] = useState<string | null>(null);

  const run = (
    record: InteractionRecord,
    action: (interactionId: number) => Promise<void>,
  ) => {
    setError(null);
    setSubmitting((previous) => ({ ...previous, [record.id]: true }));
    void action(record.id)
      .catch((cause: unknown) => {
        setError(cause instanceof Error ? cause.message : "处理失败");
      })
      .finally(() => {
        setSubmitting((previous) => {
          const next = { ...previous };
          delete next[record.id];
          return next;
        });
      });
  };

  return (
    <OrphanedInteractionCardView
      records={records}
      submitting={submitting}
      error={error}
      onRetry={(record) => run(record, onRetry)}
      onAbandon={(record) => run(record, onAbandon)}
    />
  );
}
