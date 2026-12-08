import { lazy, memo, Suspense, useEffect, useRef, useState } from "react";
import type { Message } from "@moon/shared";
import { AgentAvatar } from "../../components/AgentAvatar";
import { ContextMenu, useContextMenu } from "../../components/ContextMenu";
import { buildMessageMenuItems } from "../../components/messageContextMenu";
import {
  isInteractiveMessage,
  REACTION_EMOJIS,
  splitMentions,
} from "../../components/messageInteractions";
import {
  discussionMessageKind,
  discussionStanceLabel,
  discussionStopVoteLabel,
  formatDiscussionConclusion,
  summarizeQuote,
} from "../../components/discussionView";
import { collaborationRoleLabel } from "../../components/collaborationView";
import {
  extractHeadings,
  formatElapsed,
  moderatorMessageClass,
  shouldCollapse,
} from "../../components/messageView";
import { formatModeratorTranscript } from "../../components/moderatorProtocol";
import { MessageAttachments } from "./attachments";
import { RunOutputFiles } from "./RunOutputFiles";

// Markdown 依赖体积较大；按需加载，避免拖慢房间页首屏与主 chunk。
const MarkdownContent = lazy(() => import("../../components/MarkdownContent"));

function formatMessageTime(ms: number): string {
  return new Date(ms).toLocaleTimeString("zh-CN", {
    hour12: false,
    hour: "2-digit",
    minute: "2-digit",
  });
}

/**
 * 系统消息是否按 Markdown 渲染。
 *
 * 只识别长度足够、且标题位于开头（允许「主持人总结：」这类短标签前缀）
 * 或含列表结构的内容；运行失败堆栈里的 `# ...` 命令行不算标题，
 * 短通知也不升级为 Markdown。主持人总结以「主持人总结：## 结论」形式落库。
 */
export function isSystemMarkdown(content: string): boolean {
  const text = content.trim();
  if (text.length < 80) {
    return false;
  }
  if (/^(?:[^\n]{1,24}：)?\s*#{1,4}\s/.test(text)) {
    return true;
  }
  return /\n\s*[-*]\s/.test(text);
}

/** 不含 Markdown、但较长或跨行的系统消息按块展示，保留换行。 */
export function isSystemBlock(content: string): boolean {
  return content.length > 160 || content.includes("\n");
}

/**
 * 消息卡片：最终智能体消息走 Markdown；长消息默认折叠。
 *
 * 折叠只限制可视高度，不截断 DOM，因此展开/复制都保留完整正文。
 */

export interface MessageRowProps {
  message: Message;
  name: string;
  isContinuation: boolean;
  isModerator: boolean;
  moderatorId: number | null;
  agentNameById: ReadonlyMap<number, string>;
  quoted: Message | undefined;
  quotedName: string | null;
  replyToId: number | null;
  mentionNames: readonly string[];
  durationMs: number | null;
  /** 该消息对应的运行 id；刷新后无法恢复，因此可能为 null。 */
  runId: number | null;
  onInspectRun: (runId: number) => void;
  onReply: (message: Message) => void;
  /** 智能体消息一键开边聊；用户与系统消息不显示入口。 */
  onSideChat: (message: Message) => void;
  onCopy: (message: Message) => void;
  onCopyLink: (message: Message) => void;
  onToggleReaction: (messageId: number, emoji: string) => void;
  onJumpToMessage: (messageId: number) => void;
  copied: boolean;
  copiedLink: boolean;
  reactionBusy: boolean;
  flash: boolean;
  onLayoutChange: () => void;
  /** 是否展示回复入口；直聊关闭。默认 true。 */
  canReply?: boolean;
  /** 是否展示表情入口与反应列表；直聊关闭。默认 true。 */
  canReact?: boolean;
  /** 是否展示边聊入口；直聊关闭。默认 true。 */
  canSideChat?: boolean;
  /** 非 interactive 消息也展示复制/链接与菜单（直聊需要）。默认 false。 */
  alwaysShowActions?: boolean;
  /** 直聊行：补充 is-user/is-agent 通用对齐类。默认 false，房间不加。 */
  direct?: boolean;
  /** 复制失败反馈；直聊沿用旧文案，房间不传。 */
  copyFailed?: boolean;
  copyLinkFailed?: boolean;
  /** 作为话题根时的回复数；0 或缺省不显示计数入口。 */
  threadReplyCount?: number;
  /** 打开话题检查器；不传时不显示话题入口。 */
  onOpenThread?: (message: Message) => void;
  /** 单条软删；不传、非用户消息或结构化消息不显示删除入口。 */
  onDelete?: (message: Message) => void;
  /** 恢复软删消息；仅用户自己发送的消息显示入口。 */
  onRestore?: (message: Message) => void;
  /** 软删占位文案；话题根使用「根消息已删除」。 */
  deletedLabel?: string;
}

export const MessageRow = memo(function MessageRow({
  message,
  name,
  isContinuation,
  isModerator,
  moderatorId,
  agentNameById,
  quoted,
  quotedName,
  replyToId,
  mentionNames,
  durationMs,
  runId,
  onInspectRun,
  onReply,
  onSideChat,
  onCopy,
  onCopyLink,
  onToggleReaction,
  onJumpToMessage,
  copied,
  copiedLink,
  reactionBusy,
  flash,
  onLayoutChange,
  canReply = true,
  canReact = true,
  canSideChat = true,
  alwaysShowActions = false,
  direct = false,
  copyFailed = false,
  copyLinkFailed = false,
  threadReplyCount = 0,
  onOpenThread,
  onDelete,
  onRestore,
  deletedLabel = "消息已删除",
}: MessageRowProps) {
  const collapsible = shouldCollapse(message);
  // 长消息在流式阶段还不满足折叠条件；终态后由 collapsible 接管默认折叠。
  const [expanded, setExpanded] = useState(false);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [pickerBelow, setPickerBelow] = useState(false);
  const messageMenu = useContextMenu();
  const markdownShellRef = useRef<HTMLDivElement | null>(null);
  const pickerRef = useRef<HTMLDivElement | null>(null);

  /** 顶部空间不足时向下展开，避免浮层被消息滚动容器裁剪。 */
  const togglePicker = () => {
    if (pickerOpen) {
      setPickerOpen(false);
      return;
    }
    const anchor = pickerRef.current?.getBoundingClientRect();
    const list = pickerRef.current
      ?.closest(".message-list")
      ?.getBoundingClientRect();
    const spaceAbove =
      anchor && list ? anchor.top - list.top : Number.POSITIVE_INFINITY;
    setPickerBelow(spaceAbove < 64);
    setPickerOpen(true);
  };

  // 点击外部或按 Esc 关闭表情选择器，避免浮层残留到下次悬停。
  useEffect(() => {
    if (!pickerOpen) {
      return;
    }
    const onPointerDown = (event: PointerEvent) => {
      if (!pickerRef.current?.contains(event.target as Node)) {
        setPickerOpen(false);
      }
    };
    const onKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape") {
        setPickerOpen(false);
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [pickerOpen]);

  // 展开/收起在 DOM 更新后校正底部，避免读到旧高度。
  useEffect(() => {
    onLayoutChange();
  }, [expanded, onLayoutChange]);

  // 懒加载的 Markdown、字体或折叠状态都会改变卡片高度；尺寸变化后重新对齐底部。
  useEffect(() => {
    const shell = markdownShellRef.current;
    if (shell === null) {
      return;
    }
    const observer = new ResizeObserver(() => onLayoutChange());
    observer.observe(shell);
    return () => observer.disconnect();
  }, [onLayoutChange, message.status]);
  const streaming = message.status === "streaming";
  const discussionKind = discussionMessageKind(message, moderatorId);
  const stance = message.discussion?.stance ?? null;
  const stanceLabel = discussionStanceLabel(stance);
  const stopVote = message.discussion?.stopVote ?? null;
  const stopVoteLabel = discussionStopVoteLabel(stopVote);
  const collaborationRole = message.collaboration?.role ?? null;
  const collaborationRoleText =
    collaborationRole === null ? null : collaborationRoleLabel(collaborationRole);
  const interactive = isInteractiveMessage(message);
  const actionsVisible = interactive || alwaysShowActions;
  const deleted = message.deletedAt != null;
  const canThread =
    onOpenThread !== undefined &&
    !direct &&
    message.threadRootId == null &&
    message.id >= 0 &&
    (!deleted || threadReplyCount > 0);
  const canDelete =
    onDelete !== undefined &&
    message.senderType === "user" &&
    message.taskId == null &&
    message.discussion == null &&
    message.collaboration == null &&
    message.status === "final" &&
    !deleted;
  const messageMenuItems = actionsVisible
    ? buildMessageMenuItems(
        {
          canReply: canReply && interactive,
          canReact: canReact && interactive,
          canThread,
          canDelete,
          sideChatLabel:
            canSideChat && interactive && message.senderType === "agent"
              ? name
              : null,
          runId,
        },
        {
          onReply: () => onReply(message),
          onSideChat: () => onSideChat(message),
          onCopy: () => onCopy(message),
          onCopyLink: () => onCopyLink(message),
          onToggleReaction: (emoji) => onToggleReaction(message.id, emoji),
          onOpenThread: () => {
            onOpenThread?.(message);
          },
          onDelete: () => {
            onDelete?.(message);
          },
          onInspectRun: () => {
            if (runId !== null) {
              onInspectRun(runId);
            }
          },
        },
      )
    : [];
  const filteredMenuItems = messageMenuItems.filter(
    (item) => !(message.id < 0 && item.id === "copy-link"),
  );
  const reactions = message.reactions ?? [];
  const mentionSegments =
    message.senderType === "user" && message.kind === "reply"
      ? splitMentions(message.content, mentionNames)
      : null;

  const displayText = streaming
    ? message.content
    : formatDiscussionConclusion(
        formatModeratorTranscript(
          message.content,
          (agentId) => agentNameById.get(agentId),
          isModerator,
        ),
        discussionKind,
      );
  const headings = collapsible ? extractHeadings(displayText) : [];
  const collapsed = collapsible && !expanded;
  const systemRichText =
    message.senderType === "system" && isSystemMarkdown(message.content);
  const systemBlock =
    message.senderType === "system" &&
    !systemRichText &&
    isSystemBlock(message.content);

  return (
    <article
      id={`message-${message.id}`}
      aria-haspopup={actionsVisible ? "menu" : undefined}
      className={`msg msg-${message.senderType} msg-${message.status}${
        direct ? (message.senderType === "user" ? " is-user" : " is-agent") : ""
      }${moderatorMessageClass(
        message.senderType,
        isModerator,
      )}${
        message.kind === "progress" ? " is-progress" : ""
      }${
        isContinuation ? " is-continuation" : ""
      }${discussionKind === "judge" ? " is-judge" : ""}${
        collaborationRole === "summary" ? " is-collaboration-summary" : ""
      }${flash ? " is-flash" : ""}${
        systemRichText || systemBlock ? " is-system-block" : ""
      }`}
      onContextMenu={(event) => {
        if (messageMenuItems.length > 0) {
          messageMenu.openAt(event);
        }
      }}
    >
      {message.senderType === "user" &&
        (isContinuation ? (
          <span className="avatar avatar-sm avatar-spacer" aria-hidden="true" />
        ) : (
          <span className="avatar avatar-sm avatar-user" aria-hidden="true">
            我
          </span>
        ))}
      {message.senderType === "agent" &&
        (isContinuation ? (
          <span className="avatar avatar-sm avatar-spacer" aria-hidden="true" />
        ) : (
          <AgentAvatar
            id={message.senderAgentId ?? 0}
            name={name}
            size="sm"
          />
        ))}

      <div className="msg-body">
        <header className="msg-head">
          {!isContinuation && <strong>{name}</strong>}
          {message.senderType === "agent" && isModerator && (
            <span className="badge badge-moderator">主持人</span>
          )}
          {discussionKind === "turn" && message.discussion && (
            <>
              <span className="discussion-round">
                第 {message.discussion.round} 轮
              </span>
              {stanceLabel !== null && (
                <span className={`stance-pill stance-${stance}`}>
                  {stanceLabel}
                </span>
              )}
              {stopVoteLabel !== null && (
                <span className={`stance-pill vote-${stopVote}`}>
                  {stopVoteLabel}
                </span>
              )}
            </>
          )}
          {discussionKind === "judge" && (
            <span className="badge badge-discussion">主持人裁决</span>
          )}
          {discussionKind === "system" && (
            <span className="badge badge-discussion">讨论</span>
          )}
          {collaborationRole === "summary" && (
            <span className="badge badge-collaboration-summary">
              {collaborationRoleText}
            </span>
          )}
          {collaborationRole === "system" && (
            <span className="badge badge-collaboration">
              {collaborationRoleText}
            </span>
          )}
          {message.kind === "progress" && (
            <span className="badge badge-progress">阶段总结</span>
          )}
          {streaming && (
            <span className="msg-generating">
              <span className="pulse-dot" aria-hidden="true" />
              {message.id < 0 ? "发送中…" : "生成中"}
            </span>
          )}
          {message.status === "failed" && (
            <span className="status-pill blocked">失败</span>
          )}
          {durationMs !== null && (
            <span className="msg-duration">耗时 {formatElapsed(durationMs)}</span>
          )}
          {runId !== null && (
            <button
              type="button"
              className="msg-inspect"
              onClick={() => onInspectRun(runId)}
            >
              执行详情
            </button>
          )}
          <time
            className="msg-time"
            dateTime={new Date(message.createdAt).toISOString()}
          >
            {formatMessageTime(message.createdAt)}
          </time>
          {actionsVisible && (
              <div
                className={
                  pickerOpen
                    ? "msg-actions is-open"
                    : "msg-actions"
                }
                role="group"
                aria-label="消息操作"
              >
              {canReply && (
                <button
                  type="button"
                  className="msg-action"
                  onClick={() => onReply(message)}
                >
                  回复
                </button>
              )}
              {canThread && (
                <button
                  type="button"
                  className="msg-action"
                  onClick={() => onOpenThread?.(message)}
                >
                  话题
                </button>
              )}
              {canSideChat && message.senderType === "agent" && (
                <button
                  type="button"
                  className="msg-action"
                  aria-label={`与 ${name} 边聊`}
                  title={`与 ${name} 边聊`}
                  onClick={() => onSideChat(message)}
                >
                  边聊
                </button>
              )}
              <button
                type="button"
                className="msg-action"
                onClick={() => onCopy(message)}
              >
                {copied ? "已复制" : copyFailed ? "复制失败" : "复制"}
              </button>
              {message.id >= 0 && (
                <button
                  type="button"
                  className="msg-action"
                  onClick={() => onCopyLink(message)}
                >
                  {copiedLink
                    ? "已复制链接"
                    : copyLinkFailed
                      ? "链接失败"
                      : "链接"}
                </button>
              )}
              {canReact && (
              <div className="msg-action-picker" ref={pickerRef}>
                <button
                  type="button"
                  className="msg-action"
                  aria-expanded={pickerOpen}
                  aria-label="添加表情反应"
                  onClick={togglePicker}
                >
                  表情
                </button>
                {pickerOpen && (
                  <div
                    className={
                      pickerBelow
                        ? "reaction-picker is-below"
                        : "reaction-picker"
                    }
                    role="group"
                    aria-label="表情反应"
                  >
                    {REACTION_EMOJIS.map((emoji) => (
                      <button
                        key={emoji}
                        type="button"
                        className="reaction-picker-item"
                        aria-label={`添加 ${emoji} 反应`}
                        disabled={reactionBusy}
                        onClick={() => {
                          onToggleReaction(message.id, emoji);
                          setPickerOpen(false);
                        }}
                      >
                        {emoji}
                      </button>
                    ))}
                  </div>
                )}
              </div>
              )}
            </div>
          )}
        </header>
        {canThread && threadReplyCount > 0 && (
          <button
            type="button"
            className="msg-thread-link"
            onClick={() => onOpenThread?.(message)}
          >
            话题 · {threadReplyCount}
          </button>
        )}
        {replyToId !== null &&
          (quoted !== undefined ? (
            <button
              type="button"
              className="msg-quote msg-quote-button"
              onClick={() => onJumpToMessage(quoted.id)}
              title="跳转到被回复的消息"
            >
              回复 {quotedName ?? senderNameOf(quoted)}：
              {summarizeQuote(quoted.content)}
            </button>
          ) : (
            <p className="msg-quote">原消息已清理</p>
          ))}
        {deleted ? (
          <p className="msg-deleted">
            {deletedLabel}
            {onRestore !== undefined && message.senderType === "user" && (
              <button
                type="button"
                className="msg-restore"
                onClick={() => onRestore(message)}
              >
                恢复消息
              </button>
            )}
          </p>
        ) : message.kind === "reply" &&
          message.senderType === "agent" &&
          message.status === "final" ? (
          <div className="msg-markdown-shell" ref={markdownShellRef}>
            <div
              className={
                collapsed
                  ? "msg-content msg-markdown is-collapsed"
                  : "msg-content msg-markdown"
              }
            >
              <Suspense
                fallback={
                  <p className="msg-markdown-fallback">正在渲染消息…</p>
                }
              >
                <MarkdownContent
                  text={displayText}
                  onRendered={onLayoutChange}
                />
              </Suspense>
            </div>
            {collapsible && (
              <div className="msg-collapse-footer">
                {collapsed && headings.length > 0 && (
                  <ul className="msg-collapse-outline">
                    {headings.map((heading, headingIndex) => (
                      <li key={`${heading}-${headingIndex}`}>{heading}</li>
                    ))}
                  </ul>
                )}
                <button
                  type="button"
                  className="msg-collapse-toggle"
                  aria-expanded={expanded}
                  onClick={() => {
                    setExpanded((value) => !value);
                  }}
                >
                  {collapsed
                    ? `展开全文（共 ${message.content.length} 字）`
                    : "收起"}
                </button>
              </div>
            )}
          </div>
        ) : systemRichText ? (
          <div className="msg-content msg-markdown">
            <Suspense
              fallback={<p className="msg-markdown-fallback">正在渲染消息…</p>}
            >
              <MarkdownContent
                text={displayText}
                onRendered={onLayoutChange}
              />
            </Suspense>
          </div>
        ) : (
          <p className={message.kind === "progress" ? "msg-content msg-progress-text" : "msg-content"}>
            {message.content === "" && streaming ? (
              "正在思考…"
            ) : mentionSegments !== null ? (
              mentionSegments.map((segment, index) =>
                segment.mention ? (
                  <mark className="mention" key={`${segment.text}-${index}`}>
                    {segment.text}
                  </mark>
                ) : (
                  <span key={`${segment.text}-${index}`}>{segment.text}</span>
                ),
              )
            ) : (
              displayText
            )}
          </p>
        )}
        <MessageAttachments attachments={message.attachments ?? []} />
        {message.kind === "reply" &&
          message.senderType === "agent" &&
          message.status === "final" &&
          runId !== null && (
            <RunOutputFiles roomId={message.roomId} runId={runId} />
          )}
        {canReact && interactive && reactions.length > 0 && (
          <div className="msg-reactions" aria-label="表情反应">
            {reactions.map((reaction) => (
              <button
                key={reaction.emoji}
                type="button"
                className={
                  reaction.reactedByMe
                    ? "msg-reaction is-active"
                    : "msg-reaction"
                }
                aria-pressed={reaction.reactedByMe}
                disabled={reactionBusy}
                onClick={() => onToggleReaction(message.id, reaction.emoji)}
              >
                <span className="msg-reaction-emoji">{reaction.emoji}</span>
                <span className="msg-reaction-count">{reaction.count}</span>
              </button>
            ))}
          </div>
        )}
      </div>
      {messageMenu.open && (
        <ContextMenu
          open
          position={messageMenu.position}
          items={filteredMenuItems}
          onClose={messageMenu.close}
          ariaLabel="消息操作"
        />
      )}
    </article>
  );
});

function senderNameOf(message: Message): string {
  if (message.senderType === "user") {
    return "我";
  }
  if (message.senderType === "system") {
    return "系统";
  }
  return "智能体";
}
