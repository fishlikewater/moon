import {
  useCallback,
  useEffect,
  useMemo,
  useState,
  type MouseEvent,
} from "react";
import { Link, useNavigate, useSearchParams } from "react-router-dom";
import type { Agent, AgentRun } from "@moon/shared";
import { api, errorMessage } from "../api/client";
import { ContextMenu, useContextMenu } from "../components/ContextMenu";
import type { ContextMenuItem } from "../components/contextMenuCore";
import { PageHeader } from "../components/layout/PageHeader";
import { AgentFormModal, AgentsList } from "../features/agents";
import { GettingStarted } from "../components/GettingStarted";
import { EMPTY_FORM, useAgentForm } from "../hooks/useAgentForm";
import { shouldOpenNew, withoutNewParam } from "./newEntry";

/** 内联星芒图标：用于内置创建助手入口，不引入图标库。 */
function SparkIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M12 3v4" />
      <path d="M12 17v4" />
      <path d="M3 12h4" />
      <path d="M17 12h4" />
      <path d="m5.6 5.6 2.8 2.8" />
      <path d="m15.6 15.6 2.8 2.8" />
      <path d="m18.4 5.6-2.8 2.8" />
      <path d="m8.4 15.6-2.8 2.8" />
    </svg>
  );
}

/** 智能体管理页：列表 + 创建/编辑/删除闭环，加载、空态、错误态齐备。 */
export default function AgentsPage() {
  const navigate = useNavigate();
  const agentMenu = useContextMenu();
  const [menuTarget, setMenuTarget] = useState<{
    agent: Agent;
    builtin: boolean;
  } | null>(null);
  const [agents, setAgents] = useState<Agent[]>([]);
  const [activeRuns, setActiveRuns] = useState<AgentRun[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const reload = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const [nextAgents, runs] = await Promise.all([
        api.agents.list(),
        api.runs.active(),
      ]);
      setAgents(nextAgents);
      setActiveRuns(runs);
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setLoading(false);
    }
  }, []);

  const agentForm = useAgentForm({ agents, error, setError, reload });
  const { form, setForm, formOpen, startCreate, startEdit } = agentForm;

  const [searchParams, setSearchParams] = useSearchParams();

  // 命令面板「新建智能体」入口：只消费一次查询参数。
  useEffect(() => {
    if (loading || !shouldOpenNew(searchParams)) {
      return;
    }
    startCreate();
    setSearchParams(withoutNewParam(searchParams), { replace: true });
  }, [loading, searchParams, setSearchParams, startCreate]);

  useEffect(() => {
    void reload();
  }, [reload]);

  // 内置主持人置顶；其余智能体保持服务端顺序。
  const orderedAgents = useMemo(
    () =>
      [...agents].sort((left, right) => {
        const leftBuiltin = left.builtinRole === "moderator" ? 1 : 0;
        const rightBuiltin = right.builtinRole === "moderator" ? 1 : 0;
        return rightBuiltin - leftBuiltin;
      }),
    [agents],
  );
  // 同一智能体可能只有一条运行中记录；列表只展示最早的近况。
  const activeRunByAgent = useMemo(() => {
    const byAgent = new Map<number, AgentRun>();
    for (const run of activeRuns) {
      if (!byAgent.has(run.agentId)) {
        byAgent.set(run.agentId, run);
      }
    }
    return byAgent;
  }, [activeRuns]);

  const toggleStatus = async (agent: Agent) => {
    const status = agent.status === "paused" ? "active" : "paused";
    setError(null);
    try {
      await api.agents.update(agent.id, { status });
      await reload();
    } catch (cause) {
      setError(errorMessage(cause));
    }
  };

  const remove = async (agent: Agent) => {
    if (!window.confirm(`确认删除智能体「${agent.name}」？`)) {
      return;
    }
    setError(null);
    try {
      await api.agents.remove(agent.id);
      if (form.editingId === agent.id) {
        setForm(EMPTY_FORM);
      }
      await reload();
    } catch (cause) {
      setError(errorMessage(cause));
    }
  };

  const onOpenMenu = (
    event: MouseEvent<HTMLElement>,
    agent: Agent,
    builtin: boolean,
  ) => {
    if (agentMenu.openAt(event)) {
      setMenuTarget({ agent, builtin });
    }
  };

  const agentMenuItems = (
    agent: Agent,
    builtin: boolean,
  ): ContextMenuItem[] => {
    const items: ContextMenuItem[] = [
      {
        kind: "item",
        id: "chat",
        label: "开始对话",
        onSelect: () => navigate(`/chat/${agent.id}`),
      },
      {
        kind: "item",
        id: "edit",
        label: "编辑",
        onSelect: () => startEdit(agent),
      },
    ];
    if (!builtin) {
      items.push({
        kind: "item",
        id: "skills",
        label: "技能",
        onSelect: () => navigate(`/agents/${agent.id}/skills`),
      });
      items.push({
        kind: "item",
        id: "work-methods",
        label: "工作方法",
        onSelect: () => navigate(`/agents/${agent.id}/work-methods`),
      });
      items.push({
        kind: "item",
        id: "routines",
        label: "例行任务",
        onSelect: () => navigate(`/agents/${agent.id}/routines`),
      });
      items.push({
        kind: "item",
        id: "toggle-status",
        label: agent.status === "paused" ? "恢复" : "暂停",
        onSelect: () => void toggleStatus(agent),
      });
      items.push({ kind: "separator", id: "sep-actions" });
      items.push({
        kind: "item",
        id: "delete",
        label: "删除",
        danger: true,
        onSelect: () => void remove(agent),
      });
    }
    return items;
  };

  return (
    <section className="page">
      <PageHeader
        title="智能体"
        subtitle="创建绑定 harness 与人设的智能体，房间成员从这里选择。"
        actions={
          <>
            <div className="page-stat">
              <span className="page-stat-value">{agents.length}</span>
              <span className="page-stat-label">智能体</span>
            </div>
            <Link className="btn btn-secondary" to="/harnesses">
              管理 ACP agent
            </Link>
            <button
              type="button"
              className="btn btn-secondary"
              onClick={startCreate}
            >
              新建智能体
            </button>
          </>
        }
      />

      <GettingStarted />

      <Link
        className="builder-hero"
        to="/agents/builder"
        aria-label="打开智能体创建助手"
      >
        <span className="builder-hero-mark" aria-hidden="true">
          <SparkIcon />
        </span>
        <span className="builder-hero-body">
          <span className="builder-hero-title-row">
            <span className="builder-hero-title">智能体创建助手</span>
            <span className="badge badge-builtin">默认智能体 · 内置</span>
          </span>
          <span className="builder-hero-desc">
            不用填表：描述职责、风格和模型，助手会整理成草稿，确认即可创建。
          </span>
        </span>
        <span className="btn btn-primary btn-sm">开始对话 →</span>
      </Link>

      {error !== null && !formOpen && (
        <p className="banner error" role="alert">
          {error}
          <button type="button" className="btn btn-ghost btn-sm" onClick={() => void reload()}>
            重新加载
          </button>
        </p>
      )}

      <AgentsList
        agents={orderedAgents}
        loading={loading}
        editingId={form.editingId}
        startCreate={startCreate}
        startEdit={startEdit}
        remove={remove}
        onOpenMenu={onOpenMenu}
        activeRunByAgent={activeRunByAgent}
      />

      <AgentFormModal controller={agentForm} error={error} />

      {agentMenu.open && menuTarget !== null && (
        <ContextMenu
          open
          position={agentMenu.position}
          items={agentMenuItems(menuTarget.agent, menuTarget.builtin)}
          onClose={agentMenu.close}
          ariaLabel="智能体操作"
        />
      )}
    </section>
  );
}
