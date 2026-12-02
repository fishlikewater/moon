import {
  useCallback,
  useEffect,
  useState,
  type ChangeEvent,
  type FormEvent,
} from "react";
import { useParams } from "react-router-dom";
import type { Agent, AgentRoutine, AgentRoutineStatus } from "@moon/shared";
import { api, errorMessage } from "../api/client";
import { PageHeader } from "../components/layout/PageHeader";

const STATUS_LABELS: Record<AgentRoutineStatus, string> = {
  triggered: "已触发",
  skipped_paused: "已跳过（暂停）",
  skipped_busy: "已跳过（占用）",
  failed: "失败",
};

/** 最近状态文案；null 表示任务从未触发。 */
export function routineStatusLabel(status: AgentRoutineStatus | null): string {
  return status === null ? "未运行" : STATUS_LABELS[status];
}

/** 本地时间展示；空值显示破折号。 */
export function formatRoutineTime(ms: number | null): string {
  return ms === null ? "—" : new Date(ms).toLocaleString();
}

interface RoutineFormState {
  name: string;
  cron: string;
  prompt: string;
  enabled: boolean;
}

const EMPTY_FORM: RoutineFormState = {
  name: "",
  cron: "0 9 * * *",
  prompt: "",
  enabled: true,
};

function formFor(routine: AgentRoutine): RoutineFormState {
  return {
    name: routine.name,
    cron: routine.cron,
    prompt: routine.prompt,
    enabled: routine.enabled,
  };
}

/** 例行任务管理页：列表、创建/编辑、启停与删除；调度事实全部来自服务端。 */
export default function AgentRoutinesPage() {
  const { id } = useParams<{ id: string }>();
  const agentId = Number(id);

  const [agent, setAgent] = useState<Agent | null>(null);
  const [routines, setRoutines] = useState<AgentRoutine[]>([]);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);

  const [formOpen, setFormOpen] = useState(false);
  const [editingId, setEditingId] = useState<number | null>(null);
  const [form, setForm] = useState<RoutineFormState>(EMPTY_FORM);
  const [formError, setFormError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [busyId, setBusyId] = useState<number | null>(null);

  const load = useCallback(async () => {
    if (!Number.isSafeInteger(agentId) || agentId <= 0) {
      setLoading(false);
      setLoadError("智能体 id 不合法");
      return;
    }
    setLoading(true);
    setLoadError(null);
    try {
      const [agents, list] = await Promise.all([
        api.agents.list(),
        api.agents.routines.list(agentId),
      ]);
      const found = agents.find((candidate) => candidate.id === agentId) ?? null;
      if (found === null) {
        setAgent(null);
        setRoutines([]);
        setLoadError("智能体不存在");
        return;
      }
      setAgent(found);
      setRoutines(list);
    } catch (cause) {
      setLoadError(errorMessage(cause));
    } finally {
      setLoading(false);
    }
  }, [agentId]);

  useEffect(() => {
    void load();
  }, [load]);

  const reloadRoutines = useCallback(async () => {
    try {
      setRoutines(await api.agents.routines.list(agentId));
      setActionError(null);
    } catch (cause) {
      setActionError(errorMessage(cause));
    }
  }, [agentId]);

  const startCreate = () => {
    setEditingId(null);
    setForm(EMPTY_FORM);
    setFormError(null);
    setFormOpen(true);
  };

  const startEdit = (routine: AgentRoutine) => {
    setEditingId(routine.id);
    setForm(formFor(routine));
    setFormError(null);
    setFormOpen(true);
  };

  const cancelForm = () => {
    setFormOpen(false);
    setEditingId(null);
    setFormError(null);
  };

  const changeField =
    (field: keyof RoutineFormState) =>
    (event: ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) => {
      const value =
        field === "enabled"
          ? (event.target as HTMLInputElement).checked
          : event.target.value;
      setForm((current) => ({ ...current, [field]: value }));
    };

  const save = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (saving) {
      return;
    }
    const name = form.name.trim();
    const cron = form.cron.trim();
    const prompt = form.prompt.trim();
    if (name === "" || cron === "" || prompt === "") {
      setFormError("名称、cron 与指令不能为空");
      return;
    }
    setSaving(true);
    setFormError(null);
    try {
      const input = { name, cron, prompt, enabled: form.enabled };
      if (editingId === null) {
        await api.agents.routines.create(agentId, input);
      } else {
        await api.agents.routines.update(agentId, editingId, input);
      }
      await reloadRoutines();
      cancelForm();
    } catch (cause) {
      setFormError(errorMessage(cause));
    } finally {
      setSaving(false);
    }
  };

  const toggle = async (routine: AgentRoutine) => {
    if (busyId !== null) {
      return;
    }
    setBusyId(routine.id);
    setActionError(null);
    try {
      await api.agents.routines.update(agentId, routine.id, {
        enabled: !routine.enabled,
      });
      await reloadRoutines();
    } catch (cause) {
      setActionError(errorMessage(cause));
    } finally {
      setBusyId(null);
    }
  };

  const remove = async (routine: AgentRoutine) => {
    if (busyId !== null) {
      return;
    }
    if (!window.confirm(`删除例行任务「${routine.name}」？`)) {
      return;
    }
    setBusyId(routine.id);
    setActionError(null);
    try {
      await api.agents.routines.remove(agentId, routine.id);
      await reloadRoutines();
    } catch (cause) {
      setActionError(errorMessage(cause));
    } finally {
      setBusyId(null);
    }
  };

  return (
    <section className="page">
      <PageHeader
        title="例行任务"
        subtitle="管理智能体的 cron 例行任务；到点后向直聊发送例行指令。"
        backTo="/agents"
        backLabel="返回智能体"
      />

      {loading ? (
        <div className="card" role="status">
          <span className="muted">正在加载例行任务…</span>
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
      ) : agent !== null ? (
        <div className="card agent-routines-panel">
          {actionError !== null && (
            <div className="banner error" role="alert">
              {actionError}
            </div>
          )}

          <div className="agent-routines-toolbar">
            <span className="muted">共 {routines.length} 个例行任务</span>
            <button
              className="btn btn-primary"
              type="button"
              onClick={startCreate}
              disabled={formOpen && editingId === null}
            >
              新建例行任务
            </button>
          </div>

          {formOpen && (
            <form
              className="agent-routines-form"
              aria-label={editingId === null ? "新建例行任务" : "编辑例行任务"}
              onSubmit={(event) => void save(event)}
            >
              {formError !== null && (
                <p className="banner error" role="alert">
                  {formError}
                </p>
              )}
              <div className="field">
                <label className="field-label" htmlFor="routine-name">
                  名称
                </label>
                <input
                  id="routine-name"
                  className="input"
                  value={form.name}
                  onChange={changeField("name")}
                  disabled={saving}
                  maxLength={80}
                />
              </div>
              <div className="field">
                <label className="field-label" htmlFor="routine-cron">
                  cron 表达式
                </label>
                <input
                  id="routine-cron"
                  className="input"
                  value={form.cron}
                  onChange={changeField("cron")}
                  disabled={saving}
                  placeholder="0 9 * * 1-5"
                />
                <span className="field-hint">
                  5 段：分 时 日 月 周；例如 0 9 * * 1-5 表示工作日 9 点。
                </span>
              </div>
              <div className="field">
                <label className="field-label" htmlFor="routine-prompt">
                  指令
                </label>
                <textarea
                  id="routine-prompt"
                  className="input"
                  rows={3}
                  value={form.prompt}
                  onChange={changeField("prompt")}
                  disabled={saving}
                  maxLength={4000}
                />
              </div>
              <label className="agent-routines-check">
                <input
                  type="checkbox"
                  checked={form.enabled}
                  onChange={changeField("enabled")}
                  disabled={saving}
                />
                启用
              </label>
              <div className="agent-routines-actions">
                <button
                  className="btn btn-primary"
                  type="submit"
                  disabled={saving}
                >
                  {saving ? "保存中…" : editingId === null ? "创建" : "保存"}
                </button>
                <button
                  className="btn btn-secondary"
                  type="button"
                  onClick={cancelForm}
                  disabled={saving}
                >
                  取消
                </button>
              </div>
            </form>
          )}

          {routines.length === 0 ? (
            <p className="muted">
              还没有例行任务；点击「新建例行任务」添加。
            </p>
          ) : (
            <ul className="agent-routines-list" aria-label="例行任务列表">
              {routines.map((routine) => (
                <li key={routine.id} className="agent-routines-item">
                  <div className="agent-routines-head">
                    <span className="agent-routines-name">{routine.name}</span>
                    <span
                      className={
                        routine.enabled
                          ? "status-pill in_progress"
                          : "status-pill blocked"
                      }
                    >
                      {routine.enabled ? "启用" : "停用"}
                    </span>
                  </div>
                  <div className="agent-routines-meta">
                    <span className="agent-routines-cron">{routine.cron}</span>
                    <span>下次运行：{formatRoutineTime(routine.nextRunAt)}</span>
                    <span>
                      最近触发：{formatRoutineTime(routine.lastTriggeredAt)}
                    </span>
                    <span>最近状态：{routineStatusLabel(routine.lastStatus)}</span>
                  </div>
                  {routine.lastError !== null && (
                    <p className="agent-routines-note">{routine.lastError}</p>
                  )}
                  <p className="agent-routines-prompt">{routine.prompt}</p>
                  <div className="agent-routines-actions">
                    <button
                      className="btn btn-secondary btn-sm"
                      type="button"
                      onClick={() => void toggle(routine)}
                      disabled={busyId === routine.id}
                    >
                      {routine.enabled ? "停用" : "启用"}
                    </button>
                    <button
                      className="btn btn-secondary btn-sm"
                      type="button"
                      onClick={() => startEdit(routine)}
                      disabled={busyId === routine.id}
                    >
                      编辑
                    </button>
                    <button
                      className="btn btn-ghost btn-sm"
                      type="button"
                      onClick={() => void remove(routine)}
                      disabled={busyId === routine.id}
                    >
                      删除
                    </button>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </div>
      ) : null}
    </section>
  );
}
