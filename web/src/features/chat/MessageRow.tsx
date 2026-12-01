import {
  lazy,
  memo,
  Suspense,
  useEffect,
  useState,
} from "react";
import type { Agent, Message } from "@moon/shared";
import { AgentAvatar } from "../../components/AgentAvatar";
import { ContextMenu, useContextMenu } from "../../components/ContextMenu";
import {
  buildMessageLink,
  buildMessageMenuItems,
} from "../../components/messageContextMenu";
import { MessageAttachments } from "./attachments";

// Markdown 依赖体积较大；与房间页一致按需加载。
const MarkdownContent = lazy(() => import("../../components/MarkdownContent"));

function formatTime(ms: number): string {
  return new Date(ms).toLocaleTimeString("zh-CN", {
    hour: "2-digit",
    minute: "2-digit",
  });
}

export interface MessageRowProps {
  message: Message;
  agent: Agent;
  runId: number | null;
  isContinuation: boolean;
  onInspectRun: (runId: number) => void;
  onLayoutChange: () => void;
}

/**
 * 直聊消息行。
 *
 * 保留房间消息的视觉类名与 ARIA，但不渲染讨论/委派/反应等房间元素；
 * 用户与智能体分别用 `is-user` / `is-agent` 控制对齐与气泡。
 */
export const MessageRow = memo(function MessageRow({
  message,
  agent,
  runId,
  isContinuation,
  onInspectRun,
  onLayoutChange,
}: MessageRowProps) {
  const isUser = message.senderType === "user";
  const isProgress = message.kind === "progress";
  const isOptimistic = message.id < 0;
  const [copyFeedback, setCopyFeedback] = useState<{
    kind: "text" | "link";
    status: "done" | "failed";
  } | null>(null);
  const messageMenu = useContextMenu();

  useEffect(() => {
    if (copyFeedback === null) {
      return;
    }
    const timer = window.setTimeout(() => setCopyFeedback(null), 1500);
    return () => window.clearTimeout(timer);
  }, [copyFeedback]);

  const copyText = async (): Promise<void> => {
    try {
      await navigator.clipboard.writeText(message.content);
      setCopyFeedback({ kind: "text", status: "done" });
    } catch {
      setCopyFeedback({ kind: "text", status: "failed" });
    }
  };

  const copyLink = async (): Promise<void> => {
    try {
      await navigator.clipboard.writeText(
        buildMessageLink(
          window.location.origin,
          window.location.pathname,
          message.id,
        ),
      );
      setCopyFeedback({ kind: "link", status: "done" });
    } catch {
      setCopyFeedback({ kind: "link", status: "failed" });
    }
  };

  const actionLabel = (
    kind: "text" | "link",
    idle: string,
    done: string,
    failed: string,
  ): string => {
    if (copyFeedback?.kind !== kind) {
      return idle;
    }
    return copyFeedback.status === "done" ? done : failed;
  };

  const messageMenuItems = buildMessageMenuItems(
    { canReply: false, canReact: false, runId },
    {
      onReply: () => {},
      onCopy: () => void copyText(),
      onCopyLink: () => void copyLink(),
      onToggleReaction: () => {},
      onInspectRun: () => {
        if (runId !== null) {
          onInspectRun(runId);
        }
      },
    },
  ).filter((item) => !(isOptimistic && item.id === "copy-link"));

  return (
    <article
      id={`message-${message.id}`}
      aria-haspopup="menu"
      className={`msg msg-${message.senderType} msg-${message.status} ${
        isUser ? "is-user" : "is-agent"
      }${isProgress ? " is-progress" : ""}${
        isContinuation ? " is-continuation" : ""
      }`}
      onContextMenu={(event) => {
        messageMenu.openAt(event);
      }}
    >
      {isUser ? (
        <span className="avatar avatar-sm avatar-user" aria-hidden="true">
          我
        </span>
      ) : (
        <AgentAvatar
          id={message.senderAgentId ?? agent.id}
          name={agent.name}
          size="sm"
        />
      )}

      <div className="msg-body">
        <header className="msg-head">
          <strong>{isUser ? "我" : agent.name}</strong>
          <time>{formatTime(message.createdAt)}</time>
          {message.status === "streaming" && (
            <span className="direct-streaming">
              {isOptimistic ? "发送中…" : "生成中…"}
            </span>
          )}
          {message.status === "failed" && (
            <span className="status-pill blocked">失败</span>
          )}
          <div className="msg-actions" role="group" aria-label="消息操作">
            <button
              type="button"
              className="msg-action"
              onClick={() => void copyText()}
            >
              {actionLabel("text", "复制", "已复制", "复制失败")}
            </button>
            {!isOptimistic && (
              <button
                type="button"
                className="msg-action"
                onClick={() => void copyLink()}
              >
                {actionLabel("link", "链接", "已复制链接", "链接失败")}
              </button>
            )}
          </div>
        </header>

        {isProgress ? (
          <p className="msg-text muted">{message.content}</p>
        ) : (
          <Suspense fallback={<p className="msg-text">{message.content}</p>}>
            <MarkdownContent text={message.content} onRendered={onLayoutChange} />
          </Suspense>
        )}

        <MessageAttachments attachments={message.attachments ?? []} />

        {runId !== null && (
          <div className="msg-run">
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              onClick={() => onInspectRun(runId)}
            >
              运行详情
            </button>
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
