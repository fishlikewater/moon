import { useCallback, useEffect, useMemo, useState, type FormEvent } from "react";
import type {
  Agent,
  ApiProvider,
  CustomHarness,
  HarnessKind,
  HarnessModelCatalog,
  HarnessModelOption,
  ModelConfig,
} from "@moon/shared";
import { api, errorMessage } from "../api/client";
import { acpReasoningOption, acpSessionModes } from "../acpAgentCapabilities";
import {
  EMPTY_FALLBACK_FORM,
  fallbackAfterMainChange,
  fallbackConfigPayload,
  fallbackFromConfig,
  fallbackFromOption,
  type AgentFallbackFormState,
} from "../components/agentFallbackForm";
import {
  findProviderById,
  nextCustomHarnessSelection,
  nextProviderSelection,
  providerModelChoices,
  providerReasoningChoices,
  resolveProviderOptions,
  isGenericBridge,
  supportsProviderBridge,
} from "../components/agentFormProvider";
import { PROBE_TIMEOUT_SECS } from "../components/AcpHarnessRegistry";
import {
  resolveAcpFormAvailability,
  unavailableHarnessWarning,
} from "../pages/agentAcpForm";

export const HARNESS_OPTIONS: ReadonlyArray<{
  value: HarnessKind;
  label: string;
}> = [
  { value: "zcode", label: "zcode" },
  { value: "codex", label: "codex" },
  { value: "acp", label: "ACP" },
  { value: "kimi-code", label: "kimi-code（暂未支持）" },
  { value: "fake", label: "fake（仅测试）" },
];

/** 旧数据里存在但当前 harness 目录没有的模型，用该值保持可见。 */
export const CUSTOM_MODEL_VALUE = "__custom__";
export const CUSTOM_REASONING_VALUE = "__custom_reasoning__";
/** agent 不再宣告的会话模式（旧数据）用该值保持可见。 */
export const CUSTOM_SESSION_VALUE = "__custom_session__";
/** 绑定的供应商已停用或已删除时用该值保持可见。 */
export const CUSTOM_PROVIDER_VALUE = "__custom_provider__";

export interface AgentFormState extends AgentFallbackFormState {
  editingId: number | null;
  name: string;
  persona: string;
  /** 独立工作区；空字符串表示使用房间主工作区。 */
  workspaceDir: string;
  harness: HarnessKind;
  model: string;
  providerId: string;
  /** 模型思考等级；空字符串表示使用模型默认。ACP 时为思考类 configOption 的值。 */
  reasoningLevel: string;
  /** ACP 会话模式（agent 宣告的 mode id）；空字符串表示跟随房间权限模式。 */
  sessionMode: string;
  /** harness 为 acp 时选中的注册表条目；空字符串表示未选择。 */
  customHarnessId: string;
  /** harness 为 acp 时绑定的模型供应商；空字符串表示未绑定。 */
  apiProviderId: string;
  /** 编辑时保留 modelConfig 的其他字段，避免只改模型却丢掉未知配置。 */
  baseConfig: ModelConfig | null;
}

export const EMPTY_FORM: AgentFormState = {
  editingId: null,
  name: "",
  persona: "",
  workspaceDir: "",
  harness: "zcode",
  model: "",
  providerId: "",
  reasoningLevel: "",
  sessionMode: "",
  customHarnessId: "",
  apiProviderId: "",
  ...EMPTY_FALLBACK_FORM,
  baseConfig: null,
};

interface ModelGroup {
  providerId: string;
  providerName: string;
  models: HarnessModelOption[];
}

/** 保持服务端顺序，按 provider 分组供 optgroup 使用。 */
function groupModels(models: HarnessModelOption[]): ModelGroup[] {
  const groups: ModelGroup[] = [];
  const byProvider = new Map<string, ModelGroup>();

  for (const model of models) {
    let group = byProvider.get(model.providerId);
    if (group === undefined) {
      group = {
        providerId: model.providerId,
        providerName: model.providerName,
        models: [],
      };
      byProvider.set(model.providerId, group);
      groups.push(group);
    }
    group.models.push(model);
  }

  return groups;
}

export interface UseAgentFormInput {
  agents: Agent[];
  error: string | null;
  setError: (error: string | null) => void;
  reload: () => Promise<void>;
}

/**
 * 智能体创建/编辑表单控制器：表单状态、目录与供应商加载、派生选项与提交。
 *
 * 列表数据（agents/loading/error/reload）、模态展示与焦点管理留在页面；
 * error/setError 与 reload 由页面注入，其余状态由本 hook 自持。
 */
export function useAgentForm({
  agents,
  setError,
  reload,
}: UseAgentFormInput) {
  const [saving, setSaving] = useState(false);
  const [form, setForm] = useState<AgentFormState>(EMPTY_FORM);
  const [formOpen, setFormOpen] = useState(false);
  const [catalog, setCatalog] = useState<HarnessModelCatalog | null>(null);
  const [catalogLoading, setCatalogLoading] = useState(true);
  const [catalogError, setCatalogError] = useState<string | null>(null);
  const [customHarnesses, setCustomHarnesses] = useState<CustomHarness[]>([]);
  const [customHarnessesLoading, setCustomHarnessesLoading] = useState(true);
  const [customHarnessesError, setCustomHarnessesError] = useState<
    string | null
  >(null);
  const [reprobeing, setReprobeing] = useState(false);
  const [reprobeError, setReprobeError] = useState<string | null>(null);
  const [providers, setProviders] = useState<ApiProvider[]>([]);

  const startCreate = useCallback(() => {
    setError(null);
    setForm(EMPTY_FORM);
    setFormOpen(true);
  }, [setError]);

  // 模型供应商注册表用于 acp harness 的供应商下拉；失败降级为空列表，
  // 提交时由服务端校验兜底。
  useEffect(() => {
    let cancelled = false;
    api.apiProviders
      .list()
      .then((items) => {
        if (!cancelled) {
          setProviders(items);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setProviders([]);
        }
      });
    return () => {
      cancelled = true;
    };
  }, []);

  // 自定义 ACP agent 注册表用于 acp harness 的下拉；失败降级为空列表，
  // 但必须把读取状态传给表单，否则接口错误会伪装成「注册表为空」。
  useEffect(() => {
    let cancelled = false;
    setCustomHarnessesLoading(true);
    setCustomHarnessesError(null);
    api.customHarnesses
      .list()
      .then((items) => {
        if (!cancelled) {
          setCustomHarnesses(items);
        }
      })
      .catch((cause) => {
        if (!cancelled) {
          setCustomHarnesses([]);
          setCustomHarnessesError(errorMessage(cause));
        }
      })
      .finally(() => {
        if (!cancelled) {
          setCustomHarnessesLoading(false);
        }
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    setCatalogLoading(true);
    setCatalogError(null);
    setCatalog(null);

    api.harnesses
      .models(form.harness)
      .then((next) => {
        if (!cancelled) {
          setCatalog(next);
        }
      })
      .catch((cause) => {
        if (!cancelled) {
          setCatalogError(errorMessage(cause));
        }
      })
      .finally(() => {
        if (!cancelled) {
          setCatalogLoading(false);
        }
      });

    return () => {
      cancelled = true;
    };
  }, [form.harness]);

  const selectedCustomHarness =
    form.customHarnessId === ""
      ? undefined
      : customHarnesses.find(
          (item) => String(item.id) === form.customHarnessId,
        );

  const acpFormAvailability = useMemo(
    () =>
      resolveAcpFormAvailability({
        loading: customHarnessesLoading,
        loadError: customHarnessesError,
        items: customHarnesses,
        selectedId: form.customHarnessId,
      }),
    [
      customHarnesses,
      customHarnessesError,
      customHarnessesLoading,
      form.customHarnessId,
    ],
  );

  // 静默刷新注册表：保留当前表单与引导状态，只替换条目快照。
  const refreshCustomHarnesses = useCallback(async () => {
    setCustomHarnessesError(null);
    try {
      setCustomHarnesses(await api.customHarnesses.list());
    } catch (cause) {
      setCustomHarnessesError(errorMessage(cause));
    }
  }, []);

  // 重新探测当前选中的 ACP agent；失败原因由服务端落库，刷新后进入 guide。
  const reprobeSelectedHarness = async () => {
    if (form.customHarnessId === "" || reprobeing) {
      return;
    }
    setReprobeing(true);
    setReprobeError(null);
    try {
      await api.customHarnesses.probe(
        Number(form.customHarnessId),
        PROBE_TIMEOUT_SECS,
      );
    } catch (cause) {
      setReprobeError(errorMessage(cause));
    } finally {
      await refreshCustomHarnesses();
      setReprobeing(false);
    }
  };

  // 供应商三级联动：仅启用供应商可作候选；绑定后模型候选来自供应商 models。
  const providerOptions = useMemo(
    () => resolveProviderOptions(providers),
    [providers],
  );
  const selectedProvider = findProviderById(providers, form.apiProviderId);
  // 供应商模型只在桥接 agent 上生效；其他 ACP agent 不读取供应商配置，
  // 绑定后仍使用 agent 宣告的模型候选，避免展示必然被拒绝的值。
  const providerSelected =
    form.harness === "acp" && selectedProvider !== undefined;
  const providerBound =
    providerSelected &&
    supportsProviderBridge({
      providerBridge: selectedCustomHarness?.providerBridge ?? null,
    });
  const providerCatalogModels = useMemo<HarnessModelOption[]>(() => {
    if (!providerBound) {
      return [];
    }
    return providerModelChoices(selectedProvider).map((model) => ({
      key: `provider:${selectedProvider?.id}:${model.id}`,
      // providerId 留空：acp 场景 form.providerId 恒为空，selectedModel 才能命中。
      providerId: "",
      providerName: selectedProvider?.name ?? "",
      modelId: model.id,
      reasoningLevels: model.reasoningLevels,
      defaultReasoningLevel: null,
    }));
  }, [providerBound, selectedProvider]);

  // ACP 没有全局模型目录：优先使用注册表里最近一次探测的模型候选。
  const acpCatalogModels = useMemo<HarnessModelOption[]>(() => {
    if (form.harness !== "acp" || selectedCustomHarness?.capabilities == null) {
      return [];
    }
    return selectedCustomHarness.capabilities.models.map((model) => ({
      key: `acp:${selectedCustomHarness.id}:${model.value}`,
      providerId: "acp",
      providerName: selectedCustomHarness.name,
      modelId: model.value,
      reasoningLevels: [],
      defaultReasoningLevel: null,
    }));
  }, [form.harness, selectedCustomHarness]);

  const catalogModels =
    form.harness === "acp"
      ? providerBound
        ? providerCatalogModels
        : acpCatalogModels
      : catalog?.models;
  const effectiveCatalogLoading =
    form.harness === "acp" ? false : catalogLoading;
  const modelGroups = useMemo(
    () => groupModels(catalogModels ?? []),
    [catalogModels],
  );

  const editingAgent =
    form.editingId === null
      ? null
      : (agents.find((agent) => agent.id === form.editingId) ?? null);
  const editingBuiltin = editingAgent?.builtinRole === "moderator";
  const selectedModel =
    form.model === ""
      ? null
      : (catalogModels?.find(
          (option) =>
            option.providerId === form.providerId &&
            option.modelId === form.model,
        ) ?? null);
  const isCustomModel = form.model !== "" && selectedModel === null;
  const modelSelectValue =
    form.model === "" ? "" : (selectedModel?.key ?? CUSTOM_MODEL_VALUE);
  const customModelLabel =
    form.providerId === "" ? form.model : `${form.providerId} / ${form.model}`;

  // ACP：会话模式来自 agent 宣告的 modes（权限/思考合一的会话级模式），
  // 思考等级来自思考类 configOption（识别规则与后端一致）；两者与模型无关。
  // 内置 harness 的思考等级属于具体模型。
  const acpCapabilities = selectedCustomHarness?.capabilities ?? null;
  const acpModes = form.harness === "acp" ? acpSessionModes(acpCapabilities) : [];
  const acpReasoningChoices =
    form.harness === "acp" ? acpReasoningOption(acpCapabilities) : null;
  // 绑定供应商后思考等级一律来自供应商模型（等级属于具体模型）；
  // 未选模型为空；未绑供应商保持 ACP 探测候选。
  const providerReasoning =
    providerBound && form.model !== ""
      ? providerReasoningChoices(selectedProvider, form.model)
      : [];
  const reasoningLevels =
    form.harness === "acp"
      ? providerBound
        ? providerReasoning
        : (acpReasoningChoices ?? []).map((choice) => choice.value)
      : (selectedModel?.reasoningLevels ?? []);
  const isCustomReasoning =
    form.reasoningLevel !== "" && !reasoningLevels.includes(form.reasoningLevel);
  const reasoningSelectValue =
    form.reasoningLevel === ""
      ? ""
      : isCustomReasoning
        ? CUSTOM_REASONING_VALUE
        : form.reasoningLevel;
  const isCustomSessionMode =
    form.sessionMode !== "" &&
    !acpModes.some((mode) => mode.id === form.sessionMode);
  const sessionModeSelectValue =
    form.sessionMode === ""
      ? ""
      : isCustomSessionMode
        ? CUSTOM_SESSION_VALUE
        : form.sessionMode;
  const canChooseSessionMode = acpModes.length > 0;
  const canChooseReasoning =
    !effectiveCatalogLoading &&
    (form.harness === "acp"
      ? providerBound
        ? form.model !== "" && providerReasoning.length > 0
        : (acpReasoningChoices ?? []).length > 0
      : selectedModel !== null && reasoningLevels.length > 0);

  // 支持桥接的 agent 展示名名单：注册表里 providerBridge 非空去重；
  // 名单随注册表数据变化，不再硬编码；modelHints 与表单 hint 共用。
  const bridgeNames = Array.from(
    new Set(
      customHarnesses
        .map((harness) => harness.providerBridge)
        .filter((name): name is string => name !== null),
    ),
  );

  const modelHints: string[] = [];
  if (form.harness === "acp") {
    if (providerBound) {
      const count = providerModelChoices(selectedProvider).length;
      const bridgeName = selectedCustomHarness?.providerBridge ?? "";
      const bridgeHint =
        count === 0
          ? `供应商「${selectedProvider?.name}」未配置模型；可手填模型 id，或回供应商编辑。`
          : isGenericBridge(bridgeName)
            ? `模型候选来自供应商「${selectedProvider?.name}」（${count} 个）；${bridgeName} 仅注入供应商连接信息（环境变量），不写入配置；模型经协商下发，需 agent 自身支持所选模型。`
            : `模型候选来自供应商「${selectedProvider?.name}」（${count} 个）；${bridgeName} 会写入隔离配置并注册该模型。`;
      modelHints.push(bridgeHint);
    } else if (providerSelected) {
      modelHints.push(
        bridgeNames.length === 0
          ? `该 ACP agent 不读取 Moon 的供应商配置；模型候选来自 agent 宣告，供应商「${selectedProvider?.name}」仅在绑定支持桥接的 ACP agent 后生效。`
          : `该 ACP agent 不读取 Moon 的供应商配置；模型候选来自 agent 宣告，供应商「${selectedProvider?.name}」仅在切换到 ${bridgeNames.join(" / ")} 后生效。`,
      );
    }
    const capabilities = selectedCustomHarness?.capabilities ?? null;
    if (selectedCustomHarness === undefined) {
      modelHints.push("选择自定义 ACP agent 后，下拉展示其最近一次探测的模型。");
    } else if (capabilities === null) {
      modelHints.push(
        "该 agent 尚未探测模型；可在 Harness 页面探测，或留空使用 agent 默认模型。",
      );
    } else if (capabilities.models.length === 0) {
      modelHints.push("上次探测未返回模型；留空使用 agent 默认模型。");
    } else {
      const defaultModel =
        capabilities.currentModelId === null
          ? ""
          : `，agent 默认模型：${capabilities.currentModelId}`;
      modelHints.push(
        `agent 宣告了 ${capabilities.models.length} 个模型${defaultModel}；留空使用 agent 默认模型。`,
      );
    }
  } else if (catalogLoading) {
    modelHints.push("正在读取 harness 模型列表…");
  } else if (catalogError !== null) {
    modelHints.push(catalogError);
  } else if (catalog?.available === true) {
    modelHints.push(
      `共 ${catalog.models.length} 个可用模型；留空使用 harness 默认模型。`,
    );
    if (catalog.message !== null) {
      modelHints.push(catalog.message);
    }
  } else if (catalog?.available === false && catalog.message !== null) {
    modelHints.push(catalog.message);
  }
  if (isCustomModel && !catalogLoading) {
    modelHints.push("当前模型不在 harness 列表中，可直接切换或保留。");
  }
  const modelHintIds = modelHints.map(
    (_, index) => `agent-model-hint-${index}`,
  );
  const hasModelError =
    form.harness !== "acp" && !catalogLoading && catalogError !== null;

  const sessionModeHints: string[] = [];
  if (form.harness !== "acp") {
    // 内置 harness 不渲染会话模式字段。
  } else if (selectedCustomHarness === undefined) {
    sessionModeHints.push(
      "选择自定义 ACP agent 后，可从其宣告的会话模式（权限范围）中选择。",
    );
  } else if (acpModes.length === 0) {
    sessionModeHints.push(
      "该 agent 未宣告会话模式；可在 Harness 页面探测后再选，或留空跟随房间权限模式。",
    );
  } else {
    sessionModeHints.push(
      "会话模式决定运行时的权限范围（经 session/set_mode 下发），优先于房间权限映射。",
    );
  }
  const sessionModeHintIds = sessionModeHints.map(
    (_, index) => `agent-session-mode-hint-${index}`,
  );

  const reasoningHints: string[] = [];
  if (form.harness === "acp") {
    if (providerBound) {
      if (form.model === "") {
        reasoningHints.push("绑定供应商后，选择模型即可从其声明的思考等级中选择。");
      } else if (providerReasoning.length === 0) {
        reasoningHints.push("该供应商模型未声明思考等级，运行时使用模型默认。");
      } else {
        reasoningHints.push("思考等级候选来自供应商模型声明。");
      }
    } else if (selectedCustomHarness === undefined) {
      reasoningHints.push(
        "选择自定义 ACP agent 后，可从其宣告的思考等级（模型推理能力）中选择。",
      );
    } else if ((acpReasoningChoices ?? []).length === 0) {
      reasoningHints.push(
        "该 agent 未宣告思考等级，运行时使用 agent 默认推理能力。",
      );
    } else {
      reasoningHints.push(
        "思考等级经 session/set_config_option 下发，与会话模式相互独立。",
      );
    }
  } else if (catalogLoading) {
    reasoningHints.push("正在读取模型的思考等级…");
  } else if (form.model === "") {
    reasoningHints.push("选择模型后可选择思考等级。");
  } else if (selectedModel === null) {
    reasoningHints.push(
      form.reasoningLevel === ""
        ? "当前模型不在 harness 列表中，无法列出思考等级。"
        : "当前模型不在 harness 列表中，已保留原有思考等级。",
    );
  } else if (reasoningLevels.length === 0) {
    reasoningHints.push("该模型未声明可选思考等级，使用模型默认。");
  } else {
    reasoningHints.push(
      selectedModel.defaultReasoningLevel === null
        ? "留空使用模型默认思考等级。"
        : `留空使用模型默认思考等级（${selectedModel.defaultReasoningLevel}）。`,
    );
  }
  if (isCustomReasoning && !catalogLoading && selectedModel !== null) {
    reasoningHints.push("当前思考等级不在列表中，保存时会保留。");
  }
  const reasoningHintIds = reasoningHints.map(
    (_, index) => `agent-reasoning-hint-${index}`,
  );

  // 候选模型与主模型同目录、同 harness；排除主模型当前项，避免后端
  // 「候选不得与主模型同名」校验失败。
  const fallbackModelGroups = useMemo(
    () =>
      groupModels(
        (catalogModels ?? []).filter(
          (option) =>
            !(
              option.providerId === form.providerId &&
              option.modelId === form.model
            ),
        ),
      ),
    [catalogModels, form.providerId, form.model],
  );
  const fallbackSelectedModel =
    form.fallbackModel === ""
      ? null
      : ((catalogModels ?? []).find(
          (option) =>
            option.providerId === form.fallbackProviderId &&
            option.modelId === form.fallbackModel,
        ) ?? null);
  const isCustomFallbackModel =
    form.fallbackModel !== "" && fallbackSelectedModel === null;
  const fallbackModelSelectValue =
    form.fallbackModel === ""
      ? ""
      : (fallbackSelectedModel?.key ?? CUSTOM_MODEL_VALUE);
  const fallbackCustomModelLabel =
    form.fallbackProviderId === ""
      ? form.fallbackModel
      : `${form.fallbackProviderId} / ${form.fallbackModel}`;
  const fallbackReasoningLevels = fallbackSelectedModel?.reasoningLevels ?? [];
  const isCustomFallbackReasoning =
    form.fallbackReasoningLevel !== "" &&
    !fallbackReasoningLevels.includes(form.fallbackReasoningLevel);
  const fallbackReasoningSelectValue =
    form.fallbackReasoningLevel === ""
      ? ""
      : isCustomFallbackReasoning
        ? CUSTOM_REASONING_VALUE
        : form.fallbackReasoningLevel;
  const canChooseFallbackReasoning =
    !effectiveCatalogLoading &&
    fallbackSelectedModel !== null &&
    fallbackReasoningLevels.length > 0;

  const fallbackModelHints: string[] = [
    "仅当主模型遇到额度、鉴权、超时或上游故障，且尚未产生输出、工具调用或审批时切换一次；之后不再换回。",
  ];
  if (effectiveCatalogLoading) {
    fallbackModelHints.push("正在读取候选模型…");
  } else if (form.harness === "acp" && (catalogModels ?? []).length === 0) {
    fallbackModelHints.push("选择自定义 ACP agent 后可选择候选模型。");
  } else if (isCustomFallbackModel) {
    fallbackModelHints.push("当前候选不在目录中；保存时会保留。");
  } else if (form.fallbackModel !== "") {
    fallbackModelHints.push(
      "候选思考等级来自候选模型声明；留空使用模型默认。",
    );
  }
  const fallbackModelHintIds = fallbackModelHints.map(
    (_, index) => `agent-fallback-model-hint-${index}`,
  );

  const changeHarness = (harness: HarnessKind): void => {
    setForm((current) => ({
      ...current,
      harness,
      model: "",
      providerId: "",
      reasoningLevel: "",
      sessionMode: "",
      customHarnessId: "",
      apiProviderId: "",
      ...EMPTY_FALLBACK_FORM,
    }));
  };

  const changeCustomHarness = (value: string): void => {
    setReprobeError(null);
    setForm((current) => ({
      ...current,
      ...nextCustomHarnessSelection(value),
      ...EMPTY_FALLBACK_FORM,
    }));
  };

  // 切换/清空供应商：模型与思考等级随候选变化清空，会话模式（ACP 探测）保留。
  const changeApiProvider = (value: string): void => {
    if (value === CUSTOM_PROVIDER_VALUE) {
      return;
    }
    setForm((current) => ({
      ...current,
      ...nextProviderSelection(value),
      ...EMPTY_FALLBACK_FORM,
    }));
  };

  const changeModel = (value: string): void => {
    if (value === CUSTOM_MODEL_VALUE) {
      return;
    }
    if (value === "") {
      setForm((current) => ({
        ...current,
        model: "",
        providerId: "",
        // ACP 模式与模型无关，切模型时保留；内置 harness 的等级属于模型。
        reasoningLevel:
          current.harness === "acp" ? current.reasoningLevel : "",
      }));
      return;
    }

    const option = catalogModels?.find((item) => item.key === value);
    if (option !== undefined) {
      setForm((current) => {
        const fallback = fallbackAfterMainChange(
          current,
          option.providerId,
          option.modelId,
        );
        return {
          ...current,
          model: option.modelId,
          providerId: option.providerId,
          reasoningLevel:
            current.harness === "acp" ? current.reasoningLevel : "",
          fallbackModel: fallback.fallbackModel,
          fallbackProviderId: fallback.fallbackProviderId,
          fallbackReasoningLevel: fallback.fallbackReasoningLevel,
        };
      });
    }
  };

  const changeFallbackModel = (value: string): void => {
    if (value === CUSTOM_MODEL_VALUE) {
      return;
    }
    if (value === "") {
      setForm((current) => ({ ...current, ...EMPTY_FALLBACK_FORM }));
      return;
    }
    const option = catalogModels?.find((item) => item.key === value) ?? null;
    setForm((current) => ({ ...current, ...fallbackFromOption(option) }));
  };

  const changeFallbackReasoningLevel = (value: string): void => {
    if (value === CUSTOM_REASONING_VALUE) {
      return;
    }
    setForm((current) => ({
      ...current,
      fallbackReasoningLevel: value,
    }));
  };

  const changeReasoningLevel = (value: string): void => {
    if (value === CUSTOM_REASONING_VALUE) {
      return;
    }
    setForm((current) => ({ ...current, reasoningLevel: value }));
  };

  const changeSessionMode = (value: string): void => {
    if (value === CUSTOM_SESSION_VALUE) {
      return;
    }
    setForm((current) => ({ ...current, sessionMode: value }));
  };

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setSaving(true);
    setError(null);

    if (form.harness === "acp" && form.customHarnessId === "") {
      setError("harness 为 acp 时必须选择一个自定义 ACP agent");
      setSaving(false);
      return;
    }

    // 未就绪也可保存草稿，但必须让用户确认运行会失败。
    const harnessWarning = unavailableHarnessWarning(acpFormAvailability);
    if (harnessWarning !== null && !window.confirm(harnessWarning)) {
      setSaving(false);
      return;
    }

    const model = form.model.trim();
    const providerId = form.providerId.trim();
    const reasoningLevel = form.reasoningLevel.trim();
    const sessionMode = form.sessionMode.trim();
    const apiProviderId =
      form.harness === "acp" && form.apiProviderId !== ""
        ? Number(form.apiProviderId)
        : null;
    const {
      model: _previousModel,
      providerId: _previousProviderId,
      reasoningLevel: _previousReasoningLevel,
      sessionMode: _previousSessionMode,
      apiProviderId: _previousApiProviderId,
      fallbacks: _previousFallbacks,
      ...otherConfig
    } = form.baseConfig ?? {};
    const fallback = fallbackConfigPayload(form.baseConfig, form);
    // 五个主字段全空且没有候选才不写模型配置；ACP 可以只选会话模式/思考等级
    // 不选模型，sessionMode 与 reasoningLevel 均独立于 model 保留。
    const nextModelConfig: ModelConfig | null =
      model === "" &&
      providerId === "" &&
      reasoningLevel === "" &&
      sessionMode === "" &&
      apiProviderId === null &&
      fallback === null
        ? Object.keys(otherConfig).length === 0
          ? null
          : otherConfig
        : {
            ...otherConfig,
            ...(model === "" ? {} : { model }),
            ...(providerId === "" ? {} : { providerId }),
            ...(reasoningLevel === "" ? {} : { reasoningLevel }),
            ...(sessionMode === "" ? {} : { sessionMode }),
            ...(apiProviderId === null ? {} : { apiProviderId }),
            ...(fallback === null ? {} : { fallbacks: [fallback] }),
          };
    const payload = {
      name: form.name.trim(),
      persona: form.persona.trim(),
      workspaceDir:
        form.workspaceDir.trim() === "" ? null : form.workspaceDir.trim(),
      harness: form.harness,
      modelConfig: nextModelConfig,
      ...(form.harness === "acp"
        ? {
            customHarnessId: form.customHarnessId === ""
              ? null
              : Number(form.customHarnessId),
          }
        : {}),
    };

    try {
      if (form.editingId === null) {
        await api.agents.create(payload);
      } else if (editingBuiltin) {
        // 主持人的名称/人设/工作区不可改；harness 与模型配置走同一更新接口。
        await api.agents.update(form.editingId, {
          harness: form.harness,
          modelConfig: nextModelConfig,
          ...(form.harness === "acp"
            ? { customHarnessId: Number(form.customHarnessId) }
            : {}),
        });
      } else {
        await api.agents.update(form.editingId, payload);
      }
      setForm(EMPTY_FORM);
      setFormOpen(false);
      await reload();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setSaving(false);
    }
  };

  const startEdit = (agent: Agent) => {
    const providerId =
      typeof agent.modelConfig?.providerId === "string"
        ? agent.modelConfig.providerId
        : "";
    let reasoningLevel =
      typeof agent.modelConfig?.reasoningLevel === "string"
        ? agent.modelConfig.reasoningLevel
        : "";
    let sessionMode =
      typeof agent.modelConfig?.sessionMode === "string"
        ? agent.modelConfig.sessionMode
        : "";
    // 旧数据迁移：reasoningLevel 存的是会话模式 id（拆分前的契约）时，
    // 编辑视图把它显示为会话模式，保存后即落新契约。
    if (
      agent.harness === "acp" &&
      sessionMode === "" &&
      reasoningLevel !== ""
    ) {
      const entry = customHarnesses.find(
        (item) => String(item.id) === String(agent.customHarnessId ?? ""),
      );
      const modes = entry?.capabilities?.modes ?? [];
      if (modes.some((mode) => mode.id === reasoningLevel)) {
        sessionMode = reasoningLevel;
        reasoningLevel = "";
      }
    }
    setForm({
      editingId: agent.id,
      name: agent.name,
      persona: agent.persona,
      workspaceDir: agent.workspaceDir ?? "",
      harness: agent.harness,
      model: agent.modelConfig?.model ?? "",
      providerId,
      reasoningLevel,
      sessionMode,
      customHarnessId:
        agent.customHarnessId === null ? "" : String(agent.customHarnessId),
      apiProviderId:
        typeof agent.modelConfig?.apiProviderId === "number"
          ? String(agent.modelConfig.apiProviderId)
          : "",
      ...fallbackFromConfig(agent.modelConfig),
      baseConfig: agent.modelConfig,
    });
    setError(null);
    setFormOpen(true);
  };

  const closeForm = useCallback(() => {
    if (saving) {
      return;
    }
    setFormOpen(false);
    setForm(EMPTY_FORM);
    setError(null);
  }, [saving, setError]);

  return {
    form,
    setForm,
    formOpen,
    saving,
    editingBuiltin,
    catalog,
    catalogLoading,
    catalogError,
    customHarnesses,
    customHarnessesLoading,
    customHarnessesError,
    providers,
    providerOptions,
    selectedProvider,
    providerBound,
    bridgeNames,
    acpFormAvailability,
    selectedCustomHarness,
    catalogModels,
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
    startCreate,
    startEdit,
    closeForm,
    refreshCustomHarnesses,
    reprobeSelectedHarness,
    reprobeing,
    reprobeError,
  };
}

/** 表单控制器：模态组件接收 useAgentForm 的完整返回。 */
export type AgentFormController = ReturnType<typeof useAgentForm>;
