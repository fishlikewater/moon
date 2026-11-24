import { useEffect, useRef, useState } from "react";
import type { Task, WorktreeStatus } from "@moon/shared";
import { api, errorMessage } from "../api/client";

type WorktreeAction = "merge" | "remove";

const CONFIRM_TEXTS: Record<WorktreeAction, string> = {
  merge:
    "确认把任务分支合并回主工作区当前分支？主工作区有未提交改动或存在冲突时会被拒绝。",
  remove:
    "确认清理任务 worktree 与分支？未合并的改动会丢失，主工作区不受影响。",
};

const CONFIRM_LABELS: Record<WorktreeAction, string> = {
  merge: "确认合并",
  remove: "确认清理",
};

export interface TaskWorktreeSectionProps {
  task: Task;
}

/**
 * 任务隔离区：展示任务 worktree 的分支、目录与状态，并提供合并/清理入口。
 *
 * `task.worktreePath` 为空表示未启用（房间不是 Git 仓库或任务尚未启动），
 * 此时不请求状态接口。合并与清理都必须二次确认；运行中的任务由服务端拒绝，
 * 界面提前禁用入口避免无效请求。
 */
export default function TaskWorktreeSection({ task }: TaskWorktreeSectionProps) {
  const [status, setStatus] = useState<WorktreeStatus | null>(null);
  const [loading, setLoading] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [pending, setPending] = useState<WorktreeAction | null>(null);
  const [busy, setBusy] = useState(false);
  const [removed, setRemoved] = useState(false);
  const [merged, setMerged] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);
  const [shouldReturnFocus, setShouldReturnFocus] = useState(false);
  // 确认块卸载后按钮组会重新挂载，因此按动作分别持有 ref，归还焦点时取新节点。
  const mergeButtonRef = useRef<HTMLButtonElement | null>(null);
  const removeButtonRef = useRef<HTMLButtonElement | null>(null);
  const lastActionRef = useRef<WorktreeAction>("merge");
  const confirmRef = useRef<HTMLButtonElement | null>(null);
  const taskKeyRef = useRef(`${task.id}:${task.worktreePath ?? ""}`);

  const running = task.status === "in_progress";
  const enabled = task.worktreePath !== null && !removed;

  // 切换到另一个任务（或该任务换/失去 worktree）时清掉上一任务的本地状态。
  useEffect(() => {
    const key = `${task.id}:${task.worktreePath ?? ""}`;
    if (taskKeyRef.current !== key) {
      taskKeyRef.current = key;
      setRemoved(false);
      setShouldReturnFocus(false);
      setPending(null);
    }
  }, [task.id, task.worktreePath]);

  // 确认态把焦点移到确认按钮，取消或完成后退回对应触发按钮。
  useEffect(() => {
    if (pending !== null) {
      confirmRef.current?.focus();
    } else if (shouldReturnFocus) {
      const trigger =
        lastActionRef.current === "merge"
          ? mergeButtonRef.current
          : removeButtonRef.current;
      trigger?.focus();
      setShouldReturnFocus(false);
    }
  }, [pending, shouldReturnFocus]);

  useEffect(() => {
    setStatus(null);
    setLoadError(null);
    setActionError(null);
    setMerged(false);
    if (task.worktreePath === null) {
      return;
    }
    let cancelled = false;
    setLoading(true);
    void api.tasks
      .worktree(task.id)
      .then((next) => {
        if (!cancelled) {
          setStatus(next);
        }
      })
      .catch((cause: unknown) => {
        if (!cancelled) {
          setLoadError(errorMessage(cause));
        }
      })
      .finally(() => {
        if (!cancelled) {
          setLoading(false);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [task.id, task.worktreePath, task.updatedAt, reloadKey]);

  const cancel = () => {
    setShouldReturnFocus(true);
    setPending(null);
  };

  const handleAction = async (action: WorktreeAction) => {
    setBusy(true);
    setActionError(null);
    try {
      if (action === "merge") {
        await api.tasks.mergeWorktree(task.id);
        setMerged(true);
        // 合并后按钮仍在，确认块卸载时把焦点归还触发按钮。
        setShouldReturnFocus(true);
      } else {
        await api.tasks.removeWorktree(task.id);
        setRemoved(true);
        setStatus(null);
      }
      setPending(null);
    } catch (cause) {
      setActionError(errorMessage(cause));
      setShouldReturnFocus(true);
      setPending(null);
    } finally {
      setBusy(false);
    }
  };

  if (!enabled) {
    return (
      <section className="detail-worktree" aria-label="任务隔离">
        <h3>任务隔离</h3>
        {removed ? (
          <p className="detail-worktree-result" role="status">
            已清理任务 worktree 与分支，主工作区不受影响。
          </p>
        ) : (
          <p className="muted small">
            未启用：房间主工作区不是 Git 仓库，或任务尚未启动。
          </p>
        )}
      </section>
    );
  }

  const stateLabel = loading
    ? "读取中…"
    : status === null
      ? "未知"
      : !status.exists
        ? "目录缺失"
        : status.dirty
          ? "有未提交改动"
          : "干净";

  return (
    <section className="detail-worktree" aria-label="任务隔离">
      <h3>任务隔离</h3>
      <dl className="detail-fields">
        <div className="detail-row">
          <dt>分支</dt>
          <dd>{task.worktreeBranch ?? status?.branch ?? "—"}</dd>
        </div>
        <div className="detail-row">
          <dt>目录</dt>
          <dd className="detail-desc">{task.worktreePath}</dd>
        </div>
        <div className="detail-row">
          <dt>状态</dt>
          <dd>{stateLabel}</dd>
        </div>
      </dl>

      {loadError !== null && (
        <p className="banner error" role="alert">
          {loadError}
        </p>
      )}

      {running ? (
        <p className="muted small">任务进行中，结束后可合并或清理。</p>
      ) : pending === null ? (
        <div className="detail-actions-row">
          <button
            type="button"
            ref={mergeButtonRef}
            className="btn btn-secondary btn-sm"
            onClick={() => {
              lastActionRef.current = "merge";
              setPending("merge");
            }}
          >
            合并到主分支
          </button>
          <button
            type="button"
            ref={removeButtonRef}
            className="btn btn-danger btn-sm"
            onClick={() => {
              lastActionRef.current = "remove";
              setPending("remove");
            }}
          >
            清理 worktree
          </button>
        </div>
      ) : (
        <div
          className="detail-worktree-confirm"
          role="alertdialog"
          aria-label="确认 worktree 操作"
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.preventDefault();
              cancel();
            }
          }}
        >
          <p>{CONFIRM_TEXTS[pending]}</p>
          <div className="detail-actions-row">
            <button
              type="button"
              ref={confirmRef}
              className={
                pending === "merge"
                  ? "btn btn-primary btn-sm"
                  : "btn btn-danger btn-sm"
              }
              disabled={busy}
              onClick={() => void handleAction(pending)}
            >
              {busy ? "处理中…" : CONFIRM_LABELS[pending]}
            </button>
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              disabled={busy}
              onClick={cancel}
            >
              取消
            </button>
          </div>
        </div>
      )}

      {merged && (
        <p className="detail-worktree-result" role="status">
          已把任务分支合并回主工作区。
        </p>
      )}
      {actionError !== null && (
        <p className="banner error" role="alert">
          {actionError}
        </p>
      )}
      {!loading && status !== null && !status.exists && (
        <button
          type="button"
          className="btn btn-ghost btn-sm"
          onClick={() => setReloadKey((key) => key + 1)}
        >
          重新检查
        </button>
      )}
    </section>
  );
}
