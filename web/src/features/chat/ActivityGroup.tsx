import { useState } from "react";
import type { RunActivity } from "@moon/shared";
import { formatElapsed } from "../../components/messageView";

export interface ActivityGroupProps {
  activities: readonly RunActivity[];
  durationMs: number | null;
  running: boolean;
}

/**
 * 一次运行的活动组：默认折叠；运行中即使折叠也露出最近 5 条。
 *
 * 活动只存在于当前进程；历史运行没有活动时由投影层跳过本组件。
 */
export function ActivityGroup({
  activities,
  durationMs,
  running,
}: ActivityGroupProps) {
  const [open, setOpen] = useState(false);
  if (activities.length === 0) {
    return null;
  }

  const visible = open
    ? activities
    : running
      ? activities.slice(-5)
      : [];
  const summary = `已工作 ${formatElapsed(durationMs ?? 0)} · ${activities.length} 个动作`;
  const toggleLabel = open ? "收起" : "展开全部";

  return (
    <section className="activity-group" aria-label="运行活动">
      <button
        type="button"
        className="activity-summary"
        aria-expanded={open}
        onClick={() => setOpen((value) => !value)}
      >
        <span>{summary}</span>
        <span className="activity-toggle">{toggleLabel}</span>
      </button>
      {visible.length > 0 && (
        <ul className="activity-list">
          {visible.map((activity) => (
            <li key={activity.seq} className="activity-item">
              <span className="activity-title">{activity.title}</span>
              {activity.detail !== null && (
                <p className="activity-detail">{activity.detail}</p>
              )}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
