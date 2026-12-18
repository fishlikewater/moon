import { useState } from "react";
import type { CollaborationBatch } from "@moon/shared";
import {
  assignmentStatusLabel,
  assignmentsForRound,
  canContinueCollaborationStep,
  canReviewCollaboration,
  canReworkCollaborationStep,
  canSkipCollaborationStep,
  collaborationStepDurationMs,
  latestReworkableAssignment,
  pendingCollaborationAssignment,
} from "../../components/collaborationView";
import { formatElapsed } from "../../components/messageView";

export interface CollaborationStepCardsProps {
  batch: CollaborationBatch;
  agentNameById: ReadonlyMap<number, string>;
  now: number;
  actionBusy: boolean;
  onContinue: () => void;
  onSkip: () => void;
  onRework: (note?: string) => void;
}

const MAX_REWORK_NOTE_CHARS = 500;

/** 当前轮分工步骤卡：k/n、归属、状态、执行用时与单步操作。 */
export function CollaborationStepCards({
  batch,
  agentNameById,
  now,
  actionBusy,
  onContinue,
  onSkip,
  onRework,
}: CollaborationStepCardsProps) {
  const [reworkOpen, setReworkOpen] = useState(false);
  const [note, setNote] = useState("");
  const assignments = assignmentsForRound(
    batch.assignments,
    batch.currentRound,
  );
  const pending = pendingCollaborationAssignment(batch);
  const latest = latestReworkableAssignment(batch);
  const canContinue = pending ? canContinueCollaborationStep(batch) : canReviewCollaboration(batch);
  const canSkip = canSkipCollaborationStep(batch);
  const canRework = canReworkCollaborationStep(batch);
  const pendingPosition = pending
    ? assignments.findIndex((assignment) => assignment.id === pending.id) + 1
    : 0;

  const submitRework = () => {
    if (actionBusy) {
      return;
    }
    const trimmed = note.trim();
    setReworkOpen(false);
    setNote("");
    onRework(trimmed === "" ? undefined : trimmed);
  };

  return (
    <div className="collaboration-steps" aria-label="当前轮分工步骤">
      {assignments.map((assignment, index) => {
        const name =
          agentNameById.get(assignment.agentId) ??
          `智能体#${assignment.agentId}`;
        const duration = collaborationStepDurationMs(assignment, now);
        const isPending = pending?.id === assignment.id;
        return (
          <article
            key={assignment.id}
            className={`collaboration-step is-${assignment.status}${
              isPending ? " is-pending" : ""
            }`}
            aria-label={`第 ${index + 1}/${assignments.length} 步：${name}`}
          >
            <header className="collaboration-step-head">
              <span className="collaboration-step-index">
                第 {index + 1}/{assignments.length} 步
              </span>
              <strong className="collaboration-step-owner">{name}</strong>
              <span className="collaboration-step-status">
                {assignmentStatusLabel(assignment.status)}
              </span>
            </header>
            <p className="collaboration-step-timing">
              {duration !== null
                ? `用时 ${formatElapsed(duration)}`
                : assignment.status === "queued"
                  ? "等待继续（不计时）"
                  : assignment.status === "running"
                    ? "进行中（完成后显示用时）"
                    : "未记录用时"}
            </p>
            {assignment.attempt > 1 && (
              <p className="collaboration-step-attempt">
                已返工 {assignment.attempt - 1} 次
              </p>
            )}
            {assignment.feedback !== null && (
              <p className="collaboration-step-feedback" title={assignment.feedback}>
                返工要求：{assignment.feedback}
              </p>
            )}
          </article>
        );
      })}

      {canContinue && (
        <div className="collaboration-step-actions">
          {pending ? (
            <>
              <button
                type="button"
                className="btn btn-primary btn-sm"
                onClick={onContinue}
                disabled={actionBusy}
              >
                继续第 {pendingPosition} 步
              </button>
              {canSkip && (
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={onSkip}
                  disabled={actionBusy}
                >
                  跳过第 {pendingPosition} 步
                </button>
              )}
            </>
          ) : (
            <>
              <span className="collaboration-step-note">
                本轮已结束，等待启动复核
              </span>
              <button
                type="button"
                className="btn btn-primary btn-sm"
                onClick={onContinue}
                disabled={actionBusy}
              >
                开始轮次复核
              </button>
            </>
          )}
          {canRework && !reworkOpen && (
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              onClick={() => setReworkOpen(true)}
              disabled={actionBusy}
            >
              返工上一步
            </button>
          )}
        </div>
      )}

      {reworkOpen && latest !== null && (
        <div className="collaboration-rework">
          <label className="collaboration-rework-label" htmlFor="rework-note">
            返工要求（可选）
          </label>
          <textarea
            id="rework-note"
            className="collaboration-rework-input"
            value={note}
            maxLength={MAX_REWORK_NOTE_CHARS}
            placeholder="说明要补充或修正什么；留空则按原指派重跑"
            onChange={(event) => setNote(event.target.value)}
          />
          <div className="collaboration-rework-actions">
            <button
              type="button"
              className="btn btn-primary btn-sm"
              onClick={submitRework}
              disabled={actionBusy}
            >
              确认返工
            </button>
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              onClick={() => {
                setReworkOpen(false);
                setNote("");
              }}
              disabled={actionBusy}
            >
              取消
            </button>
          </div>
        </div>
      )}
    </div>
  );
}
