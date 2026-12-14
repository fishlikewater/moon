import { useEffect, useState } from "react";
import type { RunActivity } from "@moon/shared";
import {
  buildActivityGroups,
  type ActivityGroupEntry,
  type MetaEntry,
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
  const running = entry.status === "running";
  return (
    <details
      className={`activity-tool is-${entry.status}`}
      open={open}
      onToggle={(event) =>
        setOpen((event.currentTarget as HTMLDetailsElement).open)
      }
    >
      <summary>
        <span
          className={
            running ? "activity-tool-dot pulse-dot" : "activity-tool-dot"
          }
          aria-hidden="true"
        />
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

function ReasoningEntryView({
  entry,
  live,
}: {
  entry: ReasoningEntry;
  live: boolean;
}) {
  const label = entry.count > 1 ? `思考 · ${entry.count} 段` : "思考";
  return (
    <div className="activity-reasoning">
      <div className="activity-reasoning-head">
        {live && <span className="pulse-dot" aria-hidden="true" />}
        <span>{live ? "思考中…" : label}</span>
      </div>
      {entry.text !== "" && (
        <p className="activity-reasoning-text">{entry.text}</p>
      )}
    </div>
  );
}

function MetaEntryView({ entry }: { entry: MetaEntry }) {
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

function EntryView({
  entry,
  live,
}: {
  entry: ActivityGroupEntry;
  live: boolean;
}) {
  if (entry.kind === "reasoning") {
    return <ReasoningEntryView entry={entry} live={live} />;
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
  running: boolean;
}

/**
 * 一次运行的步骤流（ZCode 式）：思考块与工具卡按发生顺序常显，
 * 不做整体折叠；运行中最后一个思考块显示「思考中…」。
 *
 * 失败工具卡自动展开并标红；无结构化字段的旧活动回退为标题+明细。
 */
export function ActivityGroup({ activities, running }: ActivityGroupProps) {
  if (activities.length === 0) {
    return null;
  }

  const model = buildActivityGroups(activities, running);
  const lastIndex = model.entries.length - 1;

  return (
    <section className="activity-group" aria-label="运行活动">
      <ul className="activity-list">
        {model.entries.map((entry, index) => (
          <li key={entry.key} className={`activity-item is-${entry.kind}`}>
            <EntryView
              entry={entry}
              live={running && index === lastIndex && entry.kind === "reasoning"}
            />
          </li>
        ))}
      </ul>
    </section>
  );
}
