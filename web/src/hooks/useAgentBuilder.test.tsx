// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import type { KeyboardEvent as ReactKeyboardEvent } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  Agent,
  CustomHarness,
  HarnessModelCatalog,
  HarnessModelOption,
} from "@moon/shared";
import { useAgentBuilder } from "./useAgentBuilder";

const apiMock = vi.hoisted(() => ({
  agentsList: vi.fn(),
  agentsCreate: vi.fn(),
  harnessModels: vi.fn(),
  providersList: vi.fn(),
  customList: vi.fn(),
  builderChat: vi.fn(),
}));

vi.mock("../api/client", () => ({
  api: {
    agents: { list: apiMock.agentsList, create: apiMock.agentsCreate },
    apiProviders: { list: apiMock.providersList },
    customHarnesses: { list: apiMock.customList },
    harnesses: { models: apiMock.harnessModels },
    agentBuilder: { chat: apiMock.builderChat },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

const ASSISTANT_STORAGE_KEY = "moon.agentBuilder.assistant";
const LAST_CREATED_STORAGE_KEY = "moon.agentBuilder.lastCreated";

type Controller = ReturnType<typeof useAgentBuilder>;

function agent(overrides: Partial<Agent> = {}): Agent {
  return {
    id: 2,
    name: "小助手",
    persona: "回答并给出结论。",
    harness: "fake",
    customHarnessId: null,
    workspaceDir: null,
    modelConfig: null,
    builtinRole: null,
    createdAt: 1,
    ...overrides,
  };
}

function customHarness(overrides: Partial<CustomHarness> = {}): CustomHarness {
  return {
    id: 5,
    name: "Claude ACP",
    command: "claude",
    args: [],
    env: {},
    createdAt: 1,
    agentCount: 0,
    capabilities: null,
    probedAt: null,
    probeError: null,
    probeFailedAt: null,
    authMethods: [],
    providerBridge: null,
    ...overrides,
  };
}

function modelOption(
  overrides: Partial<HarnessModelOption> = {},
): HarnessModelOption {
  return {
    key: "zcode:gpt-5",
    providerId: "openai",
    providerName: "OpenAI",
    modelId: "gpt-5",
    reasoningLevels: [],
    defaultReasoningLevel: null,
    ...overrides,
  };
}

function catalog(models: HarnessModelOption[] = []): HarnessModelCatalog {
  return { harness: "zcode", available: true, models, message: null };
}

/** 等待助手目录与草稿目录的挂载加载结束，避免状态更新落在 act 之外。 */
async function waitForLoads(result: { current: Controller }): Promise<void> {
  await waitFor(() => {
    expect(result.current.assistantCatalogLoading).toBe(false);
    expect(result.current.draftCatalogLoading).toBe(false);
  });
}

/** 构造多行输入框的键盘事件，只提供 handleComposerKeyDown 读取的字段。 */
function composerKey(
  init: { shiftKey?: boolean; isComposing?: boolean } = {},
): ReactKeyboardEvent<HTMLTextAreaElement> {
  return {
    key: "Enter",
    shiftKey: init.shiftKey ?? false,
    nativeEvent: { isComposing: init.isComposing ?? false },
    preventDefault: vi.fn(),
  } as unknown as ReactKeyboardEvent<HTMLTextAreaElement>;
}

beforeEach(() => {
  window.localStorage.clear();
  apiMock.agentsList.mockReset().mockResolvedValue([]);
  apiMock.agentsCreate.mockReset();
  apiMock.harnessModels.mockReset().mockResolvedValue(catalog());
  apiMock.providersList.mockReset().mockResolvedValue([]);
  apiMock.customList.mockReset().mockResolvedValue([]);
  apiMock.builderChat.mockReset();
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("useAgentBuilder send", () => {
  it("无本机记忆时助手和新草稿默认使用 Moder", async () => {
    const { result } = renderHook(() => useAgentBuilder());
    await waitForLoads(result);

    expect(result.current.assistantHarness).toBe("moder");
    expect(result.current.draft.harness).toBe("moder");
    expect(apiMock.harnessModels).toHaveBeenCalledWith("moder");
  });

  it("追加用户与助手消息、清空输入，并合并助手草稿时保留本机选择", async () => {
    const run = {
      status: "completed" as const,
      model: "zcode-model",
      durationMs: 12,
      tokenCount: 3,
      toolCallCount: 1,
      contextSize: null,
    };
    apiMock.harnessModels.mockResolvedValue(
      catalog([modelOption({ reasoningLevels: ["high"] })]),
    );
    apiMock.builderChat.mockResolvedValue({
      reply: "已整理",
      draft: {
        name: "评审员",
        persona: "严格评审",
        harness: "acp",
        modelConfig: null,
      },
      notes: ["名称可用"],
      run,
    });
    const { result } = renderHook(() => useAgentBuilder());
    await waitForLoads(result);

    act(() => result.current.changeAssistantModel("zcode:gpt-5"));
    act(() => result.current.setAssistantReasoningLevel("high"));
    act(() =>
      result.current.setDraft({
        name: "",
        persona: "",
        harness: "acp",
        model: "keep-model",
        providerId: "keep-provider",
        reasoningLevel: "high",
        customHarnessId: "5",
        apiProviderId: "7",
      }),
    );

    await act(async () => {
      await result.current.send("  帮我做一个评审员  ");
    });

    expect(apiMock.builderChat).toHaveBeenCalledWith({
      messages: [{ role: "user", content: "帮我做一个评审员" }],
      assistantModelConfig: {
        model: "gpt-5",
        providerId: "openai",
        reasoningLevel: "high",
      },
      assistantHarness: "moder",
      assistantCustomHarnessId: null,
    });
    expect(result.current.conversation).toHaveLength(2);
    expect(result.current.conversation[0]).toEqual({
      role: "user",
      content: "帮我做一个评审员",
    });
    expect(result.current.conversation[1]).toMatchObject({
      role: "assistant",
      content: "已整理",
      run,
    });
    expect(result.current.draftInput).toBe("");
    expect(result.current.pending).toBe(false);
    expect(result.current.notes).toEqual(["名称可用"]);
    expect(result.current.draft).toEqual({
      name: "评审员",
      persona: "严格评审",
      harness: "acp",
      model: "keep-model",
      providerId: "keep-provider",
      reasoningLevel: "high",
      customHarnessId: "5",
      apiProviderId: "7",
    });
  });

  it("请求失败时写入 chatError 并复位 pending", async () => {
    apiMock.builderChat.mockRejectedValue(new Error("助手服务不可用"));
    const { result } = renderHook(() => useAgentBuilder());
    await waitForLoads(result);

    await act(async () => {
      await result.current.send("你好");
    });

    expect(result.current.chatError).toBe("助手服务不可用");
    expect(result.current.pending).toBe(false);
    expect(result.current.conversation).toEqual([
      { role: "user", content: "你好" },
    ]);
  });

  it("助手回复为空时使用兜底文案", async () => {
    apiMock.builderChat.mockResolvedValue({
      reply: "",
      draft: null,
      notes: [],
    });
    const { result } = renderHook(() => useAgentBuilder());
    await waitForLoads(result);

    await act(async () => {
      await result.current.send("你好");
    });

    expect(result.current.conversation[1].content).toBe(
      "已更新右侧草稿，请确认或继续补充要求。",
    );
  });
});

describe("useAgentBuilder handleComposerKeyDown", () => {
  it("仅 Enter 发送，Shift+Enter 与输入法组合键不发送", async () => {
    apiMock.builderChat.mockResolvedValue({
      reply: "收到",
      draft: null,
      notes: [],
    });
    const { result } = renderHook(() => useAgentBuilder());
    await waitForLoads(result);
    act(() => result.current.setDraftInput("你好"));

    const shift = composerKey({ shiftKey: true });
    act(() => result.current.handleComposerKeyDown(shift));
    const composing = composerKey({ isComposing: true });
    act(() => result.current.handleComposerKeyDown(composing));
    expect(shift.preventDefault).not.toHaveBeenCalled();
    expect(composing.preventDefault).not.toHaveBeenCalled();
    expect(apiMock.builderChat).not.toHaveBeenCalled();

    const enter = composerKey();
    act(() => result.current.handleComposerKeyDown(enter));
    expect(enter.preventDefault).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(result.current.pending).toBe(false));
    expect(apiMock.builderChat).toHaveBeenCalledTimes(1);
    expect(result.current.conversation).toHaveLength(2);
  });
});

describe("useAgentBuilder changeDraftHarness", () => {
  it("切换 harness 时清空模型、供应商与注册表选择", async () => {
    const { result } = renderHook(() => useAgentBuilder());
    await waitForLoads(result);

    act(() =>
      result.current.setDraft({
        name: "评审员",
        persona: "严格评审",
        harness: "acp",
        model: "acp-model",
        providerId: "acp",
        reasoningLevel: "high",
        customHarnessId: "5",
        apiProviderId: "7",
      }),
    );

    act(() => result.current.changeDraftHarness("zcode"));

    expect(result.current.draft).toEqual({
      name: "评审员",
      persona: "严格评审",
      harness: "zcode",
      model: "",
      providerId: "",
      reasoningLevel: "",
      customHarnessId: "",
      apiProviderId: "",
    });
  });
});

describe("useAgentBuilder resetDraft", () => {
  it("恢复默认草稿并清空 notes", async () => {
    apiMock.builderChat.mockResolvedValue({
      reply: "已整理",
      draft: null,
      notes: ["名称可用"],
    });
    const { result } = renderHook(() => useAgentBuilder());
    await waitForLoads(result);

    act(() =>
      result.current.setDraft({
        name: "评审员",
        persona: "严格评审",
        harness: "acp",
        model: "acp-model",
        providerId: "acp",
        reasoningLevel: "high",
        customHarnessId: "5",
        apiProviderId: "7",
      }),
    );
    await act(async () => {
      await result.current.send("你好");
    });
    expect(result.current.notes).toEqual(["名称可用"]);

    act(() => result.current.resetDraft());

    expect(result.current.draft).toEqual({
      name: "",
      persona: "",
      harness: "moder",
      model: "",
      providerId: "",
      reasoningLevel: "",
      customHarnessId: "",
      apiProviderId: "",
    });
    expect(result.current.notes).toEqual([]);
  });
});

describe("useAgentBuilder applyDraft", () => {
  it("同 harness 且无模型时保留当前选择，换 harness 时清空", async () => {
    const { result } = renderHook(() => useAgentBuilder());
    await waitForLoads(result);

    act(() =>
      result.current.setDraft({
        name: "",
        persona: "",
        harness: "acp",
        model: "keep-model",
        providerId: "keep-provider",
        reasoningLevel: "high",
        customHarnessId: "5",
        apiProviderId: "7",
      }),
    );

    act(() =>
      result.current.applyDraft({
        name: "评审员",
        persona: "严格评审",
        harness: "acp",
        modelConfig: null,
      }),
    );
    expect(result.current.draft).toEqual({
      name: "评审员",
      persona: "严格评审",
      harness: "acp",
      model: "keep-model",
      providerId: "keep-provider",
      reasoningLevel: "high",
      customHarnessId: "5",
      apiProviderId: "7",
    });

    act(() =>
      result.current.applyDraft({
        name: "规划师",
        persona: "拆解任务",
        harness: "zcode",
        modelConfig: {
          model: "gpt-5",
          providerId: "openai",
          reasoningLevel: "low",
        },
      }),
    );
    expect(result.current.draft).toEqual({
      name: "规划师",
      persona: "拆解任务",
      harness: "zcode",
      model: "gpt-5",
      providerId: "openai",
      reasoningLevel: "low",
      customHarnessId: "",
      apiProviderId: "",
    });
  });

  it("换 harness 且助手未给模型时清空模型、供应商与思考等级", async () => {
    const { result } = renderHook(() => useAgentBuilder());
    await waitForLoads(result);

    act(() =>
      result.current.setDraft({
        name: "",
        persona: "",
        harness: "acp",
        model: "keep-model",
        providerId: "keep-provider",
        reasoningLevel: "high",
        customHarnessId: "5",
        apiProviderId: "7",
      }),
    );

    act(() =>
      result.current.applyDraft({
        name: "评审员",
        persona: "严格评审",
        harness: "zcode",
        modelConfig: null,
      }),
    );

    expect(result.current.draft).toEqual({
      name: "评审员",
      persona: "严格评审",
      harness: "zcode",
      model: "",
      providerId: "",
      reasoningLevel: "",
      customHarnessId: "",
      apiProviderId: "",
    });
  });
});

describe("useAgentBuilder createAgent", () => {
  it("成功时提交裁剪后 payload、追加列表并持久化 last-created", async () => {
    const created = agent({
      id: 42,
      name: "评审员",
      persona: "严格评审",
      harness: "acp",
      customHarnessId: 5,
      modelConfig: { model: "acp-model", apiProviderId: 7 },
    });
    apiMock.customList.mockResolvedValue([customHarness({ id: 5 })]);
    apiMock.agentsCreate.mockResolvedValue(created);
    const { result } = renderHook(() => useAgentBuilder());
    await waitFor(() => expect(result.current.customHarnesses).toHaveLength(1));
    await waitForLoads(result);

    act(() =>
      result.current.setDraft({
        name: "  评审员  ",
        persona: "  严格评审  ",
        harness: "acp",
        model: "acp-model",
        providerId: "",
        reasoningLevel: "",
        customHarnessId: "5",
        apiProviderId: "7",
      }),
    );
    expect(result.current.canCreate).toBe(true);

    await act(async () => {
      await result.current.createAgent();
    });

    expect(apiMock.agentsCreate).toHaveBeenCalledWith({
      name: "评审员",
      persona: "严格评审",
      harness: "acp",
      modelConfig: { model: "acp-model", apiProviderId: 7 },
      customHarnessId: 5,
    });
    expect(result.current.agents).toEqual([created]);
    expect(result.current.successAgent).toEqual(created);
    expect(
      JSON.parse(
        window.localStorage.getItem(LAST_CREATED_STORAGE_KEY) ?? "null",
      ),
    ).toEqual({
      harness: "acp",
      model: "acp-model",
      providerId: "",
      reasoningLevel: "",
      customHarnessId: "5",
      apiProviderId: "7",
    });
    expect(result.current.draft.name).toBe("");
    expect(result.current.draft.persona).toBe("");
    expect(result.current.draft.harness).toBe("acp");
    expect(result.current.draft.model).toBe("acp-model");
    expect(result.current.draft.customHarnessId).toBe("5");
    expect(result.current.draft.apiProviderId).toBe("7");
    expect(result.current.notes).toEqual([]);
    expect(result.current.creating).toBe(false);
  });

  it("内置 harness 提交非空 providerId 与思考等级", async () => {
    const created = agent({
      id: 43,
      name: "规划师",
      persona: "拆解任务",
      harness: "zcode",
      modelConfig: {
        model: "gpt-5",
        providerId: "openai",
        reasoningLevel: "high",
      },
    });
    apiMock.agentsCreate.mockResolvedValue(created);
    const { result } = renderHook(() => useAgentBuilder());
    await waitForLoads(result);

    act(() =>
      result.current.setDraft({
        name: "规划师",
        persona: "拆解任务",
        harness: "zcode",
        model: "gpt-5",
        providerId: "openai",
        reasoningLevel: "high",
        customHarnessId: "",
        apiProviderId: "",
      }),
    );

    await act(async () => {
      await result.current.createAgent();
    });

    expect(apiMock.agentsCreate).toHaveBeenCalledWith({
      name: "规划师",
      persona: "拆解任务",
      harness: "zcode",
      modelConfig: {
        model: "gpt-5",
        providerId: "openai",
        reasoningLevel: "high",
      },
    });
    expect(result.current.successAgent).toEqual(created);
  });

  it("ACP 未选注册表条目时报错且不调用创建", async () => {
    const { result } = renderHook(() => useAgentBuilder());
    await waitForLoads(result);

    act(() =>
      result.current.setDraft({
        name: "评审员",
        persona: "严格评审",
        harness: "acp",
        model: "",
        providerId: "",
        reasoningLevel: "",
        customHarnessId: "",
        apiProviderId: "",
      }),
    );

    await act(async () => {
      await result.current.createAgent();
    });

    expect(result.current.createError).toBe(
      "harness 为 acp 时必须选择一个自定义 ACP agent",
    );
    expect(apiMock.agentsCreate).not.toHaveBeenCalled();
    expect(result.current.creating).toBe(false);
  });

  it("创建失败时写入 createError 且保留草稿", async () => {
    apiMock.agentsCreate.mockRejectedValue(new Error("名称已存在"));
    const { result } = renderHook(() => useAgentBuilder());
    await waitForLoads(result);

    act(() =>
      result.current.setDraft({
        name: "评审员",
        persona: "严格评审",
        harness: "moder",
        model: "",
        providerId: "",
        reasoningLevel: "",
        customHarnessId: "",
        apiProviderId: "",
      }),
    );

    await act(async () => {
      await result.current.createAgent();
    });

    expect(result.current.createError).toBe("名称已存在");
    expect(result.current.successAgent).toBeNull();
    expect(result.current.draft.name).toBe("评审员");
    expect(result.current.creating).toBe(false);
  });
});

describe("useAgentBuilder changeDraftModel", () => {
  it("内置 harness 切换模型后清空思考等级", async () => {
    apiMock.harnessModels.mockResolvedValue(
      catalog([
        modelOption({
          key: "m1",
          providerId: "openai",
          modelId: "gpt-5",
          reasoningLevels: ["low", "high"],
        }),
      ]),
    );
    const { result } = renderHook(() => useAgentBuilder());
    await waitForLoads(result);

    act(() =>
      result.current.setDraft({
        name: "",
        persona: "",
        harness: "moder",
        model: "",
        providerId: "",
        reasoningLevel: "high",
        customHarnessId: "",
        apiProviderId: "",
      }),
    );
    act(() => result.current.changeDraftModel("m1"));

    expect(result.current.draft.model).toBe("gpt-5");
    expect(result.current.draft.providerId).toBe("openai");
    expect(result.current.draft.reasoningLevel).toBe("");
  });

  it("ACP 切换模型后保留思考等级", async () => {
    apiMock.customList.mockResolvedValue([
      customHarness({
        id: 5,
        capabilities: {
          models: [{ value: "acp-model", name: "ACP Model" }],
          currentModelId: null,
          modes: [],
          currentModeId: null,
          configOptions: [],
          loadSession: false,
          nativeSystemPrompt: false,
          authMethods: [],
        },
      }),
    ]);
    const { result } = renderHook(() => useAgentBuilder());
    await waitFor(() => expect(result.current.customHarnesses).toHaveLength(1));
    await waitForLoads(result);

    act(() =>
      result.current.setDraft({
        name: "",
        persona: "",
        harness: "acp",
        model: "",
        providerId: "",
        reasoningLevel: "high",
        customHarnessId: "5",
        apiProviderId: "",
      }),
    );
    act(() => result.current.changeDraftModel("acp:5:acp-model"));

    expect(result.current.draft.model).toBe("acp-model");
    expect(result.current.draft.providerId).toBe("acp");
    expect(result.current.draft.reasoningLevel).toBe("high");
  });
});

describe("useAgentBuilder changeAssistantModel", () => {
  it("仅接受目录中的模型，并在切换时清空思考等级", async () => {
    apiMock.harnessModels.mockResolvedValue(
      catalog([modelOption({ reasoningLevels: ["high"] })]),
    );
    const { result } = renderHook(() => useAgentBuilder());
    await waitForLoads(result);

    act(() => result.current.changeAssistantModel("not-in-catalog"));
    expect(result.current.assistantModelKey).toBe("");

    act(() => result.current.changeAssistantModel("zcode:gpt-5"));
    expect(result.current.assistantModelKey).toBe("zcode:gpt-5");
    act(() => result.current.setAssistantReasoningLevel("high"));
    expect(result.current.assistantReasoningLevel).toBe("high");
    expect(result.current.assistantModelConfig).toEqual({
      model: "gpt-5",
      providerId: "openai",
      reasoningLevel: "high",
    });

    act(() => result.current.changeAssistantModel("zcode:gpt-5"));
    expect(result.current.assistantReasoningLevel).toBe("");
    expect(result.current.assistantModelConfig).toEqual({
      model: "gpt-5",
      providerId: "openai",
    });
  });

  it("目录刷新后失效的助手模型与思考等级被清空", async () => {
    window.localStorage.setItem(
      ASSISTANT_STORAGE_KEY,
      JSON.stringify({ modelKey: "gone-model", reasoningLevel: "high" }),
    );
    apiMock.harnessModels.mockResolvedValue(catalog([]));
    const { result } = renderHook(() => useAgentBuilder());

    await waitFor(() => {
      expect(result.current.assistantCatalogLoading).toBe(false);
      expect(result.current.assistantModelKey).toBe("");
      expect(result.current.assistantReasoningLevel).toBe("");
    });
    expect(
      JSON.parse(
        window.localStorage.getItem(ASSISTANT_STORAGE_KEY) ?? "null",
      ),
    ).toEqual({
      modelKey: "",
      reasoningLevel: "",
      harness: "moder",
      customHarnessId: "",
      apiProviderId: "",
    });
  });

  it("切换助手 harness 会重载对应目录并随请求提交", async () => {
    const codexCatalog = catalog([modelOption({ key: "codex:gpt-5" })]);
    codexCatalog.harness = "codex";
    apiMock.harnessModels.mockImplementation((harness: string) =>
      Promise.resolve(harness === "codex" ? codexCatalog : catalog()),
    );

    const { result } = renderHook(() => useAgentBuilder());
    await waitForLoads(result);
    expect(apiMock.harnessModels).toHaveBeenCalledWith("moder");

    act(() => result.current.changeAssistantHarness("codex"));
    await waitFor(() => {
      expect(apiMock.harnessModels).toHaveBeenCalledWith("codex");
      expect(result.current.assistantCatalog?.harness).toBe("codex");
    });

    apiMock.builderChat.mockResolvedValue({
      reply: "已整理",
      draft: null,
      notes: [],
      run: {
        status: "completed",
        model: null,
        durationMs: 1,
        tokenCount: null,
        toolCallCount: null,
        contextSize: null,
      },
    });
    await act(async () => {
      await result.current.send("做一个评审员");
    });

    expect(apiMock.builderChat).toHaveBeenCalledWith(
      expect.objectContaining({
        assistantHarness: "codex",
        assistantCustomHarnessId: null,
      }),
    );
  });

  it("ACP 助手不加载模型目录并提交注册表条目与供应商", async () => {
    apiMock.customList.mockResolvedValue([customHarness({ id: 5 })]);
    const { result } = renderHook(() => useAgentBuilder());
    await waitForLoads(result);

    act(() => result.current.changeAssistantHarness("acp"));
    await waitFor(() => {
      expect(result.current.assistantHarness).toBe("acp");
      expect(result.current.assistantCatalog).toBeNull();
    });
    expect(apiMock.harnessModels).not.toHaveBeenCalledWith("acp");

    act(() => result.current.changeAssistantCustomHarness("5"));
    act(() => result.current.changeAssistantApiProvider("7"));
    expect(result.current.assistantModelConfig).toEqual({ apiProviderId: 7 });

    apiMock.builderChat.mockResolvedValue({
      reply: "已整理",
      draft: null,
      notes: [],
      run: {
        status: "completed",
        model: null,
        durationMs: 1,
        tokenCount: null,
        toolCallCount: null,
        contextSize: null,
      },
    });
    await act(async () => {
      await result.current.send("做一个评审员");
    });

    expect(apiMock.builderChat).toHaveBeenCalledWith(
      expect.objectContaining({
        assistantHarness: "acp",
        assistantCustomHarnessId: 5,
        assistantModelConfig: { apiProviderId: 7 },
      }),
    );
  });
});
