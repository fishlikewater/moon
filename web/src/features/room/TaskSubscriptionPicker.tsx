import { useCallback, useEffect, useMemo, useState } from "react";
import type { Task, TaskStatus, TaskSubscription } from "@moon/shared";
import { api, errorMessage } from "../../api/client";
import { deviceScope } from "../../runtime";

const STATUS_LABELS: Record<TaskStatus, string> = {
  backlog: "待办",
  in_progress: "进行中",
  review: "待验收",
  done: "已完成",
  blocked: "已阻塞",
  cancelled: "已取消",
};

export interface TaskSubscriptionPickerProps {
  roomId: number;
  threadRootId: number;
}

/**
 * 话题-任务绑定：话题里的人类发言会自动交付给已绑定任务的执行器。
 *
 * 可绑定除已取消外的任务；已完成任务被新消息触发时会重开。
 */
export function TaskSubscriptionPicker({
  roomId,
  threadRootId,
}: TaskSubscriptionPickerProps) {
  const [tasks, setTasks] = useState<Task[]>([]);
  const [subscriptions, setSubscriptions] = useState<TaskSubscription[]>([]);
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(true);
  const [busyId, setBusyId] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const readOnly = deviceScope() === "read_only";

  const load = useCallback(async () => {
    try {
      const [nextTasks, nextSubs] = await Promise.all([
        api.tasks.list(roomId),
        api.tasks.threadSubscriptions(roomId, threadRootId),
      ]);
      setTasks(nextTasks);
      setSubscriptions(nextSubs);
      setError(null);
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setLoading(false);
    }
  }, [roomId, threadRootId]);

  useEffect(() => {
    setLoading(true);
    setSubscriptions([]);
    void load();
  }, [load]);

  const taskById = useMemo(
    () => new Map(tasks.map((task) => [task.id, task])),
    [tasks],
  );
  const boundIds = useMemo(
    () => new Set(subscriptions.map((item) => item.taskId)),
    [subscriptions],
  );
  const available = tasks.filter(
    (task) => task.status !== "cancelled" && !boundIds.has(task.id),
  );

  const bind = (taskId: number) => {
    setBusyId(taskId);
    void api.tasks
      .subscribeThread(taskId, threadRootId)
      .then(() => load())
      .catch((cause) => setError(errorMessage(cause)))
      .finally(() => setBusyId(null));
  };

  const unbind = (taskId: number) => {
    setBusyId(taskId);
    void api.tasks
      .unsubscribeThread(taskId, threadRootId)
      .then(() => load())
      .catch((cause) => setError(errorMessage(cause)))
      .finally(() => setBusyId(null));
  };

  return (
    <section className="task-subscriptions" aria-label="关联任务">
      <div className="task-subscriptions-head">
        <span className="task-subscriptions-title">关联任务</span>
        <button
          type="button"
          className="btn btn-ghost btn-sm"
          aria-expanded={open}
          disabled={readOnly || loading}
          onClick={() => setOpen((value) => !value)}
        >
          选择任务
        </button>
      </div>
      {error !== null && (
        <p className="task-subscriptions-error" role="alert">
          {error}
        </p>
      )}
      {loading ? (
        <p className="muted">正在加载关联任务…</p>
      ) : subscriptions.length === 0 ? (
        <p className="muted">未关联任务；话题消息不会自动交付。</p>
      ) : (
        <div className="task-subscription-chips">
          {subscriptions.map((subscription) => {
            const task = taskById.get(subscription.taskId);
            const title = task?.title ?? `任务 #${subscription.taskId}`;
            return (
              <span className="task-subscription-chip" key={subscription.id}>
                <span>{title}</span>
                {task !== undefined && (
                  <span className="task-subscription-status">
                    {STATUS_LABELS[task.status]}
                  </span>
                )}
                <button
                  type="button"
                  className="task-subscription-remove"
                  aria-label={`解绑 ${title}`}
                  disabled={readOnly || busyId === subscription.taskId}
                  onClick={() => unbind(subscription.taskId)}
                >
                  ×
                </button>
              </span>
            );
          })}
        </div>
      )}
      {open && (
        <div className="task-subscription-menu" role="menu">
          {available.length === 0 ? (
            <p className="muted">没有可关联的任务</p>
          ) : (
            available.map((task) => (
              <button
                type="button"
                role="menuitem"
                key={task.id}
                disabled={readOnly || busyId === task.id}
                onClick={() => bind(task.id)}
              >
                <span>#{task.id} {task.title}</span>
                <span className="task-subscription-status">
                  {STATUS_LABELS[task.status]}
                </span>
              </button>
            ))
          )}
        </div>
      )}
    </section>
  );
}
