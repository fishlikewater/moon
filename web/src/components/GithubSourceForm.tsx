import { useState } from "react";
import type { Source, SourceMode } from "@moon/shared";
import { errorMessage, type SourceUpsertInput } from "../api/client";

export interface GithubSourceFormProps {
  initial?: Source | null;
  /** 只读设备隐藏提交按钮。 */
  readOnly?: boolean;
  onSubmit: (input: SourceUpsertInput) => Promise<void> | void;
  onCancel: () => void;
}

const MODE_OPTIONS: { value: SourceMode; label: string; hint: string }[] = [
  { value: "off", label: "关闭", hint: "只记录配置，不轮询。" },
  { value: "observe", label: "观察", hint: "命中规则的触发进入收件箱作为候选。" },
  { value: "auto", label: "自动", hint: "命中规则直接建任务并启动编排。" },
];

/** 表单校验：返回中文错误；通过返回 null。 */
export function validateSourceInput(input: SourceUpsertInput): string | null {
  if ((input.name ?? "").trim() === "") {
    return "名称不能为空";
  }
  const repo = (input.repo ?? "").trim();
  const parts = repo.split("/");
  if (parts.length !== 2 || parts.some((part) => part.trim() === "")) {
    return "仓库必须是 owner/name 格式";
  }
  if (/\s/.test(repo)) {
    return "仓库不能包含空白字符";
  }
  const pollSecs = input.pollSecs ?? 0;
  if (!Number.isInteger(pollSecs) || pollSecs < 60) {
    return "轮询间隔必须是不小于 60 秒的整数";
  }
  return null;
}

export function GithubSourceForm({
  initial = null,
  readOnly = false,
  onSubmit,
  onCancel,
}: GithubSourceFormProps) {
  const editing = initial !== null;
  const [name, setName] = useState(initial?.name ?? "");
  const [repo, setRepo] = useState(initial?.config.repo ?? "");
  const [token, setToken] = useState("");
  const [pollSecs, setPollSecs] = useState(
    String(initial?.config.pollSecs ?? 300),
  );
  const [mode, setMode] = useState<SourceMode>(initial?.mode ?? "observe");
  const [allowlist, setAllowlist] = useState(
    (initial?.config.allowlist ?? []).join(", "),
  );
  const [rulesText, setRulesText] = useState(initial?.rulesText ?? "");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const allowlistItems = allowlist
    .split(",")
    .map((item) => item.trim())
    .filter((item) => item !== "");

  const submit = async () => {
    if (readOnly || submitting) {
      return;
    }
    const input: SourceUpsertInput = {
      name: name.trim(),
      repo: repo.trim(),
      pollSecs: Number(pollSecs),
      mode,
      allowlist: allowlistItems,
      rulesText,
    };
    if (token.trim() !== "") {
      input.token = token.trim();
    }
    if (!editing && token.trim() === "") {
      setError("新建来源必须填写令牌");
      return;
    }
    const validation = validateSourceInput(input);
    if (validation !== null) {
      setError(validation);
      return;
    }
    setSubmitting(true);
    setError(null);
    try {
      await onSubmit(input);
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <form
      className="source-form"
      aria-label={editing ? "编辑 GitHub 来源" : "新建 GitHub 来源"}
      onSubmit={(event) => {
        event.preventDefault();
        void submit();
      }}
    >
      {error !== null && (
        <p className="banner error" role="alert">
          {error}
        </p>
      )}
      <div className="source-form-grid">
        <label className="field">
          <span className="field-label">名称</span>
          <input
            aria-label="来源名称"
            value={name}
            onChange={(event) => setName(event.target.value)}
            placeholder="例如：主仓库"
            disabled={readOnly || submitting}
          />
        </label>
        <label className="field">
          <span className="field-label">仓库</span>
          <input
            aria-label="仓库"
            value={repo}
            onChange={(event) => setRepo(event.target.value)}
            placeholder="owner/name"
            disabled={readOnly || submitting}
          />
        </label>
        <label className="field">
          <span className="field-label">令牌</span>
          <input
            aria-label="令牌"
            type="password"
            value={token}
            onChange={(event) => setToken(event.target.value)}
            placeholder={editing ? "留空保持现有令牌" : "GitHub token"}
            autoComplete="off"
            disabled={readOnly || submitting}
          />
        </label>
        <label className="field">
          <span className="field-label">轮询间隔（秒）</span>
          <input
            aria-label="轮询间隔"
            type="number"
            min={60}
            step={1}
            value={pollSecs}
            onChange={(event) => setPollSecs(event.target.value)}
            disabled={readOnly || submitting}
          />
          <span className="field-hint">不小于 60 秒；按来源自行节流。</span>
        </label>
      </div>
      <fieldset className="reply-mode-field">
        <legend>模式</legend>
        {MODE_OPTIONS.map((option) => (
          <label key={option.value} className="reply-mode-option">
            <input
              type="radio"
              name="sourceMode"
              value={option.value}
              checked={mode === option.value}
              onChange={() => setMode(option.value)}
              disabled={readOnly || submitting}
            />
            <span>
              <span className="reply-mode-label">{option.label}</span>
              <span className="field-hint">{option.hint}</span>
            </span>
          </label>
        ))}
      </fieldset>
      <label className="field">
        <span className="field-label">白名单</span>
        <input
          aria-label="白名单"
          value={allowlist}
          onChange={(event) => setAllowlist(event.target.value)}
          placeholder="逗号分隔的 GitHub 登录名；* 表示全部"
          disabled={readOnly || submitting}
        />
        <span className="field-hint">
          留空表示拒绝全部；`*` 表示允许全部。
        </span>
      </label>
      <label className="field">
        <span className="field-label">关键词规则</span>
        <textarea
          aria-label="关键词规则"
          rows={4}
          value={rulesText}
          onChange={(event) => setRulesText(event.target.value)}
          placeholder="每行一个关键词；标题或正文任一命中才进入候选/建任务。留空表示不限制。"
          disabled={readOnly || submitting}
        />
      </label>
      {!readOnly && (
        <div className="source-form-actions">
          <button
            type="submit"
            className="btn btn-primary btn-sm"
            disabled={submitting}
          >
            {submitting ? "保存中…" : editing ? "保存来源" : "创建来源"}
          </button>
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            onClick={onCancel}
            disabled={submitting}
          >
            取消
          </button>
        </div>
      )}
    </form>
  );
}
