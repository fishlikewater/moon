import { useEffect, useRef } from "react";
import { Link } from "react-router-dom";
import type { HarnessKind } from "@moon/shared";
import {
  findProviderById,
  isGenericBridge,
} from "../../components/agentFormProvider";
import { AcpFormGuide } from "../../components/AcpFormGuide";
import { resolveAcpAvailability } from "../../components/AcpHarnessRegistry";
import {
  CUSTOM_MODEL_VALUE,
  CUSTOM_PROVIDER_VALUE,
  CUSTOM_REASONING_VALUE,
  CUSTOM_SESSION_VALUE,
  HARNESS_OPTIONS,
  type AgentFormController,
} from "../../hooks/useAgentForm";

export interface AgentFormModalProps {
  controller: AgentFormController;
  error: string | null;
}

/** 智能体创建/编辑表单模态；焦点锁定与 Esc/Tab 语义随组件迁移。 */
export function AgentFormModal({ controller, error }: AgentFormModalProps) {
  const modalRef = useRef<HTMLDivElement | null>(null);
  const nameInputRef = useRef<HTMLInputElement | null>(null);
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
    bridgeNames,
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
    fallbackModelGroups,
    fallbackModelSelectValue,
    fallbackCustomModelLabel,
    isCustomFallbackModel,
    fallbackReasoningLevels,
    isCustomFallbackReasoning,
    fallbackReasoningSelectValue,
    canChooseFallbackReasoning,
    fallbackModelHints,
    fallbackModelHintIds,
    changeHarness,
    changeCustomHarness,
    changeApiProvider,
    changeModel,
    changeFallbackModel,
    changeFallbackReasoningLevel,
    changeReasoningLevel,
    changeSessionMode,
    submit,
    closeForm,
    reprobeSelectedHarness,
    reprobeing,
    reprobeError,
  } = controller;

  // 桥接提示按名单拆分：写配置桥接点名；通用桥接只注入 env，单独说明。
  const configBridgeNames = bridgeNames.filter((name) => !isGenericBridge(name));
  const bridgeHint =
    configBridgeNames.length > 0
      ? `${configBridgeNames.join(" / ")} 会写入隔离配置并注册该模型${
          configBridgeNames.length < bridgeNames.length
            ? "；「通用桥接」仅注入连接信息（环境变量），模型经协商下发、需 agent 自身支持。"
            : "。"
        }`
      : bridgeNames.length > 0
        ? "「通用桥接」仅注入供应商连接信息（环境变量），不写入配置；模型经协商下发，需 agent 自身支持所选模型。"
        : "绑定支持桥接的 ACP agent 后会写入隔离配置并注册该模型。";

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

  if (!formOpen) {
    return null;
  }

  return (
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
                      Key；模型候选切换为供应商模型。
                      {bridgeHint}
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

            <div className="field">
              <label className="field-label" htmlFor="agent-fallback-model">
                候选模型（可选）
              </label>
              <select
                id="agent-fallback-model"
                value={fallbackModelSelectValue}
                onChange={(event) =>
                  changeFallbackModel(event.target.value)
                }
                disabled={effectiveCatalogLoading}
                aria-describedby={
                  fallbackModelHintIds.length === 0
                    ? undefined
                    : fallbackModelHintIds.join(" ")
                }
              >
                <option value="">不自动切换</option>
                {isCustomFallbackModel && (
                  <option value={CUSTOM_MODEL_VALUE}>
                    当前候选：{fallbackCustomModelLabel}（不在列表中）
                  </option>
                )}
                {fallbackModelGroups.map((group) => (
                  <optgroup key={group.providerId} label={group.providerName}>
                    {group.models.map((option) => (
                      <option key={option.key} value={option.key}>
                        {option.modelId}
                      </option>
                    ))}
                  </optgroup>
                ))}
              </select>
              {fallbackModelHints.map((hint, index) => (
                <span
                  key={fallbackModelHintIds[index]}
                  id={fallbackModelHintIds[index]}
                  className="field-hint"
                >
                  {hint}
                </span>
              ))}
            </div>

            <div className="field">
              <label
                className="field-label"
                htmlFor="agent-fallback-reasoning"
              >
                候选思考等级
              </label>
              <select
                id="agent-fallback-reasoning"
                value={fallbackReasoningSelectValue}
                onChange={(event) =>
                  changeFallbackReasoningLevel(event.target.value)
                }
                disabled={!canChooseFallbackReasoning}
                aria-describedby={
                  fallbackModelHintIds.length === 0
                    ? undefined
                    : fallbackModelHintIds.join(" ")
                }
              >
                <option value="">使用候选模型默认</option>
                {isCustomFallbackReasoning && (
                  <option value={CUSTOM_REASONING_VALUE}>
                    当前候选等级：{form.fallbackReasoningLevel}（不在列表中）
                  </option>
                )}
                {fallbackReasoningLevels.map((level) => (
                  <option key={level} value={level}>
                    {level}
                  </option>
                ))}
              </select>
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
  );
}
