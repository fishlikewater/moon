import { useEffect, useMemo, useRef } from "react";
import type { FormEvent } from "react";
import type { Message } from "@moon/shared";
import { Dialog } from "../../components/ui/Dialog";
import { groupMessages } from "../../components/messageView";
import { MessageRow } from "../chat";
import { TaskSubscriptionPicker } from "./TaskSubscriptionPicker";

export interface ThreadPanelProps {
  open: boolean;
  rootId: number | null;
  root: Message | null;
  replies: readonly Message[];
  messageById: ReadonlyMap<number, Message>;
  agentNameById: ReadonlyMap<number, string>;
  builtinModeratorId: number | null;
  senderName: (message: Message) => string;
  runIdByMessageId: Readonly<Record<number, number>>;
  runDurations: Readonly<Record<number, number>>;
  loading: boolean;
  sending: boolean;
  error: string | null;
  draft: string;
  onDraftChange: (value: string) => void;
  onSend: () => void;
  onClose: () => void;
  onInspectRun: (runId: number) => void;
  onCopy: (message: Message) => void;
  onCopyLink: (message: Message) => void;
  onToggleReaction: (messageId: number, emoji: string) => void;
  onDeleteMessage: (message: Message) => void;
  onRestoreMessage: (message: Message) => void;
}

/** 右侧话题检查器：根 + 线程回复，输入区固定在底部。 */
export function ThreadPanel({
  open,
  rootId,
  root,
  replies,
  messageById,
  agentNameById,
  builtinModeratorId,
  senderName,
  runIdByMessageId,
  runDurations,
  loading,
  sending,
  error,
  draft,
  onDraftChange,
  onSend,
  onClose,
  onInspectRun,
  onCopy,
  onCopyLink,
  onToggleReaction,
  onDeleteMessage,
  onRestoreMessage,
}: ThreadPanelProps) {
  const listRef = useRef<HTMLDivElement | null>(null);
  const readOnly = root?.deletedAt != null;
  const replyCount = Math.max(root?.threadReplyCount ?? 0, replies.length);
  const items = useMemo(
    () => (root === null ? replies : [root, ...replies]),
    [root, replies],
  );
  const grouped = useMemo(() => groupMessages(items), [items]);

  useEffect(() => {
    const list = listRef.current;
    if (list !== null) {
      list.scrollTop = list.scrollHeight;
    }
  }, [rootId, replies.length, loading]);

  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    onSend();
  };

  return (
    <Dialog
      open={open}
      title="话题"
      panelClassName="thread-drawer"
      onClose={onClose}
      footer={
        <form className="thread-composer" onSubmit={submit}>
          <label className="sr-only" htmlFor="thread-composer-input">
            话题回复
          </label>
          <textarea
            id="thread-composer-input"
            value={draft}
            placeholder={
              readOnly
                ? "根消息已删除，话题只读"
                : "在话题中回复，@ 成员才会得到回复…"
            }
            onChange={(event) => onDraftChange(event.target.value)}
            disabled={readOnly || sending}
            rows={2}
          />
          <div className="thread-composer-actions">
            <button
              type="submit"
              className="btn btn-primary btn-sm"
              disabled={readOnly || sending || draft.trim() === ""}
            >
              {sending ? "发送中…" : "发送"}
            </button>
          </div>
        </form>
      }
    >
      {root !== null && (
        <p className="thread-summary">共 {replyCount} 条回复</p>
      )}
      {root !== null && (
        <TaskSubscriptionPicker roomId={root.roomId} threadRootId={root.id} />
      )}
      <div className="thread-body" ref={listRef}>
        {loading && root === null ? (
          <p className="muted">正在加载话题…</p>
        ) : error !== null ? (
          <p className="banner error" role="alert">
            {error}
          </p>
        ) : grouped.length === 0 ? (
          <p className="empty-state">
            还没有话题回复。发送第一条消息开始话题。
          </p>
        ) : (
          grouped.map(({ message, isContinuation }) => {
            const runId =
              message.runId ?? runIdByMessageId[message.id] ?? null;
            const replyToId =
              message.replyToMessageId ??
              message.discussion?.replyToMessageId ??
              null;
            const quoted =
              replyToId === null ? undefined : messageById.get(replyToId);
            return (
              <MessageRow
                key={message.id}
                message={message}
                name={senderName(message)}
                isContinuation={isContinuation}
                isModerator={
                  builtinModeratorId !== null &&
                  message.senderAgentId === builtinModeratorId
                }
                moderatorId={builtinModeratorId}
                agentNameById={agentNameById}
                quoted={quoted}
                quotedName={quoted === undefined ? null : senderName(quoted)}
                replyToId={replyToId}
                mentionNames={[]}
                durationMs={
                  runId === null ? null : (runDurations[runId] ?? null)
                }
                runId={runId}
                onInspectRun={onInspectRun}
                onReply={() => {}}
                onSideChat={() => {}}
                onCopy={onCopy}
                onCopyLink={onCopyLink}
                onToggleReaction={onToggleReaction}
                onJumpToMessage={() => {}}
                copied={false}
                copiedLink={false}
                reactionBusy={false}
                flash={false}
                onLayoutChange={() => {}}
                canReply={false}
                canSideChat={false}
                // 根只读时整面板只读；未删除的消息行保留表情与删除。
                canReact={!readOnly && message.deletedAt == null}
                onDelete={readOnly ? undefined : onDeleteMessage}
                onRestore={onRestoreMessage}
                deletedLabel={
                  message.id === rootId ? "根消息已删除" : "消息已删除"
                }
              />
            );
          })
        )}
      </div>
      <span className="sr-only" aria-live="polite">
        {sending ? "正在发送话题回复" : ""}
      </span>
    </Dialog>
  );
}
