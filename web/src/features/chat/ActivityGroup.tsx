import { useEffect, useState } from "react";
import type { RunActivity } from "@moon/shared";
import { formatElapsed } from "../../components/messageView";
import {
  buildActivityGroups,
  type ActivityGroupEntry,
  type ReasoningEntry,
  type ToolCardEntry,
  type ToolCardStatus,
} from "./activityModel";

const TOOL_STATUS_LABELS: Record<ToolCardStatus, string> = {
  ok: "成功",
  failed: "失败",
  running: "运行中",
  unfinished: "未完成",
};

/** 尽量把输入 JSON 排版成可读文本；截断后的文本按原文展示。 */
function prettyJson(text: string | null): string | null {
  if (text === null || text === "") {
    return null;
  }
  try {
    return JSON.stringify(JSON.parse(text), null, 2);
  } catch {
    return text;
  }
}

function ToolEntryView({ entry }: { entry: ToolCardEntry }) {
  const [open, setOpen] = useState(entry.status === "failed");
  const failed = entry.status === "failed";
  // 运行中失败时才拿到结果：状态变为失败时自动展开。
  useEffect(() => {
    if (failed) {
      setOpen(true);
    }
  }, [failed]);
  const input = prettyJson(entry.input);
  return (
    <details
      className={`activity-tool is-${entry.status}`}
      open={open}
      onToggle={(event) =>
        setOpen((event.currentTarget as HTMLDetailsElement).open)
      }
    >
      <summary>
        <span className="activity-tool-name">{entry.name}</span>
        {entry.summary !== null && entry.summary !== "" && (
          <span className="activity-tool-arg">{entry.summary}</span>
        )}
        <span className="activity-tool-status">
          {TOOL_STATUS_LABELS[entry.status]}
        </span>
      </summary>
      {input !== null && <pre className="activity-tool-input">{input}</pre>}
      {entry.result !== null && entry.result.trim() !== "" && (
        <p className="activity-tool-result">{entry.result}</p>
      )}
    </details>
  );
}

function ReasoningEntryView({ entry }: { entry: ReasoningEntry }) {
  const label = entry.count > 1 ? `思考 · ${entry.count} 段` : "思考";
  return (
    <details className="activity-reasoning">
      <summary>{label}</summary>
      {entry.text !== "" && (
        <p className="activity-reasoning-text">{entry.text}</p>
      )}
    </details>
  );
}

function MetaEntryView({ entry }: { entry: Extract<ActivityGroupEntry, { kind: "meta" }> }) {
  const { activity } = entry;
  const kindLabel =
    activity.kind === "usage" ? "用量" : activity.kind === "approval" ? "审批" : "提示";
  return (
    <div className="activity-meta">
      <span className="activity-meta-kind">{kindLabel}</span>
      <span className="activity-meta-title">{activity.title}</span>
      {activity.detail !== null && (
        <span className="activity-meta-detail">{activity.detail}</span>
      )}
    </div>
  );
}

function EntryView({ entry }: { entry: ActivityGroupEntry }) {
  if (entry.kind === "reasoning") {
    return <ReasoningEntryView entry={entry} />;
  }
  if (entry.kind === "tool") {
    return <ToolEntryView entry={entry} />;
  }
  if (entry.kind === "meta") {
    return <MetaEntryView entry={entry} />;
  }
  return (
    <>
      <span className="activity-title">{entry.activity.title}</span>
      {entry.activity.detail !== null && (
        <p className="activity-detail">{entry.activity.detail}</p>
      )}
    </>
  );
}

export interface ActivityGroupProps {
  activities: readonly RunActivity[];
  durationMs: number | null;
  running: boolean;
}

/**
 * 一次运行的活动组（ZCode 式）：默认折叠；运行中即使折叠也露出最近 5 组。
 *
 * 连续思考合并为折叠块，工具按 toolCallId 配对成卡片；失败卡片自动展开
 * 并标红。无结构化字段的旧活动回退为标题+明细。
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

  const model = buildActivityGroups(activities, running);
  const elapsed = formatElapsed(durationMs ?? 0);
  const summary =
    model.toolCount > 0
      ? `已工作 ${elapsed} · ${model.activityCount} 个动作 · ${model.toolCount} 次工具`
      : `已工作 ${elapsed} · ${model.activityCount} 个动作`;
  const toggleLabel = open ? "收起" : "展开全部";

  const visible = open
    ? model.entries
    : running
      ? model.entries.slice(-5)
      : [];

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
          {visible.map((entry) => (
            <li key={entry.key} className={`activity-item is-${entry.kind}`}>
              <EntryView entry={entry} />
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
