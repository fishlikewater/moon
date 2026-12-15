import { useEffect, useRef, useState, type ReactNode } from "react";
import type { RunActivity } from "@moon/shared";
import {
  buildActivityGroups,
  extractReadableToolText,
  formatGroupStatistics,
  groupActivityEntries,
  pickGroupIconCategory,
  toolArgsText,
  toolCommandText,
  toolDisplayText,
  type ActivitySummaryEntry,
  type LegacyEntry,
  type MetaEntry,
  type ReasoningEntry,
  type ToolCardEntry,
  type ToolCardStatus,
  type ToolCategory,
} from "./activityModel";
import {
  BrainIcon,
  ChevronRightIcon,
  EyeIcon,
  PencilIcon,
  TerminalIcon,
  WrenchIcon,
} from "./icons";

const TOOL_LABELS: Record<ToolCategory, Record<ToolCardStatus, string>> = {
  run: {
    running: "正在执行",
    ok: "已执行",
    failed: "执行失败",
    unfinished: "未完成",
  },
  explore: {
    running: "正在查看",
    ok: "已查看",
    failed: "查看失败",
    unfinished: "未完成",
  },
  change: {
    running: "正在修改",
    ok: "已修改",
    failed: "修改失败",
    unfinished: "未完成",
  },
  other: {
    running: "正在调用",
    ok: "已调用",
    failed: "调用失败",
    unfinished: "未完成",
  },
};

function categoryIcon(category: ToolCategory | "reasoning"): ReactNode {
  switch (category) {
    case "run":
      return <TerminalIcon />;
    case "explore":
      return <EyeIcon />;
    case "change":
      return <PencilIcon />;
    case "reasoning":
      return <BrainIcon />;
    default:
      return <WrenchIcon />;
  }
}

function joinClass(...parts: Array<string | false | undefined>): string {
  return parts.filter(Boolean).join(" ");
}

/** 折叠状态：首次展开后保持内容挂载，供收起过渡继续读取高度。 */
function useCollapsible() {
  const [open, setOpen] = useState(false);
  const [mounted, setMounted] = useState(false);
  const toggle = () => {
    if (!open) {
      setMounted(true);
    }
    setOpen(!open);
  };
  return { open, mounted, toggle };
}

/** 折叠体：button 控制 aria-expanded，网格行高过渡由 CSS 驱动。 */
function CollapsibleShell({
  className,
  open,
  onToggle,
  headerClassName,
  headerTitle,
  headerContent,
  rowKind,
  toolStatus,
  toolCategory,
  children,
}: {
  className: string;
  open: boolean;
  onToggle: () => void;
  headerClassName: string;
  headerTitle?: string;
  headerContent: ReactNode;
  rowKind: string;
  toolStatus?: ToolCardStatus;
  toolCategory?: ToolCategory;
  children: ReactNode;
}) {
  return (
    <div
      className={joinClass("activity-collapsible", className, open && "is-open")}
      data-activity-row={rowKind}
      data-tool-status={toolStatus}
      data-tool-category={toolCategory}
    >
      <button
        type="button"
        className={headerClassName}
        aria-expanded={open}
        onClick={onToggle}
        title={headerTitle}
      >
        {headerContent}
        <span className="activity-chevron" aria-hidden="true">
          <ChevronRightIcon />
        </span>
      </button>
      <div className="activity-collapsible-body">
        <div className="activity-collapsible-inner">{children}</div>
      </div>
    </div>
  );
}

/** 运行中思考摘要：取最后一行非空文本，随内容增长滚到末尾。 */
function reasoningPreviewLine(text: string): string {
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  for (let index = lines.length - 1; index >= 0; index -= 1) {
    const line = lines[index]?.trim() ?? "";
    if (line !== "") {
      return line;
    }
  }
  return "";
}

function ReasoningPreview({ text }: { text: string }) {
  const viewportRef = useRef<HTMLSpanElement | null>(null);
  useEffect(() => {
    const node = viewportRef.current;
    if (node) {
      node.scrollLeft = node.scrollWidth;
    }
  }, [text]);
  return (
    <span className="activity-reasoning-preview" ref={viewportRef}>
      <span className="activity-reasoning-preview-text">{text}</span>
    </span>
  );
}

/** 单行摘要内容：独立行与运行中分组头部共用，避免复制文案与状态规则。 */
function EntrySummaryContent({
  entry,
  live = false,
  shimmer = false,
  hideIcon = false,
}: {
  entry: ActivitySummaryEntry;
  live?: boolean;
  shimmer?: boolean;
  hideIcon?: boolean;
}) {
  if (entry.kind === "reasoning") {
    const preview = live ? reasoningPreviewLine(entry.text) : "";
    return (
      <>
        {!hideIcon && (
          <span className="activity-icon">{categoryIcon("reasoning")}</span>
        )}
        <span
          className={joinClass(
            "activity-label",
            (live || shimmer) && "activity-shimmer",
          )}
        >
          {live ? "正在思考" : "思考"}
        </span>
        {preview !== "" && <ReasoningPreview text={preview} />}
      </>
    );
  }
  const running = entry.status === "running";
  const failed = entry.status === "failed";
  return (
    <>
      {!hideIcon && (
        <span className="activity-icon">{categoryIcon(entry.category)}</span>
      )}
      <span
        className={joinClass(
          "activity-label",
          (running || shimmer) && "activity-shimmer",
          failed && "is-failed",
        )}
      >
        {TOOL_LABELS[entry.category][entry.status]}
      </span>
      <span className="activity-tool-text">{toolDisplayText(entry)}</span>
    </>
  );
}

function ReasoningRow({
  entry,
  live,
  hideIcon = false,
}: {
  entry: ReasoningEntry;
  live: boolean;
  hideIcon?: boolean;
}) {
  const { open, mounted, toggle } = useCollapsible();
  return (
    <CollapsibleShell
      className="activity-reasoning"
      open={open}
      onToggle={toggle}
      headerClassName="activity-line activity-reasoning-head"
      headerContent={
        <EntrySummaryContent entry={entry} live={live} hideIcon={hideIcon} />
      }
      rowKind="reasoning"
    >
      {mounted && entry.text !== "" && (
        <p className="activity-reasoning-text">{entry.text}</p>
      )}
    </CollapsibleShell>
  );
}

function ToolRow({
  entry,
  hideIcon = false,
}: {
  entry: ToolCardEntry;
  hideIcon?: boolean;
}) {
  const { open, mounted, toggle } = useCollapsible();
  const failed = entry.status === "failed";
  const command = toolCommandText(entry);
  const argsText = toolArgsText(entry);
  const output = entry.resultText;
  const title = failed ? (output ?? undefined) : entry.name;
  return (
    <CollapsibleShell
      className={joinClass("activity-tool", `is-${entry.status}`)}
      open={open}
      onToggle={toggle}
      headerClassName="activity-line activity-tool-head"
      headerTitle={title}
      headerContent={
        <EntrySummaryContent entry={entry} hideIcon={hideIcon} />
      }
      rowKind="tool"
      toolStatus={entry.status}
      toolCategory={entry.category}
    >
      {mounted && (
        <div className="activity-tool-detail">
          {command !== null ? (
            <pre className="activity-tool-command">{command}</pre>
          ) : argsText !== null ? (
            <pre className="activity-tool-args">{argsText}</pre>
          ) : null}
          {output !== null && output !== "" ? (
            <pre
              className={joinClass(
                "activity-tool-output",
                failed && "is-failed",
              )}
            >
              {output}
            </pre>
          ) : entry.status === "ok" || failed ? (
            <p className="activity-tool-empty">没有输出。</p>
          ) : null}
        </div>
      )}
    </CollapsibleShell>
  );
}

function MetaRow({ entry }: { entry: MetaEntry }) {
  const { activity } = entry;
  const kindLabel =
    activity.kind === "usage"
      ? "用量"
      : activity.kind === "approval"
        ? "审批"
        : "提示";
  const detail = extractReadableToolText(activity.detail);
  return (
    <div className="activity-meta">
      <span className="activity-meta-kind">{kindLabel}</span>
      <span className="activity-meta-title">{activity.title}</span>
      {detail !== null && detail !== "" && (
        <span className="activity-meta-detail" title={detail}>
          {detail}
        </span>
      )}
    </div>
  );
}

function LegacyRow({ entry }: { entry: LegacyEntry }) {
  const detail = extractReadableToolText(entry.activity.detail);
  return (
    <div className="activity-line activity-legacy" data-activity-row="legacy">
      <span className="activity-icon">
        <WrenchIcon />
      </span>
      <span className="activity-label">{entry.activity.title}</span>
      {detail !== null && detail !== "" && (
        <span className="activity-tool-text">{detail}</span>
      )}
    </div>
  );
}

function findActiveEntry(
  entries: readonly ActivitySummaryEntry[],
): ActivitySummaryEntry | undefined {
  // 尾部思考在运行中视为流式活动；更早的完整思考不算活动。
  const last = entries.at(-1);
  if (last?.kind === "reasoning") {
    return last;
  }
  for (let index = entries.length - 1; index >= 0; index -= 1) {
    const entry = entries[index]!;
    if (entry.kind === "tool" && entry.status === "running") {
      return entry;
    }
  }
  return undefined;
}

function SummaryGroup({
  entries,
  running,
}: {
  entries: readonly ActivitySummaryEntry[];
  running: boolean;
}) {
  const { open, mounted, toggle } = useCollapsible();
  const scrollRef = useRef<HTMLDivElement | null>(null);
  useEffect(() => {
    if (!running || !open) {
      return;
    }
    const node = scrollRef.current;
    if (node) {
      node.scrollTop = node.scrollHeight;
    }
  }, [entries, open, running]);

  const active = running ? findActiveEntry(entries) : undefined;
  const current = active ?? entries.at(-1);
  const hasActiveItem = active !== undefined;
  const preview = running && !open && current !== undefined;
  const statistics = formatGroupStatistics(entries, !running);
  const iconCategory = pickGroupIconCategory(entries);

  return (
    <CollapsibleShell
      className="activity-summary-group"
      open={open}
      onToggle={toggle}
      headerClassName="activity-line activity-group-head"
      headerContent={
        <>
          <span className="activity-icon">{categoryIcon(iconCategory)}</span>
          {preview && current !== undefined ? (
            <span className="activity-group-preview" key={current.key}>
              <EntrySummaryContent
                entry={current}
                live={active === current && current.kind === "reasoning"}
                shimmer
                hideIcon
              />
            </span>
          ) : (
            <span
              className={joinClass(
                "activity-group-statistics",
                running && !hasActiveItem && "activity-shimmer",
              )}
            >
              {statistics}
            </span>
          )}
        </>
      }
      rowKind="group"
    >
      {mounted && (
        <div className="activity-group-scroll" ref={scrollRef}>
          <div className="activity-group-rail">
            {entries.map((entry) =>
              entry.kind === "reasoning" ? (
                <ReasoningRow
                  key={entry.key}
                  entry={entry}
                  live={running && entry === entries.at(-1)}
                  hideIcon
                />
              ) : (
                <ToolRow key={entry.key} entry={entry} hideIcon />
              ),
            )}
          </div>
        </div>
      )}
    </CollapsibleShell>
  );
}

export interface ActivityGroupProps {
  activities: readonly RunActivity[];
  running: boolean;
}

/**
 * 一次运行的活动流（ZCode 式）：
 *
 * - 思考与工具都是单行无边框摘要行，点击展开详情；运行中只保留一个活动摘要。
 * - 连续摘要条目（思考与分类非 other 的工具）≥2 合成统计分组：完成显示
 *   「已查阅/已执行/已修改」统计，运行中的尾组收起时显示当前活动摘要。
 * - other 工具、旧工具活动与用量/提示/审批作为边界单独成行；运行结束自动
 *   从当前活动摘要切换为统计行。
 */
export function ActivityGroup({ activities, running }: ActivityGroupProps) {
  if (activities.length === 0) {
    return null;
  }
  const model = buildActivityGroups(activities, running);
  const blocks = groupActivityEntries(model.entries);

  return (
    <section className="activity-group" aria-label="运行活动">
      <div className="activity-work">
        {blocks.map((block, index) => {
          const isTailBlock = running && index === blocks.length - 1;
          if (block.kind === "group") {
            return (
              <SummaryGroup
                key={block.key}
                entries={block.entries}
                running={isTailBlock}
              />
            );
          }
          const entry = block.entry;
          if (entry.kind === "reasoning") {
            return (
              <ReasoningRow
                key={entry.key}
                entry={entry}
                live={isTailBlock && running}
              />
            );
          }
          if (entry.kind === "tool") {
            return <ToolRow key={entry.key} entry={entry} />;
          }
          if (entry.kind === "meta") {
            return <MetaRow key={entry.key} entry={entry} />;
          }
          return <LegacyRow key={entry.key} entry={entry} />;
        })}
      </div>
    </section>
  );
}
