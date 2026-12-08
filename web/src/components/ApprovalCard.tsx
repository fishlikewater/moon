/**
 * 待审批卡片：运行在 `auto` 模式请求工具授权时展示选项并提交决策。
 *
 * 只在收到 `interaction_requested` 事件后出现；`plan` / `full` 的自动策略
 * 不发事件，因此不会渲染。过期后只禁用按钮，不自动提交。
 */

import { useEffect, useState } from "react";
import type { InteractionOption } from "@moon/shared";
import type { PendingInteraction } from "../hooks/useRoomChat";
import { deviceScope } from "../runtime";

const ALLOW_KINDS = ["allow_once", "allow_always", "allow"];

function optionClass(option: InteractionOption): string {
  const allow = ALLOW_KINDS.includes(option.kind);
  return `btn btn-sm ${allow ? "btn-primary" : "btn-secondary"}`;
}

function remainingSeconds(expiresAt: number, now: number): number {
  return Math.max(0, Math.ceil((expiresAt - now) / 1000));
}

export interface ApprovalCardViewProps {
  pending: PendingInteraction[];
  /** 当前时刻（毫秒），由容器每秒刷新；测试可直接注入。 */
  now: number;
  /** 正在提交的交互 id。 */
  submitting: Record<string, boolean>;
  /** 已提交的交互 id → 所选选项标签；等待服务端结果事件移除卡片。 */
  submitted: Record<string, string>;
  /** 只读设备：所有选项禁用，由服务端兜底拒绝。 */
  readOnly?: boolean;
  onSelect: (
    interactionId: string,
    optionId: string,
    optionLabel: string,
  ) => void;
  error: string | null;
}

/** 纯展示视图；不持有计时器，便于单测过期与禁用状态。 */
export function ApprovalCardView({
  pending,
  now,
  submitting,
  submitted,
  readOnly = false,
  onSelect,
  error,
}: ApprovalCardViewProps) {
  if (pending.length === 0) {
    return null;
  }
  return (
    <section className="approval-stack" aria-label="待审批">
      {pending.map(({ request }) => {
        const expired = now >= request.expiresAt;
        const seconds = remainingSeconds(request.expiresAt, now);
        const busy = submitting[request.id] === true;
        const submittedLabel = submitted[request.id];
        return (
          <div
            key={request.id}
            className="approval-card"
            role="dialog"
            aria-modal="false"
            aria-labelledby={`approval-title-${request.id}`}
            aria-busy={busy || submittedLabel !== undefined}
          >
            <div className="approval-head">
              <strong
                id={`approval-title-${request.id}`}
                className="approval-title"
              >
                {request.title}
              </strong>
              <span
                className={
                  expired ? "approval-timer expired" : "approval-timer"
                }
              >
                {expired ? "已超时，将按拒绝处理" : `剩余 ${seconds} 秒`}
              </span>
            </div>
            {request.detail === null ? null : (
              <pre className="approval-detail">{request.detail}</pre>
            )}
            <div className="approval-actions">
              {request.options.map((option) => (
                <button
                  key={option.id}
                  type="button"
                  className={optionClass(option)}
                  disabled={
                    expired || busy || submittedLabel !== undefined || readOnly
                  }
                  title={
                    readOnly ? "只读设备无法操作" : option.description ?? undefined
                  }
                  onClick={() =>
                    onSelect(request.id, option.id, option.label)
                  }
                >
                  {option.label}
                </button>
              ))}
              {readOnly ? (
                <span className="approval-status" role="status">
                  只读设备无法操作
                </span>
              ) : busy ? (
                <span className="approval-status" role="status">
                  提交中…
                </span>
              ) : submittedLabel === undefined ? null : (
                <span className="approval-status" role="status">
                  已提交：{submittedLabel}，等待运行继续
                </span>
              )}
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

/** 容器：每秒刷新当前时刻，维护提交中与错误状态。 */
export default function ApprovalCard({
  pending,
  onSelect,
}: {
  pending: PendingInteraction[];
  onSelect: (interactionId: string, optionId: string) => Promise<void>;
}) {
  const [now, setNow] = useState(() => Date.now());
  const [submitting, setSubmitting] = useState<Record<string, boolean>>({});
  const [submitted, setSubmitted] = useState<Record<string, string>>({});
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (pending.length === 0) {
      return;
    }
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [pending.length]);

  const select = (
    interactionId: string,
    optionId: string,
    optionLabel: string,
  ) => {
    setError(null);
    setSubmitting((previous) => ({ ...previous, [interactionId]: true }));
    void onSelect(interactionId, optionId)
      .then(() => {
        // 卡片由服务端结果事件移除；先显示已提交，避免重复点击。
        setSubmitted((previous) => ({
          ...previous,
          [interactionId]: optionLabel,
        }));
      })
      .catch((cause: unknown) => {
        setError(cause instanceof Error ? cause.message : "审批提交失败");
      })
      .finally(() => {
        setSubmitting((previous) => {
          const next = { ...previous };
          delete next[interactionId];
          return next;
        });
      });
  };

  return (
    <ApprovalCardView
      pending={pending}
      now={now}
      submitting={submitting}
      submitted={submitted}
      readOnly={deviceScope() === "read_only"}
      onSelect={select}
      error={error}
    />
  );
}
