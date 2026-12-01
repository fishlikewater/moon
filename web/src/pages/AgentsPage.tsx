import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { Link, useNavigate, useSearchParams } from "react-router-dom";
import type { Agent, HarnessKind } from "@moon/shared";
import { api, errorMessage } from "../api/client";
import { findProviderById } from "../components/agentFormProvider";
import { AcpFormGuide } from "../components/AcpFormGuide";
import { ContextMenu, useContextMenu } from "../components/ContextMenu";
import type { ContextMenuItem } from "../components/contextMenuCore";
import { resolveAcpAvailability } from "../components/AcpHarnessRegistry";
import { AgentAvatar } from "../components/AgentAvatar";
import { EmptyState } from "../components/layout/EmptyState";
import { ListSkeleton } from "../components/layout/ListSkeleton";
import { PageHeader } from "../components/layout/PageHeader";
import {
  CUSTOM_MODEL_VALUE,
  CUSTOM_PROVIDER_VALUE,
  CUSTOM_REASONING_VALUE,
  CUSTOM_SESSION_VALUE,
  EMPTY_FORM,
  HARNESS_OPTIONS,
  useAgentForm,
} from "../hooks/useAgentForm";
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
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const modalRef = useRef<HTMLDivElement | null>(null);
  const nameInputRef = useRef<HTMLInputElement | null>(null);

  const reload = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      setAgents(await api.agents.list());
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setLoading(false);
    }
  }, []);

  const {
    form,
    setForm,
    formOpen,
    saving,
    editingBuiltin,
    customHarnesses,
    providers,
    providerOptions,
    selectedProvider,
    providerBound,
    acpFormAvailability,
    effectiveCatalogLoading,
    modelGroups,
    selectedModel,
    isCustomModel,
    modelSelectValue,
    customModelLabel,
    acpModes,
    acpReasoningChoices,
    providerReasoning,
    reasoningLevels,
    isCustomReasoning,
    reasoningSelectValue,
    isCustomSessionMode,
    sessionModeSelectValue,
    canChooseSessionMode,
    canChooseReasoning,
    modelHints,
    modelHintIds,
    hasModelError,
    sessionModeHints,
    sessionModeHintIds,
    reasoningHints,
    reasoningHintIds,
    changeHarness,
    changeCustomHarness,
    changeApiProvider,
    changeModel,
    changeReasoningLevel,
    changeSessionMode,
    submit,
    startCreate,
    startEdit,
    closeForm,
    reprobeSelectedHarness,
    reprobeing,
    reprobeError,
  } = useAgentForm({ agents, error, setError, reload });

  const [searchParams, setSearchParams] = useSearchParams();

  // 命令面板「新建智能体」入口：只消费一次查询参数。
  useEffect(() => {
    if (loading || !shouldOpenNew(searchParams)) {
      return;
    }
    startCreate();
    setSearchParams(withoutNewParam(searchParams), { replace: true });
  }, [loading, searchParams, setSearchParams, startCreate]);

  // 打开模态框时锁定页面滚动并把焦点移到名称输入，关闭后归还焦点。
  useEffect(() => {
    if (!formOpen) {
      return;
    }
    const previouslyFocused =
      document.activeElement instanceof HTMLElement
        ? document.activeElement
        : null;
    const previousOverflow = document.body.style.overflow;
    document.body.style.overflow = "hidden";
    // 内置主持人的名称与人设是禁用态，退回到对话框内第一个可聚焦控件。
    if (nameInputRef.current !== null && !nameInputRef.current.disabled) {
      nameInputRef.current.focus();
    } else {
      const fallback = modalRef.current?.querySelector<HTMLElement>(
        "select:not([disabled]), input:not([disabled]), textarea:not([disabled])",
      );
      (fallback ?? modalRef.current)?.focus();
    }

    return () => {
      document.body.style.overflow = previousOverflow;
      previouslyFocused?.focus();
    };
  }, [formOpen]);

  // Esc 关闭（保存中忽略），Tab 在对话框内循环。
  useEffect(() => {
    if (!formOpen) {
      return;
    }
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        // closeForm 内部已有保存中守卫。
        closeForm();
        return;
      }
      if (event.key !== "Tab") {
        return;
      }
      const focusable = modalRef.current?.querySelectorAll<HTMLElement>(
        'button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), a[href]',
      );
      if (focusable === undefined || focusable.length === 0) {
        return;
      }
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener("keydown", handleKeyDown);

    return () => {
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, [formOpen, closeForm]);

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
        id: "work-methods",
        label: "工作方法",
        onSelect: () => navigate(`/agents/${agent.id}/work-methods`),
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
        </p>
      )}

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
              {orderedAgents.map((agent) => {
                const isBuiltin = agent.builtinRole === "moderator";
                return (
                <li
                  key={agent.id}
                  aria-haspopup="menu"
                  onContextMenu={(event) => {
                    if (agentMenu.openAt(event)) {
                      setMenuTarget({ agent, builtin: isBuiltin });
                    }
                  }}
                  className={
                    form.editingId === agent.id
                      ? `agent-card is-editing${isBuiltin ? " is-builtin" : ""}`
                      : `agent-card${isBuiltin ? " is-builtin" : ""}`
                  }
                >
                  <AgentAvatar
                    id={agent.id}
                    name={agent.name}
                    size="lg"
                  />

                  <div className="agent-body">
                    <div className="agent-title-row">
                      <h3 className="agent-name">{agent.name}</h3>
                      {isBuiltin && (
                        <span className="badge badge-builtin">
                          内置 · 主持人
                        </span>
                      )}
                      <span className="badge badge-harness">
                        {agent.harness}
                      </span>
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

      {formOpen && (
        <div className="modal-layer">
          <div
            className="modal-card agent-form-card"
            ref={modalRef}
            role="dialog"
            aria-modal="true"
            aria-labelledby="agent-form-title"
            tabIndex={-1}
          >
            <header className="modal-head">
              <h2 id="agent-form-title" className="card-title">
                {form.editingId === null
                  ? "新建智能体"
                  : editingBuiltin
                    ? "配置内置主持人"
                    : "编辑智能体"}
              </h2>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                aria-label="关闭智能体表单"
                onClick={closeForm}
                disabled={saving}
              >
                关闭
              </button>
            </header>

            <form
              id="agent-form"
              className="form-stack agent-form-body"
              onSubmit={submit}
            >
            {error !== null && (
              <p className="banner error" role="alert">
                {error}
              </p>
            )}

            {editingBuiltin && (
              <p className="field-hint">
                内置主持人的名称、人设与工作区只读；可调整 harness、模型与思考等级。
              </p>
            )}

            <div className="form-grid">
            <label className="field">
              <span className="field-label">名称</span>
              <input
                ref={nameInputRef}
                required
                value={form.name}
                disabled={editingBuiltin}
                onChange={(event) =>
                  setForm({ ...form, name: event.target.value })
                }
                placeholder="例如：规划师"
              />
            </label>

            <label className="field">
              <span className="field-label">harness</span>
              <select
                id="agent-harness"
                value={form.harness}
                onChange={(event) =>
                  changeHarness(event.target.value as HarnessKind)
                }
              >
                {HARNESS_OPTIONS.map((option) => (
                  <option key={option.value} value={option.value}>
                    {option.label}
                  </option>
                ))}
              </select>
            </label>

            {form.harness === "acp" && (
              <section
                className="agent-form-acp form-span-2"
                aria-labelledby="agent-acp-title"
              >
                <h3 className="agent-form-acp-title" id="agent-acp-title">
                  ACP 配置
                </h3>
                <div className="form-grid">
                  <label className="field form-span-2">
                    <span className="field-label">自定义 ACP agent</span>
                    <select
                      id="agent-custom-harness"
                      value={form.customHarnessId}
                      onChange={(event) =>
                        changeCustomHarness(event.target.value)
                      }
                      aria-label="选择自定义 ACP agent"
                    >
                      <option value="">选择已注册的 ACP agent…</option>
                      {customHarnesses.map((item) => {
                        const availability = resolveAcpAvailability(item);
                        return (
                          <option key={item.id} value={String(item.id)}>
                            {item.name}（{item.command}）
                            {availability.tone === "ready"
                              ? ""
                              : ` · ${availability.label}`}
                          </option>
                        );
                      })}
                    </select>
                  </label>

                  <label className="field">
                    <span className="field-label">模型供应商（可选）</span>
                    <select
                      id="agent-api-provider"
                      value={
                        form.apiProviderId !== "" &&
                        findProviderById(providers, form.apiProviderId) ===
                          undefined
                          ? CUSTOM_PROVIDER_VALUE
                          : form.apiProviderId
                      }
                      onChange={(event) =>
                        changeApiProvider(event.target.value)
                      }
                      aria-label="选择模型供应商"
                    >
                      <option value="">不绑定供应商…</option>
                      {providerOptions.map((item) => (
                        <option key={item.id} value={String(item.id)}>
                          {item.name}（
                          {item.protocol === "anthropic"
                            ? "Anthropic 兼容"
                            : "OpenAI 兼容"}
                          ）
                        </option>
                      ))}
                      {selectedProvider !== undefined &&
                        !selectedProvider.enabled && (
                          <option value={String(selectedProvider.id)} disabled>
                            已停用：{selectedProvider.name}（运行会报错，请更换）
                          </option>
                        )}
                      {form.apiProviderId !== "" &&
                        findProviderById(providers, form.apiProviderId) ===
                          undefined && (
                          <option value={CUSTOM_PROVIDER_VALUE}>
                            原供应商已删除
                          </option>
                        )}
                    </select>
                    <span className="field-hint">
                      绑定后启动智能体时按协议注入 Base URL / API
                      Key；模型候选切换为供应商模型。Kimi Code / Codex ACP /
                      Claude Code ACP 会写入隔离配置并注册该模型，其他 ACP
                      agent 仅注入连接信息，模型需 agent 自身支持。
                    </span>
                    {providerOptions.length === 0 && (
                      <span className="field-hint">
                        没有启用的供应商：请前往{" "}
                        <Link to="/models">模型页面</Link> 新建。
                      </span>
                    )}
                  </label>

                  <div className="field">
                    <label className="field-label" htmlFor="agent-session-mode">
                      会话模式
                    </label>
                    <select
                      id="agent-session-mode"
                      value={sessionModeSelectValue}
                      onChange={(event) =>
                        changeSessionMode(event.target.value)
                      }
                      disabled={!canChooseSessionMode}
                      aria-describedby={
                        sessionModeHintIds.length === 0
                          ? undefined
                          : sessionModeHintIds.join(" ")
                      }
                    >
                      <option value="">跟随房间权限模式 / agent 默认</option>
                      {isCustomSessionMode && (
                        <option value={CUSTOM_SESSION_VALUE}>
                          当前模式：{form.sessionMode}（不在列表中）
                        </option>
                      )}
                      {acpModes.map((mode) => (
                        <option key={mode.id} value={mode.id}>
                          {mode.name}
                        </option>
                      ))}
                    </select>
                    {sessionModeHints.map((hint, index) => (
                      <span
                        key={sessionModeHintIds[index]}
                        id={sessionModeHintIds[index]}
                        className="field-hint"
                      >
                        {hint}
                      </span>
                    ))}
                  </div>
                </div>
                <AcpFormGuide
                  availability={acpFormAvailability}
                  onReprobe={
                    form.customHarnessId === ""
                      ? undefined
                      : () => void reprobeSelectedHarness()
                  }
                  reprobeing={reprobeing}
                  reprobeError={reprobeError}
                />
              </section>
            )}

            <label className="field form-span-2">
              <span className="field-label">人设</span>
              <textarea
                required
                rows={3}
                value={form.persona}
                disabled={editingBuiltin}
                onChange={(event) =>
                  setForm({ ...form, persona: event.target.value })
                }
                placeholder="描述职责与表达风格"
              />
            </label>

            <label className="field form-span-2">
              <span className="field-label">工作区目录（可选）</span>
              <input
                type="text"
                value={form.workspaceDir}
                disabled={editingBuiltin}
                onChange={(event) =>
                  setForm({ ...form, workspaceDir: event.target.value })
                }
                placeholder="留空使用房间主工作区"
                aria-label="工作区目录"
              />
              <span className="field-hint">
                目录必须已存在；运行时作为该智能体的 cwd，房间与其他成员工作区作为附加目录。
              </span>
            </label>

            <div className="field">
              <label className="field-label" htmlFor="agent-model">
                模型
              </label>
              <select
                id="agent-model"
                value={modelSelectValue}
                onChange={(event) => changeModel(event.target.value)}
                disabled={effectiveCatalogLoading}
                aria-describedby={
                  modelHintIds.length === 0
                    ? undefined
                    : modelHintIds.join(" ")
                }
              >
                <option value="">
                  {form.harness === "acp"
                    ? "使用 agent 默认模型"
                    : "使用 harness 默认模型"}
                </option>
                {isCustomModel && (
                  <option value={CUSTOM_MODEL_VALUE}>
                    当前模型：{customModelLabel}（不在列表中）
                  </option>
                )}
                {modelGroups.map((group) => (
                  <optgroup key={group.providerId} label={group.providerName}>
                    {group.models.map((option) => (
                      <option key={option.key} value={option.key}>
                        {option.modelId}
                      </option>
                    ))}
                  </optgroup>
                ))}
              </select>
              {modelHints.map((hint, index) => (
                <span
                  key={modelHintIds[index]}
                  id={modelHintIds[index]}
                  className={
                    hasModelError && index === 0
                      ? "field-error"
                      : "field-hint"
                  }
                  role={
                    hasModelError && index === 0 ? "alert" : undefined
                  }
                >
                  {hint}
                </span>
              ))}
            </div>

            <div className="field">
              <label className="field-label" htmlFor="agent-reasoning">
                思考等级
              </label>
              <select
                id="agent-reasoning"
                value={reasoningSelectValue}
                onChange={(event) =>
                  changeReasoningLevel(event.target.value)
                }
                disabled={!canChooseReasoning}
                aria-describedby={
                  reasoningHintIds.length === 0
                    ? undefined
                    : reasoningHintIds.join(" ")
                }
              >
                <option value="">
                  {form.harness === "acp"
                    ? "使用 agent 默认思考等级"
                    : selectedModel?.defaultReasoningLevel === null ||
                        selectedModel === null
                      ? "使用模型默认"
                      : `使用模型默认（${selectedModel.defaultReasoningLevel}）`}
                </option>
                {isCustomReasoning && (
                  <option value={CUSTOM_REASONING_VALUE}>
                    当前等级：{form.reasoningLevel}（不在列表中）
                  </option>
                )}
                {form.harness === "acp"
                  ? providerBound
                    ? providerReasoning.map((level) => (
                        <option key={level} value={level}>
                          {level}
                        </option>
                      ))
                    : (acpReasoningChoices ?? []).map((choice) => (
                        <option key={choice.value} value={choice.value}>
                          {choice.name}
                        </option>
                      ))
                  : reasoningLevels.map((level) => (
                      <option key={level} value={level}>
                        {level}
                      </option>
                    ))}
              </select>
              {reasoningHints.map((hint, index) => (
                <span
                  key={reasoningHintIds[index]}
                  id={reasoningHintIds[index]}
                  className="field-hint"
                >
                  {hint}
                </span>
              ))}
            </div>

            </div>
            </form>

            <div className="form-actions agent-form-footer">
              <button
                type="submit"
                form="agent-form"
                className="btn btn-primary"
                disabled={saving}
              >
                {saving
                  ? "保存中…"
                  : form.editingId === null
                    ? "创建"
                    : "保存修改"}
              </button>
              <button
                type="button"
                className="btn btn-secondary"
                onClick={closeForm}
                disabled={saving}
              >
                取消
              </button>
            </div>
          </div>
        </div>
      )}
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
