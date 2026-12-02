import type { MouseEvent } from "react";
import { Link } from "react-router-dom";
import type { Agent, AgentRun } from "@moon/shared";
import { AgentAvatar } from "../../components/AgentAvatar";
import { activityDetailPreview } from "../../components/runInspectorView";
import { EmptyState } from "../../components/layout/EmptyState";
import { ListSkeleton } from "../../components/layout/ListSkeleton";

export interface AgentsListProps {
  agents: Agent[];
  loading: boolean;
  editingId: number | null;
  startCreate: () => void;
  startEdit: (agent: Agent) => void;
  remove: (agent: Agent) => void | Promise<void>;
  onOpenMenu: (
    event: MouseEvent<HTMLElement>,
    agent: Agent,
    builtin: boolean,
  ) => void;
  /** 以智能体 id 为键的运行中运行；用于「正在做什么」近况。 */
  activeRunByAgent: ReadonlyMap<number, AgentRun>;
}

/** 智能体列表区：加载骨架、空态与卡片动作；排序与右键菜单归属页面。 */
export function AgentsList({
  agents,
  loading,
  editingId,
  startCreate,
  startEdit,
  remove,
  onOpenMenu,
  activeRunByAgent,
}: AgentsListProps) {
  return (
    <div className="manage-main">
      {loading ? (
        <ListSkeleton variant="agent" />
      ) : agents.length === 0 ? (
        <EmptyState
          title="还没有智能体，先创建一个。"
          action={
            <button
              type="button"
              className="btn btn-primary btn-sm"
              onClick={startCreate}
            >
              新建智能体
            </button>
          }
        />
      ) : (
        <ul className="agent-list" aria-label="智能体列表">
          {agents.map((agent) => {
            const isBuiltin = agent.builtinRole === "moderator";
            const paused = agent.status === "paused";
            const activeRun = activeRunByAgent.get(agent.id);
            return (
              <li
                key={agent.id}
                aria-haspopup="menu"
                onContextMenu={(event) =>
                  onOpenMenu(event, agent, isBuiltin)
                }
                className={
                  editingId === agent.id
                    ? `agent-card is-editing${isBuiltin ? " is-builtin" : ""}`
                    : `agent-card${isBuiltin ? " is-builtin" : ""}`
                }
              >
                <AgentAvatar id={agent.id} name={agent.name} size="lg" />

                <div className="agent-body">
                  <div className="agent-title-row">
                    <h3 className="agent-name">{agent.name}</h3>
                    {isBuiltin && (
                      <span className="badge badge-builtin">内置 · 主持人</span>
                    )}
                    {paused && <span className="status-pill blocked">已暂停</span>}
                    {activeRun !== undefined && (
                      <span className="status-pill in_progress">运行中</span>
                    )}
                    <span className="badge badge-harness">{agent.harness}</span>
                    <span className="chip chip-mono">
                      {agent.modelConfig?.model ?? "默认"}
                      {typeof agent.modelConfig?.reasoningLevel === "string" &&
                      agent.modelConfig.reasoningLevel.trim() !== ""
                        ? ` · ${agent.modelConfig.reasoningLevel}`
                        : ""}
                    </span>
                  </div>
                  <p className="agent-persona">{agent.persona}</p>
                  {agent.workspaceDir !== null && (
                    <p className="agent-workspace" title={agent.workspaceDir}>
                      工作区：{agent.workspaceDir}
                    </p>
                  )}
                  {activeRun !== undefined && (
                    <p className="agent-workspace" title={activeRun.prompt}>
                      正在运行：{activityDetailPreview(activeRun.prompt, 60).text}
                    </p>
                  )}
                  {isBuiltin && (
                    <p className="agent-note">
                      每个房间自动加入并担任主持人；名称、人设与工作区由系统固定，
                      harness 与模型可配置。
                    </p>
                  )}
                </div>

                <div className="agent-actions">
                  <Link
                    className="btn btn-secondary btn-sm"
                    to={`/chat/${agent.id}`}
                    aria-label={`与智能体 ${agent.name} 对话`}
                  >
                    对话
                  </Link>
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    aria-label={`编辑智能体 ${agent.name}`}
                    onClick={() => startEdit(agent)}
                  >
                    编辑
                  </button>
                  {!isBuiltin && (
                    <button
                      type="button"
                      className="btn btn-danger btn-sm"
                      aria-label={`删除智能体 ${agent.name}`}
                      onClick={() => void remove(agent)}
                    >
                      删除
                    </button>
                  )}
                </div>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
