import { useCallback, useEffect, useState, type FormEvent } from "react";
import { useParams } from "react-router-dom";
import {
  api,
  errorMessage,
  type AgentProfile,
} from "../api/client";
import { PageHeader } from "../components/layout/PageHeader";

/** 与后端一致，按 Unicode 字符计数，而不是 UTF-16 码元。 */
export function charCount(value: string): number {
  return Array.from(value).length;
}

const DEFAULT_LIMIT = 8_000;

export default function AgentProfilePage() {
  const { id } = useParams<{ id: string }>();
  const agentId = Number(id);

  const [profile, setProfile] = useState<AgentProfile | null>(null);
  const [rules, setRules] = useState("");
  const [memory, setMemory] = useState("");
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [savedAt, setSavedAt] = useState<number | null>(null);

  const load = useCallback(async () => {
    if (!Number.isSafeInteger(agentId) || agentId <= 0) {
      setLoading(false);
      setLoadError("智能体 id 不合法");
      return;
    }
    setLoading(true);
    setLoadError(null);
    try {
      const next = await api.agents.profile.get(agentId);
      setProfile(next);
      setRules(next.rules.content);
      setMemory(next.memory.content);
    } catch (cause) {
      setLoadError(errorMessage(cause));
    } finally {
      setLoading(false);
    }
  }, [agentId]);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    if (savedAt === null) {
      return;
    }
    const timer = window.setTimeout(() => setSavedAt(null), 2_500);
    return () => window.clearTimeout(timer);
  }, [savedAt]);

  const rulesLimit = profile?.rules.limit ?? DEFAULT_LIMIT;
  const memoryLimit = profile?.memory.limit ?? DEFAULT_LIMIT;
  const rulesChars = charCount(rules);
  const memoryChars = charCount(memory);
  const rulesOver = rulesChars > rulesLimit;
  const memoryOver = memoryChars > memoryLimit;
  const rulesChanged = profile !== null && rules !== profile.rules.content;
  const memoryChanged = profile !== null && memory !== profile.memory.content;
  const dirty = rulesChanged || memoryChanged;
  const canSave = profile !== null && dirty && !saving && !rulesOver && !memoryOver;

  const updateRules = (value: string) => {
    setRules(value);
    setSavedAt(null);
    setSaveError(null);
  };

  const updateMemory = (value: string) => {
    setMemory(value);
    setSavedAt(null);
    setSaveError(null);
  };

  const save = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!canSave) {
      return;
    }
    setSaving(true);
    setSaveError(null);
    try {
      const updated = await api.agents.profile.update(agentId, {
        ...(rulesChanged ? { rules } : {}),
        ...(memoryChanged ? { memory } : {}),
      });
      setProfile(updated);
      setRules(updated.rules.content);
      setMemory(updated.memory.content);
      setSavedAt(Date.now());
    } catch (cause) {
      setSaveError(errorMessage(cause));
    } finally {
      setSaving(false);
    }
  };

  const empty =
    profile !== null &&
    profile.rules.chars === 0 &&
    profile.memory.chars === 0 &&
    !dirty;

  return (
    <section className="page">
      <PageHeader
        title="工作方法"
        subtitle={
          profile !== null
            ? `${profile.agentName} 的工作方法与长期记忆；保存后下一次运行生效。`
            : "编辑智能体每次运行前注入的规则与记忆。"
        }
        backTo="/agents"
        backLabel="返回智能体"
      />

      {loading ? (
        <div className="card" role="status">
          <span className="muted">正在加载工作方法…</span>
        </div>
      ) : loadError !== null ? (
        <div className="banner error" role="alert">
          <span>{loadError}</span>
          <button
            className="btn btn-secondary btn-sm"
            type="button"
            onClick={() => void load()}
          >
            重试
          </button>
        </div>
      ) : profile !== null ? (
        <form className="agent-profile-form" onSubmit={(event) => void save(event)}>
          {saveError !== null && (
            <div className="banner error" role="alert">
              {saveError}
            </div>
          )}
          {savedAt !== null && (
            <div className="banner success" role="status">
              已保存，下一次运行生效。
            </div>
          )}
          {empty && (
            <div className="banner">
              还没有工作方法与长期记忆。写下这个智能体每次运行前应该记住的规则；保存后下一次运行生效。
            </div>
          )}

          <p className="agent-profile-path muted small">保存目录：{profile.homeDir}</p>

          <div className="field">
            <label className="field-label" htmlFor="agent-profile-rules">
              工作方法（AGENTS.md）
            </label>
            <textarea
              id="agent-profile-rules"
              className="agent-profile-textarea"
              value={rules}
              onChange={(event) => updateRules(event.target.value)}
              placeholder="例如：回答前先阅读仓库规范。"
              aria-describedby="agent-profile-rules-hint"
              disabled={saving}
            />
            <span
              id="agent-profile-rules-hint"
              className={rulesOver ? "field-error" : "field-hint"}
            >
              {`${rulesChars} / ${rulesLimit} 字符`}
              {rulesOver ? (
                <span>，已超过上限，保存会被拒绝。</span>
              ) : null}
            </span>
          </div>

          <div className="field">
            <label className="field-label" htmlFor="agent-profile-memory">
              长期记忆（MEMORY.md）
            </label>
            <textarea
              id="agent-profile-memory"
              className="agent-profile-textarea"
              value={memory}
              onChange={(event) => updateMemory(event.target.value)}
              placeholder="例如：用户偏好中文回答，避免长篇。"
              aria-describedby="agent-profile-memory-hint"
              disabled={saving}
            />
            <span
              id="agent-profile-memory-hint"
              className={memoryOver ? "field-error" : "field-hint"}
            >
              {`${memoryChars} / ${memoryLimit} 字符`}
              {memoryOver ? (
                <span>，已超过上限，保存会被拒绝。</span>
              ) : null}
            </span>
          </div>

          <div className="agent-profile-actions">
            <button className="btn btn-primary" type="submit" disabled={!canSave}>
              {saving ? "保存中…" : "保存"}
            </button>
            {!dirty && !saving && (
              <span className="muted small">没有未保存的修改。</span>
            )}
          </div>
        </form>
      ) : null}
    </section>
  );
}
