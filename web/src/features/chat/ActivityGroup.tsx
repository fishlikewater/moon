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

/** 单行摘要：折叠空白，过长由 CSS 截断。 */
function reasoningPreview(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}

function ReasoningEntryView({
  entry,
  live,
}: {
  entry: ReasoningEntry;
  live: boolean;
}) {
  const label = entry.count > 1 ? `思考 · ${entry.count} 段` : "思考";
  const preview = reasoningPreview(entry.text);
  return (
    <details className="activity-reasoning">
      <summary className="activity-reasoning-head">
        {live && <span className="pulse-dot" aria-hidden="true" />}
        <span>{live ? "思考中…" : label}</span>
        {preview !== "" && (
          <span className="activity-reasoning-preview">{preview}</span>
        )}
      </summary>
      {entry.text !== "" && (
        <p className="activity-reasoning-text">{entry.text}</p>
      )}
    </details>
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
 * 一次运行的步骤组（ZCode 式折叠阶段组）：组头「执行工具 N 次」可点击开关；
 * 运行中默认展开步骤详情，运行结束自动收起；非运行中默认收起。
 *
 * 组内思考块与工具卡都是单行收缩行，点击展开全文；失败工具卡自动展开并标红；
 * 运行中最后一个思考块显示「思考中…」；无结构化字段的旧活动回退为标题+明细。
 */
export function ActivityGroup({ activities, running }: ActivityGroupProps) {
  const [open, setOpen] = useState(running);
  // 阶段执行完自动收起；重新进入运行中自动展开。
  useEffect(() => {
    setOpen(running);
  }, [running]);
  if (activities.length === 0) {
    return null;
  }

  const model = buildActivityGroups(activities, running);
  const lastIndex = model.entries.length - 1;

  return (
    <section className="activity-group" aria-label="运行活动">
      <details
        className="activity-fold"
        open={open}
        onToggle={(event) =>
          setOpen((event.currentTarget as HTMLDetailsElement).open)
        }
      >
        <summary className="activity-fold-head">
          <span>执行工具 {model.entries.length} 次</span>
        </summary>
        <ul className="activity-list">
          {model.entries.map((entry, index) => (
            <li key={entry.key} className={`activity-item is-${entry.kind}`}>
              <EntryView
                entry={entry}
                live={
                  running && index === lastIndex && entry.kind === "reasoning"
                }
              />
            </li>
          ))}
        </ul>
      </details>
    </section>
  );
}
