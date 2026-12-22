import { Link } from "react-router-dom";
import type { HarnessKind } from "@moon/shared";
import { findProviderById } from "../../components/agentFormProvider";
import {
  CUSTOM_MODEL_VALUE,
  CUSTOM_PROVIDER_VALUE,
  CUSTOM_REASONING_VALUE,
  HARNESS_OPTIONS,
  type AgentBuilderController,
} from "../../hooks/useAgentBuilder";

const ASSISTANT_HARNESS_OPTIONS = HARNESS_OPTIONS.filter(
  (option) => option.value !== "fake",
);

/** 创建助手草稿区：助手模型设置、草稿表单与创建/清空动作。 */
export function AgentBuilderDraftPanel({
  controller,
}: {
  controller: AgentBuilderController;
}) {
  const {
    draft,
    setDraft,
    notes,
    createError,
    creating,
    assistantGroups,
    assistantModelKey,
    changeAssistantModel,
    assistantReasoningLevel,
    setAssistantReasoningLevel,
    assistantReasoningLevels,
    assistantModel,
    assistantCatalogLoading,
    assistantCatalogError,
    assistantHarness,
    changeAssistantHarness,
    assistantCustomHarnessId,
    changeAssistantCustomHarness,
    assistantApiProviderId,
    changeAssistantApiProvider,
    customHarnesses,
    providers,
    draftProviderOptions,
    selectedDraftProvider,
    draftGroups,
    effectiveDraftCatalogLoading,
    selectedDraftModel,
    isCustomDraftModel,
    draftModelSelectValue,
    customDraftModelLabel,
    draftReasoningLevels,
    isCustomDraftReasoning,
    draftReasoningSelectValue,
    canChooseDraftReasoning,
    isDraftComplete,
    nameTaken,
    canCreate,
    draftModelHints,
    draftReasoningHints,
    draftCatalogError,
    changeDraftHarness,
    changeDraftCustomHarness,
    changeDraftApiProvider,
    changeDraftModel,
    changeDraftReasoningLevel,
    resetDraft,
    createAgent,
  } = controller;

  return (
    <aside className="builder-draft" aria-label="智能体草稿">
      <div className="card builder-draft-config" aria-label="助手模型设置">
        <div className="builder-draft-head">
          <h2 className="card-title">助手模型</h2>
          <span className="muted small">用于生成草稿</span>
        </div>
        <div className="builder-assistant-config">
          <label className="field builder-config-field">
            <span className="field-label">harness</span>
            <select
              value={assistantHarness}
              aria-label="选择助手 harness"
              onChange={(event) =>
                changeAssistantHarness(event.target.value)
              }
            >
              {ASSISTANT_HARNESS_OPTIONS.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.label}
                </option>
              ))}
            </select>
          </label>

          {assistantHarness === "acp" ? (
            <>
              <label className="field builder-config-field">
                <span className="field-label">自定义 ACP agent</span>
                <select
                  value={assistantCustomHarnessId}
                  onChange={(event) =>
                    changeAssistantCustomHarness(event.target.value)
                  }
                  aria-label="选择助手 ACP agent"
                >
                  <option value="">选择已注册的 ACP agent…</option>
                  {customHarnesses.map((item) => (
                    <option key={item.id} value={String(item.id)}>
                      {item.name}（{item.command}）
                    </option>
                  ))}
                </select>
                {customHarnesses.length === 0 && (
                  <span className="field-hint">
                    注册表为空：请前往 <Link to="/harnesses">Harness 页面</Link>{" "}
                    注册。
                  </span>
                )}
              </label>

              <label className="field builder-config-field">
                <span className="field-label">模型供应商（可选）</span>
                <select
                  value={assistantApiProviderId}
                  onChange={(event) =>
                    changeAssistantApiProvider(event.target.value)
                  }
                  aria-label="选择助手模型供应商"
                >
                  <option value="">不绑定供应商…</option>
                  {providers
                    .filter((provider) => provider.enabled)
                    .map((item) => (
                      <option key={item.id} value={String(item.id)}>
                        {item.name}（
                        {item.protocol === "anthropic"
                          ? "Anthropic 兼容"
                          : "OpenAI 兼容"}
                        ）
                      </option>
                    ))}
                </select>
              </label>
            </>
          ) : (
            <>
              <label className="field builder-config-field">
                <span className="field-label">模型</span>
                <select
                  value={assistantModelKey}
                  onChange={(event) => changeAssistantModel(event.target.value)}
                  disabled={assistantCatalogLoading}
                >
                  <option value="">{assistantHarness} 默认模型</option>
                  {assistantGroups.map((group) => (
                    <optgroup key={group.providerId} label={group.providerName}>
                      {group.models.map((option) => (
                        <option key={option.key} value={option.key}>
                          {option.modelId}
                        </option>
                      ))}
                    </optgroup>
                  ))}
                </select>
                {assistantCatalogError !== null && (
                  <span className="field-error" role="alert">
                    {assistantCatalogError}
                  </span>
                )}
              </label>

              <label className="field builder-config-field">
                <span className="field-label">思考等级</span>
                <select
                  value={assistantReasoningLevel}
                  onChange={(event) =>
                    setAssistantReasoningLevel(event.target.value)
                  }
                  disabled={
                    assistantModel === null ||
                    assistantReasoningLevels.length === 0
                  }
                >
                  <option value="">模型默认</option>
                  {assistantReasoningLevels.map((level) => (
                    <option key={level} value={level}>
                      {level}
                    </option>
                  ))}
                </select>
              </label>
            </>
          )}
        </div>
      </div>

      <div className="card form-stack">
        <div className="builder-draft-head">
          <h2 className="card-title">智能体草稿</h2>
          <span className={isDraftComplete ? "badge badge-ready" : "badge"}>
            {isDraftComplete ? "可以创建" : "待补全"}
          </span>
        </div>

        {notes.length > 0 && (
          <ul className="builder-notes" aria-label="助手提示">
            {notes.map((note, index) => (
              <li key={`${index}-${note}`}>{note}</li>
            ))}
          </ul>
        )}

        <label className="field">
          <span className="field-label">名称</span>
          <input
            value={draft.name}
            onChange={(event) =>
              setDraft({ ...draft, name: event.target.value })
            }
            placeholder="例如：代码评审员"
          />
          {nameTaken ? (
            <span className="field-error" role="alert">
              名称已存在，请换一个。
            </span>
          ) : (
            <span className="field-hint">
              助手会从对话中补全，也可以直接填写。
            </span>
          )}
        </label>

        <label className="field">
          <span className="field-label">人设</span>
          <textarea
            rows={6}
            value={draft.persona}
            onChange={(event) =>
              setDraft({ ...draft, persona: event.target.value })
            }
            placeholder="描述职责、擅长领域、工作方式与输出偏好"
          />
          <span className="field-hint">
            会作为智能体的系统人设，在房间运行时生效。
          </span>
        </label>

        <label className="field">
          <span className="field-label">harness</span>
          <select
            value={draft.harness}
            aria-label="选择智能体 harness"
            onChange={(event) =>
              changeDraftHarness(event.target.value as HarnessKind)
            }
          >
            {HARNESS_OPTIONS.map((option) => (
              <option key={option.value} value={option.value}>
                {option.label}
              </option>
            ))}
          </select>
        </label>

        {draft.harness === "acp" && (
          <label className="field">
            <span className="field-label">自定义 ACP agent</span>
            <select
              value={draft.customHarnessId}
              onChange={(event) =>
                changeDraftCustomHarness(event.target.value)
              }
              aria-label="选择自定义 ACP agent"
            >
              <option value="">选择已注册的 ACP agent…</option>
              {customHarnesses.map((item) => (
                <option key={item.id} value={String(item.id)}>
                  {item.name}（{item.command}）
                </option>
              ))}
            </select>
            {customHarnesses.length === 0 && (
              <span className="field-hint">
                注册表为空：请前往 <Link to="/harnesses">Harness 页面</Link>{" "}
                注册。
              </span>
            )}
          </label>
        )}

        {draft.harness === "acp" && (
          <label className="field">
            <span className="field-label">模型供应商（可选）</span>
            <select
              value={
                draft.apiProviderId !== "" &&
                findProviderById(providers, draft.apiProviderId) === undefined
                  ? CUSTOM_PROVIDER_VALUE
                  : draft.apiProviderId
              }
              onChange={(event) =>
                changeDraftApiProvider(event.target.value)
              }
              aria-label="选择模型供应商"
            >
              <option value="">不绑定供应商…</option>
              {draftProviderOptions.map((item) => (
                <option key={item.id} value={String(item.id)}>
                  {item.name}（{item.protocol === "anthropic" ? "Anthropic 兼容" : "OpenAI 兼容"}）
                </option>
              ))}
              {selectedDraftProvider !== undefined && !selectedDraftProvider.enabled && (
                <option value={String(selectedDraftProvider.id)} disabled>
                  已停用：{selectedDraftProvider.name}（运行会报错，请更换）
                </option>
              )}
              {draft.apiProviderId !== "" &&
                findProviderById(providers, draft.apiProviderId) === undefined && (
                  <option value={CUSTOM_PROVIDER_VALUE}>
                    原供应商已删除
                  </option>
                )}
            </select>
            <span className="field-hint">
              绑定后启动智能体时按协议注入 Base URL / API Key；模型候选切换为供应商模型。
            </span>
            {draftProviderOptions.length === 0 && (
              <span className="field-hint">
                没有启用的供应商：请前往 <Link to="/harnesses">Harness 页面</Link>{" "}
                新建。
              </span>
            )}
          </label>
        )}

        <div className="field">
          <label className="field-label" htmlFor="builder-model">
            模型
          </label>
          <select
            id="builder-model"
            value={draftModelSelectValue}
            onChange={(event) => changeDraftModel(event.target.value)}
            disabled={effectiveDraftCatalogLoading}
          >
            <option value="">
              {draft.harness === "acp"
                ? "使用 agent 默认模型"
                : "使用 harness 默认模型"}
            </option>
            {isCustomDraftModel && (
              <option value={CUSTOM_MODEL_VALUE}>
                当前模型：{customDraftModelLabel}（不在 harness 列表中）
              </option>
            )}
            {draftGroups.map((group) => (
              <optgroup key={group.providerId} label={group.providerName}>
                {group.models.map((option) => (
                  <option key={option.key} value={option.key}>
                    {option.modelId}
                  </option>
                ))}
              </optgroup>
            ))}
          </select>
          {draftModelHints.map((hint, index) => (
            <span
              key={`${index}-${hint}`}
              className={
                draftCatalogError !== null && index === 0
                  ? "field-error"
                  : "field-hint"
              }
              role={draftCatalogError !== null && index === 0 ? "alert" : undefined}
            >
              {hint}
            </span>
          ))}
        </div>

        <div className="field">
          <label className="field-label" htmlFor="builder-reasoning">
            思考等级
          </label>
          <select
            id="builder-reasoning"
            value={draftReasoningSelectValue}
            onChange={(event) =>
              changeDraftReasoningLevel(event.target.value)
            }
            disabled={!canChooseDraftReasoning}
          >
            <option value="">
              {draft.harness === "acp"
                ? "使用 agent 默认"
                : selectedDraftModel?.defaultReasoningLevel === null ||
                    selectedDraftModel === null
                  ? "使用模型默认"
                  : `使用模型默认（${selectedDraftModel.defaultReasoningLevel}）`}
            </option>
            {isCustomDraftReasoning && (
              <option value={CUSTOM_REASONING_VALUE}>
                当前等级：{draft.reasoningLevel}（不在列表中）
              </option>
            )}
            {draftReasoningLevels.map((level) => (
              <option key={level} value={level}>
                {level}
              </option>
            ))}
          </select>
          {draftReasoningHints.map((hint, index) => (
            <span key={`${index}-${hint}`} className="field-hint">
              {hint}
            </span>
          ))}
        </div>

        {createError !== null && (
          <p className="banner error" role="alert">
            {createError}
          </p>
        )}

        <div className="builder-draft-actions">
          <button
            type="button"
            className="btn btn-primary"
            disabled={!canCreate}
            onClick={() => void createAgent()}
          >
            {creating ? "创建中…" : "创建智能体"}
          </button>
          <button
            type="button"
            className="btn btn-secondary"
            onClick={resetDraft}
            disabled={creating}
          >
            清空草稿
          </button>
        </div>
      </div>
    </aside>
  );
}
