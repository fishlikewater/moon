import { useEffect, useRef } from "react";
import { formatCompactNumber } from "../../capacityUnits";
import {
  builderRunStatusLabel,
  builderRunSummary,
  formatBuilderCount,
  formatBuilderDuration,
} from "../../components/builderRunView";
import {
  SUGGESTIONS,
  WELCOME_TEXT,
  type AgentBuilderController,
} from "../../hooks/useAgentBuilder";

/** 创建助手聊天区：欢迎与建议、对话与运行详情、pending 和输入框。 */
export function AgentBuilderChat({
  controller,
}: {
  controller: AgentBuilderController;
}) {
  const {
    conversation,
    draftInput,
    setDraftInput,
    pending,
    send,
    submit,
    handleComposerKeyDown,
  } = controller;

  const bottomRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    bottomRef.current?.scrollIntoView({ block: "end" });
  }, [conversation, pending]);

  return (
    <div className="chat-panel builder-chat">
      <div className="message-list builder-messages" aria-live="polite">
        <article className="msg msg-agent">
          <span className="avatar avatar-sm" aria-hidden="true">
            助
          </span>
          <div className="msg-body">
            <header className="msg-head">
              <strong>创建助手</strong>
              <span className="badge badge-builtin">默认智能体</span>
            </header>
            <p className="msg-content">{WELCOME_TEXT}</p>
            {conversation.length === 0 && (
              <div className="builder-suggestions">
                {SUGGESTIONS.map((suggestion) => (
                  <button
                    key={suggestion}
                    type="button"
                    className="mention-chip"
                    onClick={() => void send(suggestion)}
                    disabled={pending}
                  >
                    {suggestion}
                  </button>
                ))}
              </div>
            )}
          </div>
        </article>

        {conversation.map((message, index) => {
          const isUser = message.role === "user";
          return (
            <article
              key={`${message.role}-${index}`}
              className={`msg ${isUser ? "msg-user" : "msg-agent"}`}
            >
              <span
                className={`avatar avatar-sm${isUser ? " avatar-user" : ""}`}
                aria-hidden="true"
              >
                {isUser ? "我" : "助"}
              </span>
              <div className="msg-body">
                <header className="msg-head">
                  <strong>{isUser ? "我" : "创建助手"}</strong>
                </header>
                <p className="msg-content">{message.content}</p>
                {!isUser && message.run !== undefined && (
                  <details className="builder-run">
                    <summary>{builderRunSummary(message.run)}</summary>
                    <dl className="builder-run-grid">
                      <div>
                        <dt>状态</dt>
                        <dd>{builderRunStatusLabel(message.run.status)}</dd>
                      </div>
                      <div>
                        <dt>模型</dt>
                        <dd>{message.run.model ?? "harness 默认模型"}</dd>
                      </div>
                      <div>
                        <dt>耗时</dt>
                        <dd>
                          {formatBuilderDuration(message.run.durationMs) ??
                            "—"}
                        </dd>
                      </div>
                      {message.run.tokenCount !== null && Number.isFinite(message.run.tokenCount) && (
                        <div>
                          <dt>Token</dt>
                          <dd title={message.run.tokenCount.toLocaleString("en-US")}>
                            {formatCompactNumber(message.run.tokenCount)}
                          </dd>
                        </div>
                      )}
                      {formatBuilderCount(message.run.toolCallCount) !==
                        null && (
                        <div>
                          <dt>工具调用</dt>
                          <dd>
                            {formatBuilderCount(message.run.toolCallCount)}
                          </dd>
                        </div>
                      )}
                    </dl>
                  </details>
                )}
              </div>
            </article>
          );
        })}

        {pending && (
          <article className="msg msg-agent msg-streaming">
            <span className="avatar avatar-sm" aria-hidden="true">
              助
            </span>
            <div className="msg-body">
              <header className="msg-head">
                <strong>创建助手</strong>
                <span className="msg-generating">
                  <span className="pulse-dot" aria-hidden="true" />
                  正在整理草稿
                </span>
              </header>
              <p className="msg-content">正在阅读你的描述，稍等…</p>
            </div>
          </article>
        )}

        <div ref={bottomRef} />
      </div>

      <form className="composer" onSubmit={submit}>
        <textarea
          value={draftInput}
          onChange={(event) => setDraftInput(event.target.value)}
          onKeyDown={handleComposerKeyDown}
          placeholder="例如：帮我创建一个负责代码评审的智能体，风格严格，优先指出风险。"
          rows={3}
          disabled={pending}
        />
        <div className="composer-actions">
          <span className="composer-hint">
            Enter 发送，Shift + Enter 换行。创建前请在右侧确认草稿。
          </span>
          <button
            type="submit"
            className="btn btn-primary"
            disabled={pending || draftInput.trim() === ""}
          >
            {pending ? "整理中…" : "发送"}
          </button>
        </div>
      </form>
    </div>
  );
}
