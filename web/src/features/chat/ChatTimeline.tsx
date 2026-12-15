import { useVirtualizer } from "@tanstack/react-virtual";
import { useEffect, useRef, type ReactNode, type RefObject } from "react";
import type { Agent, Message, TimelineEntry } from "@moon/shared";
import { ActivityGroup } from "./ActivityGroup";
import { MessageRow } from "./MessageRow";
import { useMessageCopyFeedback } from "./useMessageCopyFeedback";
import { formatDayLabel } from "./projection";

const NOOP = () => {};
const EMPTY_NAMES: ReadonlyMap<number, string> = new Map();
const EMPTY_MENTIONS: readonly string[] = [];

/** 行数达到该值才启用虚拟化；低于阈值保持普通渲染，便于测试与可访问性。 */
export const VIRTUALIZE_THRESHOLD = 200;

export interface ChatTimelineProps {
  rows: readonly TimelineEntry[];
  agent: Agent;
  activeRuns: Readonly<Record<number, unknown>>;
  onInspectRun: (runId: number) => void;
  onLayoutChange: () => void;
  listRef: RefObject<HTMLDivElement | null>;
  onScroll: () => void;
  /** 虚拟化总高变化时通知页面进入几何稳定窗口。 */
  onGeometryChange?: () => void;
  /** 用户滚动意图：参数表示是否向上滚动。 */
  onUserScroll?: (up: boolean) => void;
  /** 定位到指定消息；变化时滚动一次，虚拟化下按行索引定位。 */
  jumpToMessageId?: number | null;
  /** 当前需要高亮的消息。 */
  flashMessageId?: number | null;
  empty: ReactNode;
}

/** 虚拟行高度估算：日期与活动组更矮，消息按一屏 1-2 行估算。 */
function estimateRow(row: TimelineEntry | undefined): number {
  if (row === undefined) {
    return 96;
  }
  if (row.kind === "date") {
    return 44;
  }
  if (row.kind === "activities") {
    return 64;
  }
  return 96;
}

interface RowViewProps {
  row: TimelineEntry;
  agent: Agent;
  activeRuns: Readonly<Record<number, unknown>>;
  /** 每个运行最后一个活动行；只有它能展示运行中摘要。 */
  tailActivityKeys: ReadonlySet<string>;
  onInspectRun: (runId: number) => void;
  onLayoutChange: () => void;
  copiedId: number | null;
  copiedLinkId: number | null;
  copyFailedId: number | null;
  copyLinkFailedId: number | null;
  onCopy: (message: Message) => void;
  onCopyLink: (message: Message) => void;
  flashMessageId: number | null;
}

function TimelineRowView({
  row,
  agent,
  activeRuns,
  tailActivityKeys,
  onInspectRun,
  onLayoutChange,
  copiedId,
  copiedLinkId,
  copyFailedId,
  copyLinkFailedId,
  onCopy,
  onCopyLink,
  flashMessageId,
}: RowViewProps) {
  if (row.kind === "date") {
    const label = formatDayLabel(row.at, Date.now());
    return (
      <div
        className="timeline-day"
        role="separator"
        aria-label={label}
      >
        <span>{label}</span>
      </div>
    );
  }
  if (row.kind === "activities") {
    return (
      <ActivityGroup
        activities={row.activities}
        running={
          activeRuns[row.runId] !== undefined && tailActivityKeys.has(row.key)
        }
      />
    );
  }
  return (
    <MessageRow
      message={row.message}
      name={row.message.senderType === "user" ? "我" : agent.name}
      isContinuation={row.isContinuation}
      isModerator={false}
      moderatorId={null}
      agentNameById={EMPTY_NAMES}
      quoted={undefined}
      quotedName={null}
      replyToId={null}
      mentionNames={EMPTY_MENTIONS}
      durationMs={null}
      runId={row.runId}
      onInspectRun={onInspectRun}
      onReply={NOOP}
      onSideChat={NOOP}
      onCopy={onCopy}
      onCopyLink={onCopyLink}
      onToggleReaction={NOOP}
      onJumpToMessage={NOOP}
      copied={copiedId === row.message.id}
      copiedLink={copiedLinkId === row.message.id}
      copyFailed={copyFailedId === row.message.id}
      copyLinkFailed={copyLinkFailedId === row.message.id}
      reactionBusy={false}
      flash={flashMessageId === row.message.id}
      onLayoutChange={onLayoutChange}
      canReply={false}
      canReact={false}
      canSideChat={false}
      alwaysShowActions
      direct
    />
  );
}

/**
 * 直聊时间线：普通渲染与虚拟化共用同一行视图。
 *
 * 虚拟化只改变行的挂载方式，日期分隔、活动组与消息行语义保持不变。
 */
export function ChatTimeline({
  rows,
  agent,
  activeRuns,
  onInspectRun,
  onLayoutChange,
  listRef,
  onScroll,
  onGeometryChange,
  onUserScroll,
  jumpToMessageId,
  flashMessageId,
  empty,
}: ChatTimelineProps) {
  const virtual = rows.length >= VIRTUALIZE_THRESHOLD;
  const rowsRef = useRef(rows);
  rowsRef.current = rows;
  const lastTouchYRef = useRef<number | null>(null);
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => listRef.current,
    estimateSize: (index) => estimateRow(rows[index]),
    getItemKey: (index) => rows[index]?.key ?? index,
    overscan: 10,
    enabled: virtual,
  });
  const totalSize = virtualizer.getTotalSize();
  useEffect(() => {
    if (!virtual) {
      return;
    }
    onGeometryChange?.();
  }, [virtual, rows.length, totalSize, onGeometryChange]);
  // 外部定位只处理一次参数变化；rows 更新不应重复滚动。
  useEffect(() => {
    if (jumpToMessageId === undefined || jumpToMessageId === null) {
      return;
    }
    const index = rowsRef.current.findIndex(
      (row) => row.kind === "message" && row.message.id === jumpToMessageId,
    );
    if (index < 0) {
      return;
    }
    if (virtual) {
      virtualizer.scrollToIndex(index, { align: "center" });
    } else {
      document
        .getElementById(`message-${jumpToMessageId}`)
        ?.scrollIntoView?.({ behavior: "smooth", block: "center" });
    }
    // virtualizer 每次渲染是稳定实例；只在定位目标变化时滚动。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [jumpToMessageId]);
  const {
    copiedId,
    copiedLinkId,
    copyFailedId,
    copyLinkFailedId,
    copyText,
    copyLink,
  } = useMessageCopyFeedback();
  const lastActivityKeyByRun = new Map<number, string>();
  for (const row of rows) {
    if (row.kind === "activities") {
      lastActivityKeyByRun.set(row.runId, row.key);
    }
  }
  const tailActivityKeys = new Set(lastActivityKeyByRun.values());
  const rowProps = {
    agent,
    activeRuns,
    tailActivityKeys,
    onInspectRun,
    onLayoutChange,
    copiedId,
    copiedLinkId,
    copyFailedId,
    copyLinkFailedId,
    onCopy: (message: Message) => void copyText(message),
    onCopyLink: (message: Message) => void copyLink(message),
    flashMessageId: flashMessageId ?? null,
  };

  return (
    <div
      className={virtual ? "message-list is-virtual" : "message-list"}
      ref={listRef}
      onScroll={onScroll}
      onWheel={(event) => onUserScroll?.(event.deltaY < 0)}
      onTouchStart={(event) => {
        lastTouchYRef.current = event.touches[0]?.clientY ?? null;
      }}
      onTouchMove={(event) => {
        const previous = lastTouchYRef.current;
        const current = event.touches[0]?.clientY;
        if (current === undefined) {
          return;
        }
        lastTouchYRef.current = current;
        // 手指下移代表内容向更早消息滚动；手指上移是在回到底部，不取消贴底。
        if (previous !== null && current > previous) {
          onUserScroll?.(true);
        }
      }}
      onTouchEnd={() => {
        lastTouchYRef.current = null;
      }}
      onKeyDown={(event) => {
        if (["PageUp", "ArrowUp", "Home"].includes(event.key)) {
          onUserScroll?.(true);
        } else if (["PageDown", "ArrowDown", "End"].includes(event.key)) {
          onUserScroll?.(false);
        }
      }}
    >
      {rows.length === 0
        ? empty
        : virtual
          ? (
              <div
                className="chat-virtual"
                style={{ height: virtualizer.getTotalSize() }}
              >
                {virtualizer.getVirtualItems().map((virtualRow) => {
                  const row = rows[virtualRow.index];
                  if (row === undefined) {
                    return null;
                  }
                  return (
                    <div
                      key={row.key}
                      className="chat-virtual-row"
                      data-index={virtualRow.index}
                      ref={virtualizer.measureElement}
                      style={{
                        transform: `translateY(${virtualRow.start}px)`,
                      }}
                    >
                      <TimelineRowView row={row} {...rowProps} />
                    </div>
                  );
                })}
              </div>
            )
          : rows.map((row) => (
              <TimelineRowView key={row.key} row={row} {...rowProps} />
            ))}
    </div>
  );
}
