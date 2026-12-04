import {
  useEffect,
  useMemo,
  useState,
  type FormEvent,
  type KeyboardEvent,
} from "react";
import type {
  Agent,
  AgentBuilderMessage,
  AgentBuilderRunInfo,
  AgentDraft,
  CustomHarness,
  HarnessKind,
  HarnessModelCatalog,
  ApiProvider,
  HarnessModelOption,
  ModelConfig,
} from "@moon/shared";
import { api, errorMessage } from "../api/client";
import {
  findProviderById,
  nextProviderSelection,
  providerModelChoices,
  providerReasoningChoices,
  resolveProviderOptions,
} from "../components/agentFormProvider";
import {
  acpDraftModels,
  acpDraftReasoningLevels,
} from "../components/agentBuilderDraft";

export const HARNESS_OPTIONS: ReadonlyArray<{
  value: HarnessKind;
  label: string;
}> = [
  { value: "zcode", label: "zcode" },
  { value: "codex", label: "codex" },
  { value: "kimi-code", label: "kimi-code（暂不能运行）" },
  { value: "fake", label: "fake（仅测试）" },
  { value: "acp", label: "ACP" },
];

/** 旧草稿或助手建议的模型不在目录中时，用该值保持可见。 */
export const CUSTOM_MODEL_VALUE = "__custom__";
export const CUSTOM_REASONING_VALUE = "__custom_reasoning__";
/** 绑定的供应商已停用或已删除时用该值保持可见。 */
export const CUSTOM_PROVIDER_VALUE = "__custom_provider__";

export const WELCOME_TEXT =
  "你好，我是智能体创建助手。告诉我你想要一个什么样的智能体：它负责什么、擅长什么、偏好用什么模型。我会把名称、人设和模型整理成右侧草稿，你确认后就能创建。";

export const SUGGESTIONS = [
  "做一个严格的代码评审员",
  "做一个把需求拆成任务的技术规划师",
  "做一个写产品文案的中文编辑",
] as const;

/** 对话条目：助手回复额外携带本轮运行详情，请求时只提交 role/content。 */
interface BuilderConversationEntry extends AgentBuilderMessage {
  run?: AgentBuilderRunInfo;
}

interface DraftForm {
  name: string;
  persona: string;
  harness: HarnessKind;
  model: string;
  providerId: string;
  reasoningLevel: string;
  /** harness 为 acp 时选中的注册表条目；空字符串表示未选择。 */
  customHarnessId: string;
  /** harness 为 acp 时绑定的模型供应商；空字符串表示未绑定。 */
  apiProviderId: string;
}

const EMPTY_DRAFT: DraftForm = {
  name: "",
  persona: "",
  harness: "zcode",
  model: "",
  providerId: "",
  reasoningLevel: "",
  customHarnessId: "",
  apiProviderId: "",
};

const ASSISTANT_STORAGE_KEY = "moon.agentBuilder.assistant";
const LAST_CREATED_STORAGE_KEY = "moon.agentBuilder.lastCreated";

interface SavedAssistantModel {
  modelKey: string;
  reasoningLevel: string;
  /** 助手驱动 harness；旧数据没有该字段。 */
  harness?: HarnessKind;
  /** acp 助手的注册表条目；旧数据没有该字段。 */
  customHarnessId?: string;
  /** acp 助手绑定的模型供应商；旧数据没有该字段。 */
  apiProviderId?: string;
}

interface SavedDraftModel {
  harness: HarnessKind;
  model: string;
  providerId: string;
  reasoningLevel: string;
  /** acp 上次选择的注册表条目；旧数据没有该字段。 */
  customHarnessId?: string;
  /** acp 上次绑定的模型供应商；旧数据没有该字段。 */
  apiProviderId?: string;
}

function readStored<T>(key: string): T | null {
  if (typeof window === "undefined") {
    return null;
  }
  try {
    const raw = window.localStorage.getItem(key);
    return raw === null ? null : (JSON.parse(raw) as T);
  } catch {
    return null;
  }
}

function writeStored(key: string, value: unknown): void {
  if (typeof window === "undefined") {
    return;
  }
  try {
    window.localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // 存储不可用时只影响“记住上次选择”，不阻断创建流程。
  }
}

/** 新建草稿默认沿用上次创建智能体时的 harness 与模型选择。 */
function defaultDraftForm(): DraftForm {
  const saved = readStored<SavedDraftModel>(LAST_CREATED_STORAGE_KEY);
  if (saved === null) {
    return { ...EMPTY_DRAFT };
  }
  return {
    ...EMPTY_DRAFT,
    harness: saved.harness,
    model: saved.model,
    providerId: saved.providerId,
    reasoningLevel: saved.reasoningLevel,
    customHarnessId: saved.customHarnessId ?? "",
    apiProviderId: saved.apiProviderId ?? "",
  };
}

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

/**
 * 智能体创建助手控制器：对话、草稿、助手模型、目录/供应商/ACP 注册表加载、
 * 派生选项与创建提交。
 *
 * 页面只保留消息列表滚动与 JSX；对话与草稿都是页面局部状态，智能体列表
 * 只作为重名检查的服务端快照。
 */
export function useAgentBuilder() {
  const [agents, setAgents] = useState<Agent[]>([]);
  const [conversation, setConversation] = useState<BuilderConversationEntry[]>([]);
  const [draftInput, setDraftInput] = useState("");
  const [draft, setDraft] = useState<DraftForm>(defaultDraftForm);
  const [notes, setNotes] = useState<string[]>([]);
  const [pending, setPending] = useState(false);
  const [chatError, setChatError] = useState<string | null>(null);
  const [createError, setCreateError] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const [successAgent, setSuccessAgent] = useState<Agent | null>(null);

  const [assistantCatalog, setAssistantCatalog] =
    useState<HarnessModelCatalog | null>(null);
  const [assistantCatalogLoading, setAssistantCatalogLoading] = useState(true);
  const [assistantCatalogError, setAssistantCatalogError] = useState<
    string | null
  >(null);
  const [assistantHarness, setAssistantHarness] = useState<HarnessKind>(
    () =>
      readStored<SavedAssistantModel>(ASSISTANT_STORAGE_KEY)?.harness ??
      "zcode",
  );
  const [assistantCustomHarnessId, setAssistantCustomHarnessId] = useState(
    () =>
      readStored<SavedAssistantModel>(ASSISTANT_STORAGE_KEY)
        ?.customHarnessId ?? "",
  );
  const [assistantApiProviderId, setAssistantApiProviderId] = useState(
    () =>
      readStored<SavedAssistantModel>(ASSISTANT_STORAGE_KEY)?.apiProviderId ??
      "",
  );
  const [assistantModelKey, setAssistantModelKey] = useState(
    () =>
      readStored<SavedAssistantModel>(ASSISTANT_STORAGE_KEY)?.modelKey ?? "",
  );
  const [assistantReasoningLevel, setAssistantReasoningLevel] = useState(
    () =>
      readStored<SavedAssistantModel>(ASSISTANT_STORAGE_KEY)
        ?.reasoningLevel ?? "",
  );

  const [draftCatalog, setDraftCatalog] = useState<HarnessModelCatalog | null>(
    null,
  );
  const [draftCatalogLoading, setDraftCatalogLoading] = useState(true);
  const [draftCatalogError, setDraftCatalogError] = useState<string | null>(
    null,
  );
  /** 自定义 ACP agent 注册表；失败降级为空列表，创建时仍由服务端校验兜底。 */
  const [customHarnesses, setCustomHarnesses] = useState<CustomHarness[]>([]);
  const [providers, setProviders] = useState<ApiProvider[]>([]);

  useEffect(() => {
    let cancelled = false;
    void api.agents
      .list()
      .then((list) => {
        if (!cancelled) {
          setAgents(list);
        }
      })
      .catch((cause: unknown) => {
        if (!cancelled) {
          setChatError(errorMessage(cause));
        }
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    setAssistantCatalogError(null);

    // ACP 没有全局模型目录：模型由所选 agent 决定，不发目录请求。
    if (assistantHarness === "acp") {
      setAssistantCatalog(null);
      setAssistantCatalogLoading(false);
      return () => {
        cancelled = true;
      };
    }

    setAssistantCatalogLoading(true);
    void api.harnesses
      .models(assistantHarness)
      .then((catalog) => {
        if (!cancelled) {
          setAssistantCatalog(catalog);
        }
      })
      .catch((cause: unknown) => {
        if (!cancelled) {
          setAssistantCatalogError(errorMessage(cause));
        }
      })
      .finally(() => {
        if (!cancelled) {
          setAssistantCatalogLoading(false);
        }
      });

    return () => {
      cancelled = true;
    };
  }, [assistantHarness]);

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

  useEffect(() => {
    let cancelled = false;
    api.customHarnesses
      .list()
      .then((items) => {
        if (!cancelled) {
          setCustomHarnesses(items);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setCustomHarnesses([]);
        }
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    setDraftCatalogLoading(true);
    setDraftCatalogError(null);
    setDraftCatalog(null);

    // ACP 没有全局模型目录：候选来自所选注册表条目的探测结果，不发目录请求。
    if (draft.harness === "acp") {
      setDraftCatalogLoading(false);
      return () => {
        cancelled = true;
      };
    }

    void api.harnesses
      .models(draft.harness)
      .then((catalog) => {
        if (!cancelled) {
          setDraftCatalog(catalog);
        }
      })
      .catch((cause: unknown) => {
        if (!cancelled) {
          setDraftCatalogError(errorMessage(cause));
        }
      })
      .finally(() => {
        if (!cancelled) {
          setDraftCatalogLoading(false);
        }
      });

    return () => {
      cancelled = true;
    };
  }, [draft.harness]);

  // 记住上次助手 harness、模型与思考等级；目录刷新后失效的选项自动清空。
  useEffect(() => {
    writeStored(ASSISTANT_STORAGE_KEY, {
      modelKey: assistantModelKey,
      reasoningLevel: assistantReasoningLevel,
      harness: assistantHarness,
      customHarnessId: assistantCustomHarnessId,
      apiProviderId: assistantApiProviderId,
    });
  }, [
    assistantModelKey,
    assistantReasoningLevel,
    assistantHarness,
    assistantCustomHarnessId,
    assistantApiProviderId,
  ]);

  useEffect(() => {
    if (assistantCatalog === null || assistantModelKey === "") {
      return;
    }
    const model = assistantCatalog.models.find(
      (option) => option.key === assistantModelKey,
    );
    if (model === undefined) {
      setAssistantModelKey("");
      setAssistantReasoningLevel("");
      return;
    }
    if (
      assistantReasoningLevel !== "" &&
      !model.reasoningLevels.includes(assistantReasoningLevel)
    ) {
      setAssistantReasoningLevel("");
    }
  }, [assistantCatalog, assistantModelKey, assistantReasoningLevel]);

  const assistantGroups = useMemo(
    () => groupModels(assistantCatalog?.models ?? []),
    [assistantCatalog],
  );
  const assistantModel =
    assistantModelKey === ""
      ? null
      : (assistantCatalog?.models.find(
          (option) => option.key === assistantModelKey,
        ) ?? null);
  const assistantReasoningLevels = assistantModel?.reasoningLevels ?? [];
  const assistantModelConfig = useMemo<ModelConfig | null>(() => {
    if (assistantHarness === "acp") {
      return assistantApiProviderId === ""
        ? null
        : { apiProviderId: Number(assistantApiProviderId) };
    }
    if (assistantModel === null) {
      return null;
    }
    return {
      model: assistantModel.modelId,
      providerId: assistantModel.providerId,
      ...(assistantReasoningLevel === ""
        ? {}
        : { reasoningLevel: assistantReasoningLevel }),
    };
  }, [
    assistantHarness,
    assistantApiProviderId,
    assistantModel,
    assistantReasoningLevel,
  ]);

  const selectedDraftCustomHarness =
    draft.customHarnessId === ""
      ? undefined
      : customHarnesses.find(
          (item) => String(item.id) === draft.customHarnessId,
        );
  const draftAcpModels = useMemo(
    () => acpDraftModels(selectedDraftCustomHarness),
    [selectedDraftCustomHarness],
  );
  // 供应商三级联动：仅启用供应商可作候选；绑定后模型候选来自供应商 models。
  const draftProviderOptions = useMemo(
    () => resolveProviderOptions(providers),
    [providers],
  );
  const selectedDraftProvider = findProviderById(providers, draft.apiProviderId);
  const draftProviderBound =
    draft.harness === "acp" && selectedDraftProvider !== undefined;
  const draftProviderModels = useMemo<HarnessModelOption[]>(() => {
    if (!draftProviderBound) {
      return [];
    }
    return providerModelChoices(selectedDraftProvider).map((model) => ({
      key: `provider:${selectedDraftProvider?.id}:${model.id}`,
      // providerId 留空：acp 场景 draft.providerId 恒为空，selectedDraftModel 才能命中。
      providerId: "",
      providerName: selectedDraftProvider?.name ?? "",
      modelId: model.id,
      reasoningLevels: model.reasoningLevels,
      defaultReasoningLevel: null,
    }));
  }, [draftProviderBound, selectedDraftProvider]);
  // ACP 没有全局模型目录：候选来自所选注册表条目最近一次探测结果；
  // 绑定供应商时切换为供应商 models。
  const draftModels =
    draft.harness === "acp"
      ? draftProviderBound
        ? draftProviderModels
        : draftAcpModels
      : draftCatalog?.models;
  const effectiveDraftCatalogLoading =
    draft.harness === "acp" ? false : draftCatalogLoading;

  const draftGroups = useMemo(
    () => groupModels(draftModels ?? []),
    [draftModels],
  );
  const selectedDraftModel =
    draft.model === ""
      ? null
      : (draftModels?.find(
          (option) =>
            option.providerId === draft.providerId &&
            option.modelId === draft.model,
        ) ?? null);
  const isCustomDraftModel = draft.model !== "" && selectedDraftModel === null;
  const draftModelSelectValue =
    draft.model === "" ? "" : (selectedDraftModel?.key ?? CUSTOM_MODEL_VALUE);
  const customDraftModelLabel =
    draft.providerId === "" ? draft.model : `${draft.providerId} / ${draft.model}`;
  const draftReasoningLevels =
    draft.harness === "acp"
      ? draftProviderBound
        ? draft.model === ""
          ? []
          : providerReasoningChoices(selectedDraftProvider, draft.model)
        : acpDraftReasoningLevels(selectedDraftCustomHarness)
      : (selectedDraftModel?.reasoningLevels ?? []);
  const isCustomDraftReasoning =
    draft.reasoningLevel !== "" &&
    !draftReasoningLevels.includes(draft.reasoningLevel);
  const draftReasoningSelectValue =
    draft.reasoningLevel === ""
      ? ""
      : isCustomDraftReasoning
        ? CUSTOM_REASONING_VALUE
        : draft.reasoningLevel;
  const canChooseDraftReasoning =
    !effectiveDraftCatalogLoading &&
    (draft.harness === "acp"
      ? draftProviderBound
        ? draft.model !== "" && draftReasoningLevels.length > 0
        : draftReasoningLevels.length > 0
      : selectedDraftModel !== null && draftReasoningLevels.length > 0);

  const trimmedName = draft.name.trim();
  const nameTaken =
    trimmedName !== "" &&
    agents.some((agent) => agent.name === trimmedName);
  const isDraftComplete =
    trimmedName !== "" && draft.persona.trim() !== "" && !nameTaken;
  const canCreate = isDraftComplete && !creating;

  const draftModelHints: string[] = [];
  if (draft.harness === "acp") {
    if (selectedDraftCustomHarness === undefined) {
      draftModelHints.push(
        "选择自定义 ACP agent 后，下拉展示其最近一次探测的模型。",
      );
    } else if (draftAcpModels.length === 0) {
      draftModelHints.push(
        "该 ACP agent 尚未探测到模型；留空使用 agent 默认模型。",
      );
    } else {
      draftModelHints.push(
        `共 ${draftAcpModels.length} 个已探测模型；留空使用 agent 默认模型。`,
      );
    }
  } else if (effectiveDraftCatalogLoading) {
    draftModelHints.push("正在读取 harness 模型列表…");
  } else if (draftCatalogError !== null) {
    draftModelHints.push(draftCatalogError);
  } else if (draftCatalog?.available === true) {
    draftModelHints.push(
      `共 ${draftCatalog.models.length} 个可用模型；留空使用 harness 默认模型。`,
    );
    if (draftCatalog.message !== null) {
      draftModelHints.push(draftCatalog.message);
    }
  } else if (draftCatalog?.available === false && draftCatalog.message !== null) {
    draftModelHints.push(draftCatalog.message);
  }
  if (isCustomDraftModel && !effectiveDraftCatalogLoading) {
    draftModelHints.push("当前模型不在 harness 列表中，可直接切换或保留。");
  }

  const draftReasoningHints: string[] = [];
  if (draft.harness === "acp") {
    if (selectedDraftCustomHarness === undefined) {
      draftReasoningHints.push(
        "选择自定义 ACP agent 后，可从其宣告的思考等级中选择。",
      );
    } else if (draftReasoningLevels.length === 0) {
      draftReasoningHints.push(
        "该 agent 未宣告思考等级，运行时使用 agent 默认推理能力。",
      );
    } else {
      draftReasoningHints.push(
        "思考等级经 session/set_config_option 下发，与模型选择相互独立。",
      );
    }
  } else if (effectiveDraftCatalogLoading) {
    draftReasoningHints.push("正在读取模型的思考等级…");
  } else if (draft.model === "") {
    draftReasoningHints.push("选择模型后可选择思考等级。");
  } else if (selectedDraftModel === null) {
    draftReasoningHints.push(
      draft.reasoningLevel === ""
        ? "当前模型不在 harness 列表中，无法列出思考等级。"
        : "当前模型不在 harness 列表中，已保留原有思考等级。",
    );
  } else if (draftReasoningLevels.length === 0) {
    draftReasoningHints.push("该模型未声明可选思考等级，使用模型默认。");
  } else {
    draftReasoningHints.push(
      selectedDraftModel.defaultReasoningLevel === null
        ? "留空使用模型默认思考等级。"
        : `留空使用模型默认思考等级（${selectedDraftModel.defaultReasoningLevel}）。`,
    );
  }
  if (isCustomDraftReasoning && !effectiveDraftCatalogLoading) {
    draftReasoningHints.push("当前思考等级不在列表中，保存时会保留。");
  }

  const applyDraft = (next: AgentDraft): void => {
    setDraft((current) => {
      // 助手没给模型时沿用当前草稿（即上次创建的选择），换 harness 才清空。
      const keepModel = next.modelConfig === null && next.harness === current.harness;
      // 注册表条目是本机选择，助手不可能知道：沿用同一个 acp harness 时保留。
      const keepCustomHarness =
        next.harness === "acp" && current.harness === "acp";
      return {
        name: next.name,
        persona: next.persona,
        harness: next.harness,
        customHarnessId: keepCustomHarness ? current.customHarnessId : "",
        // 供应商绑定同样是本机选择：沿用同一个 acp harness 时保留。
        apiProviderId: keepCustomHarness ? current.apiProviderId : "",
        model:
          next.modelConfig?.model ?? (keepModel ? current.model : ""),
        providerId:
          typeof next.modelConfig?.providerId === "string"
            ? next.modelConfig.providerId
            : keepModel
              ? current.providerId
              : "",
        reasoningLevel:
          typeof next.modelConfig?.reasoningLevel === "string"
            ? next.modelConfig.reasoningLevel
            : keepModel
              ? current.reasoningLevel
              : "",
      };
    });
  };

  const send = async (raw: string): Promise<void> => {
    const content = raw.trim();
    if (content === "" || pending) {
      return;
    }

    const nextConversation: BuilderConversationEntry[] = [
      ...conversation,
      { role: "user", content },
    ];

    setConversation(nextConversation);
    setDraftInput("");
    setPending(true);
    setChatError(null);
    setSuccessAgent(null);

    try {
      const response = await api.agentBuilder.chat({
        // 运行详情只存在于页面状态，不进入请求体。
        messages: nextConversation.map(({ role, content }) => ({
          role,
          content,
        })),
        assistantModelConfig,
        assistantHarness,
        assistantCustomHarnessId:
          assistantHarness === "acp" && assistantCustomHarnessId !== ""
            ? Number(assistantCustomHarnessId)
            : null,
      });
      setConversation([
        ...nextConversation,
        {
          role: "assistant",
          content:
            response.reply !== ""
              ? response.reply
              : "已更新右侧草稿，请确认或继续补充要求。",
          run: response.run,
        },
      ]);
      if (response.draft !== null) {
        applyDraft(response.draft);
      }
      setNotes(response.notes);
    } catch (cause) {
      setChatError(errorMessage(cause));
    } finally {
      setPending(false);
    }
  };

  const submit = (event: FormEvent<HTMLFormElement>): void => {
    event.preventDefault();
    void send(draftInput);
  };

  const handleComposerKeyDown = (
    event: KeyboardEvent<HTMLTextAreaElement>,
  ): void => {
    if (
      event.key !== "Enter" ||
      event.shiftKey ||
      event.nativeEvent.isComposing
    ) {
      return;
    }
    event.preventDefault();
    void send(draftInput);
  };

  const changeAssistantModel = (value: string): void => {
    if (value === "") {
      setAssistantModelKey("");
      setAssistantReasoningLevel("");
      return;
    }
    if (assistantCatalog?.models.some((option) => option.key === value)) {
      setAssistantModelKey(value);
      setAssistantReasoningLevel("");
    }
  };

  const changeAssistantHarness = (value: string): void => {
    const harness = value as HarnessKind;
    if (harness === assistantHarness) {
      return;
    }
    setAssistantHarness(harness);
    setAssistantModelKey("");
    setAssistantReasoningLevel("");
    if (harness !== "acp") {
      setAssistantCustomHarnessId("");
      setAssistantApiProviderId("");
    }
  };

  const changeAssistantCustomHarness = (value: string): void => {
    setAssistantCustomHarnessId(value);
  };

  const changeAssistantApiProvider = (value: string): void => {
    setAssistantApiProviderId(value);
  };

  const changeDraftHarness = (harness: HarnessKind): void => {
    setDraft((current) => ({
      ...current,
      harness,
      model: "",
      providerId: "",
      reasoningLevel: "",
      customHarnessId: "",
      apiProviderId: "",
    }));
    setSuccessAgent(null);
  };

  const changeDraftCustomHarness = (value: string): void => {
    setDraft((current) => ({ ...current, customHarnessId: value }));
  };

  // 切换/清空供应商：模型与思考等级随候选变化清空。
  const changeDraftApiProvider = (value: string): void => {
    if (value === CUSTOM_PROVIDER_VALUE) {
      return;
    }
    setDraft((current) => ({ ...current, ...nextProviderSelection(value) }));
  };

  const changeDraftModel = (value: string): void => {
    if (value === CUSTOM_MODEL_VALUE) {
      return;
    }
    if (value === "") {
      setDraft((current) => ({
        ...current,
        model: "",
        providerId: "",
        // ACP 思考等级与模型无关，切模型时保留；内置 harness 的等级属于模型。
        reasoningLevel:
          current.harness === "acp" ? current.reasoningLevel : "",
      }));
      return;
    }

    const option = draftModels?.find((item) => item.key === value);
    if (option !== undefined) {
      setDraft((current) => ({
        ...current,
        model: option.modelId,
        providerId: option.providerId,
        reasoningLevel:
          current.harness === "acp" ? current.reasoningLevel : "",
      }));
    }
  };

  const changeDraftReasoningLevel = (value: string): void => {
    if (value === CUSTOM_REASONING_VALUE) {
      return;
    }
    setDraft((current) => ({ ...current, reasoningLevel: value }));
  };

  const resetDraft = (): void => {
    setDraft(defaultDraftForm());
    setNotes([]);
    setCreateError(null);
    setSuccessAgent(null);
  };

  const createAgent = async (): Promise<void> => {
    if (!canCreate) {
      return;
    }
    if (
      draft.harness === "acp" &&
      selectedDraftCustomHarness === undefined
    ) {
      setCreateError("harness 为 acp 时必须选择一个自定义 ACP agent");
      return;
    }

    setCreating(true);
    setCreateError(null);
    setSuccessAgent(null);

    const apiProviderId =
      draft.harness === "acp" && draft.apiProviderId !== ""
        ? Number(draft.apiProviderId)
        : null;
    const hasModelConfig =
      draft.model !== "" ||
      draft.providerId !== "" ||
      draft.reasoningLevel !== "" ||
      apiProviderId !== null;
    const modelConfig: ModelConfig | null = hasModelConfig
      ? {
          ...(draft.model === "" ? {} : { model: draft.model }),
          ...(draft.providerId === "" ? {} : { providerId: draft.providerId }),
          ...(draft.reasoningLevel === ""
            ? {}
            : { reasoningLevel: draft.reasoningLevel }),
          ...(apiProviderId === null ? {} : { apiProviderId }),
        }
      : null;

    try {
      const created = await api.agents.create({
        name: trimmedName,
        persona: draft.persona.trim(),
        harness: draft.harness,
        modelConfig,
        ...(draft.harness === "acp" &&
        selectedDraftCustomHarness !== undefined
          ? { customHarnessId: selectedDraftCustomHarness.id }
          : {}),
      });
      setAgents((previous) => [...previous, created]);
      setSuccessAgent(created);
      writeStored(LAST_CREATED_STORAGE_KEY, {
        harness: draft.harness,
        model: draft.model,
        providerId: draft.providerId,
        reasoningLevel: draft.reasoningLevel,
        customHarnessId: draft.customHarnessId,
        apiProviderId: draft.apiProviderId,
      });
      setDraft(defaultDraftForm());
      setNotes([]);
    } catch (cause) {
      setCreateError(errorMessage(cause));
    } finally {
      setCreating(false);
    }
  };

  return {
    agents,
    conversation,
    draftInput,
    setDraftInput,
    draft,
    setDraft,
    notes,
    pending,
    chatError,
    createError,
    creating,
    successAgent,
    assistantCatalog,
    assistantCatalogLoading,
    assistantCatalogError,
    assistantHarness,
    assistantCustomHarnessId,
    assistantApiProviderId,
    changeAssistantHarness,
    changeAssistantCustomHarness,
    changeAssistantApiProvider,
    assistantModelKey,
    setAssistantModelKey,
    assistantReasoningLevel,
    setAssistantReasoningLevel,
    draftCatalog,
    draftCatalogLoading,
    draftCatalogError,
    customHarnesses,
    providers,
    assistantGroups,
    assistantModel,
    assistantReasoningLevels,
    assistantModelConfig,
    selectedDraftCustomHarness,
    draftAcpModels,
    draftProviderOptions,
    selectedDraftProvider,
    draftProviderBound,
    draftProviderModels,
    draftModels,
    effectiveDraftCatalogLoading,
    draftGroups,
    selectedDraftModel,
    isCustomDraftModel,
    draftModelSelectValue,
    customDraftModelLabel,
    draftReasoningLevels,
    isCustomDraftReasoning,
    draftReasoningSelectValue,
    canChooseDraftReasoning,
    trimmedName,
    nameTaken,
    isDraftComplete,
    canCreate,
    draftModelHints,
    draftReasoningHints,
    applyDraft,
    send,
    submit,
    handleComposerKeyDown,
    changeAssistantModel,
    changeDraftHarness,
    changeDraftCustomHarness,
    changeDraftApiProvider,
    changeDraftModel,
    changeDraftReasoningLevel,
    resetDraft,
    createAgent,
  };
}

/** 创建助手控制器：页面接收 useAgentBuilder 的完整返回。 */
export type AgentBuilderController = ReturnType<typeof useAgentBuilder>;
