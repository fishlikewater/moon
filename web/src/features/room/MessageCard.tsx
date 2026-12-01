import { lazy, memo, Suspense, useEffect, useRef, useState } from "react";
import type { Message } from "@moon/shared";
import { AgentAvatar } from "../../components/AgentAvatar";
import { ContextMenu, useContextMenu } from "../../components/ContextMenu";
import {
  buildMessageLink,
  buildMessageMenuItems,
} from "../../components/messageContextMenu";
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
import { MessageAttachments } from "../chat";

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
 * 消息卡片：最终智能体消息走 Markdown；长消息默认折叠。
 *
 * 折叠只限制可视高度，不截断 DOM，因此展开/复制都保留完整正文。
 */

interface MessageCardProps {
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
}

export const MessageCard = memo(function MessageCard({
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
}: MessageCardProps) {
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
  const messageMenuItems = interactive
    ? buildMessageMenuItems(
        {
          canReply: true,
          canReact: true,
          runId,
          sideChatLabel: message.senderType === "agent" ? name : null,
        },
        {
          onReply: () => onReply(message),
          onSideChat: () => onSideChat(message),
          onCopy: () => onCopy(message),
          onCopyLink: () => onCopyLink(message),
          onToggleReaction: (emoji) => onToggleReaction(message.id, emoji),
          onInspectRun: () => {
            if (runId !== null) {
              onInspectRun(runId);
            }
          },
        },
      )
    : [];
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

  return (
    <article
      id={`message-${message.id}`}
      aria-haspopup={interactive ? "menu" : undefined}
      className={`msg msg-${message.senderType} msg-${message.status}${moderatorMessageClass(
        message.senderType,
        isModerator,
      )}${
        message.kind === "progress" ? " is-progress" : ""
      }${
        isContinuation ? " is-continuation" : ""
      }${discussionKind === "judge" ? " is-judge" : ""}${
        collaborationRole === "summary" ? " is-collaboration-summary" : ""
      }${flash ? " is-flash" : ""}`}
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
              生成中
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
          {interactive && (
              <div
                className={
                  pickerOpen
                    ? "msg-actions is-open"
                    : "msg-actions"
                }
                role="group"
                aria-label="消息操作"
              >
              <button
                type="button"
                className="msg-action"
                onClick={() => onReply(message)}
              >
                回复
              </button>
              {message.senderType === "agent" && (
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
                {copied ? "已复制" : "复制"}
              </button>
              <button
                type="button"
                className="msg-action"
                onClick={() => onCopyLink(message)}
              >
                {copiedLink ? "已复制链接" : "链接"}
              </button>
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
            </div>
          )}
        </header>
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
        {message.kind === "reply" &&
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
        {interactive && reactions.length > 0 && (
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
          items={messageMenuItems}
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
