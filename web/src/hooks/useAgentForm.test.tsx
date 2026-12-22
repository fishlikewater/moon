// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import type { FormEvent } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent, CustomHarness, ModelConfig } from "@moon/shared";
import { EMPTY_FORM, useAgentForm } from "./useAgentForm";

const apiMock = vi.hoisted(() => ({
  agentsCreate: vi.fn(),
  agentsUpdate: vi.fn(),
  providersList: vi.fn(),
  customList: vi.fn(),
  customProbe: vi.fn(),
  harnessModels: vi.fn(),
}));

vi.mock("../api/client", () => ({
  api: {
    agents: { create: apiMock.agentsCreate, update: apiMock.agentsUpdate },
    apiProviders: { list: apiMock.providersList },
    customHarnesses: { list: apiMock.customList, probe: apiMock.customProbe },
    harnesses: { models: apiMock.harnessModels },
    // AcpHarnessRegistry 在模块作用域读取该默认加载器；hook 测试不渲染该组件。
    acpRegistry: { list: vi.fn() },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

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

function submitEvent(): FormEvent<HTMLFormElement> {
  return { preventDefault() {} } as FormEvent<HTMLFormElement>;
}

function setup(agents: Agent[] = []) {
  const setError = vi.fn();
  const reload = vi.fn().mockResolvedValue(undefined);
  const hook = renderHook(() =>
    useAgentForm({ agents, error: null, setError, reload }),
  );
  return { ...hook, setError, reload };
}

/** 等待注册表与目录的挂载加载结束，避免状态更新落在 act 之外。 */
async function waitForLoads(
  result: { current: ReturnType<typeof useAgentForm> },
): Promise<void> {
  await waitFor(() => {
    expect(result.current.customHarnessesLoading).toBe(false);
    expect(result.current.catalogLoading).toBe(false);
  });
}

beforeEach(() => {
  apiMock.agentsCreate.mockReset().mockResolvedValue(agent());
  apiMock.agentsUpdate.mockReset().mockResolvedValue(agent());
  apiMock.providersList.mockReset().mockResolvedValue([]);
  apiMock.customList.mockReset().mockResolvedValue([]);
  apiMock.customProbe.mockReset().mockResolvedValue(undefined);
  apiMock.harnessModels.mockReset().mockResolvedValue({
    harness: "zcode",
    available: true,
    models: [],
    message: null,
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("useAgentForm startEdit", () => {
  it("回填普通智能体的模型、供应商、思考等级与会话模式", async () => {
    const modelConfig: ModelConfig = {
      model: "gpt-5",
      providerId: "openai",
      reasoningLevel: "high",
      sessionMode: "plan",
      apiProviderId: 7,
      temperature: 0.2,
    };
    const target = agent({
      id: 4,
      name: "规划师",
      persona: "拆解任务",
      harness: "codex",
      workspaceDir: "/work/planner",
      customHarnessId: null,
      modelConfig,
    });
    const { result, setError } = setup([target]);
    await waitForLoads(result);

    act(() => result.current.startEdit(target));

    expect(result.current.form).toEqual({
      editingId: 4,
      name: "规划师",
      persona: "拆解任务",
      workspaceDir: "/work/planner",
      harness: "codex",
      model: "gpt-5",
      providerId: "openai",
      reasoningLevel: "high",
      sessionMode: "plan",
      customHarnessId: "",
      apiProviderId: "7",
      fallbackModel: "",
      fallbackProviderId: "",
      fallbackReasoningLevel: "",
      baseConfig: modelConfig,
    });
    expect(result.current.formOpen).toBe(true);
    expect(setError).toHaveBeenCalledWith(null);
  });

  it("ACP 旧数据 reasoningLevel 命中宣告 mode 时迁移为 sessionMode", async () => {
    apiMock.customList.mockResolvedValue([
      customHarness({
        id: 5,
        capabilities: {
          models: [],
          currentModelId: null,
          modes: [{ id: "plan", name: "Plan" }],
          currentModeId: null,
          configOptions: [],
          loadSession: false,
          nativeSystemPrompt: false,
          authMethods: [],
        },
      }),
    ]);
    const target = agent({
      id: 8,
      harness: "acp",
      customHarnessId: 5,
      // 拆分前的契约：会话模式 id 存在 reasoningLevel 里。
      modelConfig: { model: "acp-model", reasoningLevel: "plan" },
    });
    const { result } = setup([target]);
    await waitFor(() => expect(result.current.customHarnesses).toHaveLength(1));

    act(() => result.current.startEdit(target));

    expect(result.current.form.reasoningLevel).toBe("");
    expect(result.current.form.sessionMode).toBe("plan");
  });
});

describe("useAgentForm submit", () => {
  it("新建表单默认使用 Moder 并提交该 Harness", async () => {
    const { result } = setup();
    await waitForLoads(result);
    expect(result.current.form.harness).toBe("moder");

    act(() =>
      result.current.setForm({
        ...EMPTY_FORM,
        name: "Moder 助手",
        persona: "负责工作。",
      }),
    );
    await act(async () => {
      await result.current.submit(submitEvent());
    });

    expect(apiMock.agentsCreate).toHaveBeenCalledWith(
      expect.objectContaining({ harness: "moder" }),
    );
  });

  it("新建时裁剪文本、空工作区转 null、保留 baseConfig 未知字段并在成功后关闭并刷新", async () => {
    const { result, reload } = setup();
    await waitForLoads(result);

    act(() =>
      result.current.setForm({
        ...EMPTY_FORM,
        name: "  小助手  ",
        persona: " 回答并给出结论。 ",
        workspaceDir: "   ",
        harness: "codex",
        model: " gpt-5 ",
        providerId: " openai ",
        reasoningLevel: " high ",
        sessionMode: "plan",
        baseConfig: {
          model: "old-model",
          providerId: "old-provider",
          reasoningLevel: "low",
          sessionMode: "old-mode",
          apiProviderId: 3,
          extra: "keep",
          temperature: 0.2,
        },
      }),
    );

    await act(async () => {
      await result.current.submit(submitEvent());
    });

    expect(apiMock.agentsCreate).toHaveBeenCalledWith({
      name: "小助手",
      persona: "回答并给出结论。",
      workspaceDir: null,
      harness: "codex",
      modelConfig: {
        extra: "keep",
        temperature: 0.2,
        model: "gpt-5",
        providerId: "openai",
        reasoningLevel: "high",
        sessionMode: "plan",
      },
    });
    expect(result.current.formOpen).toBe(false);
    expect(result.current.form.editingId).toBeNull();
    expect(result.current.saving).toBe(false);
    expect(reload).toHaveBeenCalledTimes(1);
  });

  it("编辑内置主持人只提交 harness、modelConfig 与 customHarnessId", async () => {
    const moderator = agent({
      id: 1,
      name: "主持人",
      persona: "主持房间。",
      harness: "acp",
      builtinRole: "moderator",
      customHarnessId: 9,
      modelConfig: { model: "acp-model" },
    });
    const { result } = setup([moderator]);
    await waitForLoads(result);
    act(() => result.current.startEdit(moderator));

    await act(async () => {
      await result.current.submit(submitEvent());
    });

    expect(apiMock.agentsCreate).not.toHaveBeenCalled();
    expect(apiMock.agentsUpdate).toHaveBeenCalledTimes(1);
    const [id, payload] = apiMock.agentsUpdate.mock.calls[0] as [
      number,
      Record<string, unknown>,
    ];
    expect(id).toBe(1);
    expect(payload).toEqual({
      harness: "acp",
      modelConfig: { model: "acp-model" },
      customHarnessId: 9,
    });
    expect(Object.keys(payload).sort()).toEqual([
      "customHarnessId",
      "harness",
      "modelConfig",
    ]);
  });

  it("ACP 未选自定义 agent 时报错且不调用创建或更新", async () => {
    const { result, setError, reload } = setup();
    await waitForLoads(result);
    act(() =>
      result.current.setForm({ ...EMPTY_FORM, harness: "acp" }),
    );

    await act(async () => {
      await result.current.submit(submitEvent());
    });

    expect(setError).toHaveBeenLastCalledWith(
      "harness 为 acp 时必须选择一个自定义 ACP agent",
    );
    expect(apiMock.agentsCreate).not.toHaveBeenCalled();
    expect(apiMock.agentsUpdate).not.toHaveBeenCalled();
    expect(reload).not.toHaveBeenCalled();
    expect(result.current.saving).toBe(false);
  });

  it("未就绪确认被取消时保存中状态复位且不发请求", async () => {
    apiMock.customList.mockResolvedValue([
      customHarness({ id: 5, probeError: "spawn failed" }),
    ]);
    const { result, reload } = setup();
    act(() =>
      result.current.setForm({
        ...EMPTY_FORM,
        harness: "acp",
        customHarnessId: "5",
        model: "acp-model",
      }),
    );
    await waitFor(
      () => expect(result.current.acpFormAvailability.kind).toBe("selected-error"),
      { timeout: 2000 },
    );
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);

    await act(async () => {
      await result.current.submit(submitEvent());
    });

    expect(confirm).toHaveBeenCalledTimes(1);
    expect(apiMock.agentsCreate).not.toHaveBeenCalled();
    expect(apiMock.agentsUpdate).not.toHaveBeenCalled();
    expect(reload).not.toHaveBeenCalled();
    expect(result.current.saving).toBe(false);
  });
});

describe("useAgentForm 候选模型", () => {
  const provider = {
    id: 7,
    name: "magpie",
    protocol: "openai" as const,
    baseUrl: "https://api.example.com",
    apiKey: "key",
    enabled: true,
    models: [
      {
        id: "auto/deepseek-v4.1-flash",
        name: "deepseek-v4.1-flash",
        contextWindow: null,
        reasoningLevels: ["high"],
        inputTypes: ["text" as const],
      },
    ],
    agentCount: 0,
    createdAt: 1,
    updatedAt: 1,
  };

  it("Qoder 桥接绑定供应商时使用供应商模型候选与提示", async () => {
    apiMock.providersList.mockResolvedValue([provider]);
    apiMock.customList.mockResolvedValue([
      customHarness({
        id: 5,
        name: "Qoder CLI",
        command: "npx.cmd",
        args: ["-y", "@qoder-ai/qodercli@1.1.107", "--acp"],
        providerBridge: "Qoder CLI",
        capabilities: {
          models: [
            {
              value: "auto",
              name: "Auto",
            },
          ],
          currentModelId: "auto",
          modes: [],
          currentModeId: null,
          configOptions: [],
          loadSession: true,
          nativeSystemPrompt: false,
          authMethods: [],
        },
      }),
    ]);
    const { result } = setup();
    await waitForLoads(result);
    act(() =>
      result.current.setForm({
        ...EMPTY_FORM,
        harness: "acp",
        customHarnessId: "5",
        apiProviderId: "7",
      }),
    );

    expect(result.current.providerBound).toBe(true);
    expect(
      result.current.modelGroups.flatMap((group) =>
        group.models.map((model) => model.modelId),
      ),
    ).toEqual(["auto/deepseek-v4.1-flash"]);
    act(() =>
      result.current.setForm((prev) => ({
        ...prev,
        model: "auto/deepseek-v4.1-flash",
      })),
    );
    // 思考等级来自供应商模型的 reasoningLevels。
    expect(result.current.reasoningLevels).toEqual(["high"]);
    expect(
      result.current.modelHints.some((hint) =>
        hint.includes("写入隔离配置并注册该模型"),
      ),
    ).toBe(true);
  });

  it("通用桥接 agent 绑定供应商时提示仅注入连接信息", async () => {
    apiMock.providersList.mockResolvedValue([provider]);
    apiMock.customList.mockResolvedValue([
      customHarness({
        id: 6,
        name: "Gemini ACP",
        command: "npx.cmd",
        args: ["-y", "@google/gemini-cli", "--acp"],
        providerBridge: "通用桥接",
        capabilities: {
          models: [
            {
              value: "auto",
              name: "Auto",
            },
          ],
          currentModelId: "auto",
          modes: [],
          currentModeId: null,
          configOptions: [],
          loadSession: true,
          nativeSystemPrompt: false,
          authMethods: [],
        },
      }),
    ]);
    const { result } = setup();
    await waitForLoads(result);
    act(() =>
      result.current.setForm({
        ...EMPTY_FORM,
        harness: "acp",
        customHarnessId: "6",
        apiProviderId: "7",
      }),
    );

    // 通用桥接进入桥接语义：供应商模型候选生效。
    expect(result.current.providerBound).toBe(true);
    expect(
      result.current.modelGroups.flatMap((group) =>
        group.models.map((model) => model.modelId),
      ),
    ).toEqual(["auto/deepseek-v4.1-flash"]);
    // 提示只说注入连接信息与协商下发，不声称写配置。
    const bridgeHint = result.current.modelHints.find((hint) =>
      hint.includes("通用桥接"),
    );
    expect(bridgeHint).toBeDefined();
    expect(bridgeHint).toContain("仅注入供应商连接信息（环境变量）");
    expect(bridgeHint).toContain("模型经协商下发");
    expect(bridgeHint).not.toContain("写入隔离配置");
  });

  it("非桥接 ACP agent 绑定供应商时回退到 agent 宣告模型", async () => {
    apiMock.providersList.mockResolvedValue([provider]);
    apiMock.customList.mockResolvedValue([
      customHarness({
        id: 5,
        name: "Other ACP",
        command: "npx.cmd",
        args: ["-y", "@example/other-acp@1.0.0", "--acp"],
        capabilities: {
          models: [
            {
              value: "qoder-custom-9ca2/deepseek-v4.1-flash",
              name: "deepseek-v4.1-flash",
            },
          ],
          currentModelId: "auto",
          modes: [],
          currentModeId: null,
          configOptions: [
            {
              id: "thinking",
              name: "Thinking",
              category: "thinking",
              optionType: "select",
              currentValue: "medium",
              options: [
                { value: "low", name: "Low" },
                { value: "high", name: "High" },
              ],
            },
          ],
          loadSession: true,
          nativeSystemPrompt: false,
          authMethods: [],
        },
      }),
    ]);
    const { result } = setup();
    await waitForLoads(result);
    act(() =>
      result.current.setForm({
        ...EMPTY_FORM,
        harness: "acp",
        customHarnessId: "5",
        apiProviderId: "7",
      }),
    );

    expect(result.current.providerBound).toBe(false);
    expect(
      result.current.modelGroups.flatMap((group) =>
        group.models.map((model) => model.modelId),
      ),
    ).toEqual(["qoder-custom-9ca2/deepseek-v4.1-flash"]);
    // 思考等级同步回退到 ACP 宣告的 thinking 选项，而不是供应商模型声明。
    expect(result.current.reasoningLevels).toEqual(["low", "high"]);
    expect(result.current.canChooseReasoning).toBe(true);
    expect(
      result.current.modelHints.some((hint) =>
        hint.includes("不读取 Moon 的供应商配置"),
      ),
    ).toBe(true);
    // 注册表里没有任何桥接 agent 时，名单句回退到无名单版本。
    expect(
      result.current.modelHints.some((hint) =>
        hint.includes("仅在绑定支持桥接的 ACP agent 后生效"),
      ),
    ).toBe(true);
  });

  it("提示名单来自 providerBridge 去重而非硬编码", async () => {
    apiMock.providersList.mockResolvedValue([provider]);
    apiMock.customList.mockResolvedValue([
      // 重复的 Qoder 条目验证去重；顺序即注册表返回顺序。
      customHarness({
        id: 5,
        name: "Qoder CLI",
        command: "npx.cmd",
        args: ["-y", "@qoder-ai/qodercli", "--acp"],
        providerBridge: "Qoder CLI",
      }),
      customHarness({
        id: 6,
        name: "Kimi Code",
        command: "npx.cmd",
        args: ["-y", "@moonshot-ai/kimi-code", "acp"],
        providerBridge: "Kimi Code",
      }),
      customHarness({
        id: 7,
        name: "Qoder 副本",
        command: "npx.cmd",
        args: ["-y", "@qoder-ai/qodercli", "--acp"],
        providerBridge: "Qoder CLI",
      }),
      // 当前选中的非桥接 agent。
      customHarness({
        id: 8,
        name: "Other ACP",
        command: "npx.cmd",
        args: ["-y", "@example/other-acp", "--acp"],
        capabilities: {
          models: [{ value: "declared-model", name: "Declared Model" }],
          currentModelId: null,
          modes: [],
          currentModeId: null,
          configOptions: [],
          loadSession: true,
          nativeSystemPrompt: false,
          authMethods: [],
        },
      }),
    ]);
    const { result } = setup();
    await waitForLoads(result);
    act(() =>
      result.current.setForm({
        ...EMPTY_FORM,
        harness: "acp",
        customHarnessId: "8",
        apiProviderId: "7",
      }),
    );

    expect(result.current.providerBound).toBe(false);
    // 空串兜底收窄类型；后续断言对空串必然失败，不用 ! 掩盖。
    const nameHint =
      result.current.modelHints.find((hint) => hint.includes("仅在切换到")) ??
      "";
    expect(nameHint).toContain("仅在切换到 Qoder CLI / Kimi Code 后生效");
    // 去重必须精确：重复的 Qoder 条目只能出现一次。
    expect((nameHint.match(/Qoder CLI/g) ?? []).length).toBe(1);
    expect(nameHint).not.toContain("Claude");
  });

  it("桥接 ACP agent 绑定供应商时仍使用供应商模型候选", async () => {
    apiMock.providersList.mockResolvedValue([provider]);
    apiMock.customList.mockResolvedValue([
      customHarness({
        id: 6,
        name: "Kimi Code",
        command: "npx.cmd",
        args: ["-y", "@moonshot-ai/kimi-code@2.7.3", "acp"],
        providerBridge: "Kimi Code",
        capabilities: {
          models: [{ value: "moon-7/other-model", name: "Other Model" }],
          currentModelId: null,
          modes: [],
          currentModeId: null,
          configOptions: [],
          loadSession: true,
          nativeSystemPrompt: false,
          authMethods: [],
        },
      }),
    ]);
    const { result } = setup();
    await waitForLoads(result);
    act(() =>
      result.current.setForm({
        ...EMPTY_FORM,
        harness: "acp",
        customHarnessId: "6",
        apiProviderId: "7",
      }),
    );

    expect(result.current.providerBound).toBe(true);
    expect(
      result.current.modelGroups.flatMap((group) =>
        group.models.map((model) => model.modelId),
      ),
    ).toEqual(["auto/deepseek-v4.1-flash"]);
  });

  const catalog = {
    harness: "zcode" as const,
    available: true,
    message: null,
    models: [
      {
        key: "openai:primary",
        providerId: "openai",
        providerName: "OpenAI",
        modelId: "primary",
        reasoningLevels: ["high"],
        defaultReasoningLevel: null,
      },
      {
        key: "openai:backup",
        providerId: "openai",
        providerName: "OpenAI",
        modelId: "backup",
        reasoningLevels: ["low", "high"],
        defaultReasoningLevel: "low",
      },
    ],
  };

  it("编辑时回显候选模型、供应商与思考等级", async () => {
    const target = agent({
      id: 9,
      modelConfig: {
        model: "primary",
        fallbacks: [
          {
            model: "backup",
            providerId: "openai",
            reasoningLevel: "low",
          },
        ],
      },
    });
    const { result } = setup([target]);
    await waitForLoads(result);

    act(() => result.current.startEdit(target));

    expect(result.current.form.fallbackModel).toBe("backup");
    expect(result.current.form.fallbackProviderId).toBe("openai");
    expect(result.current.form.fallbackReasoningLevel).toBe("low");
  });

  it("提交写入候选并保留未知字段，丢弃 sessionMode/apiProviderId", async () => {
    const { result } = setup();
    await waitForLoads(result);
    act(() =>
      result.current.setForm({
        ...EMPTY_FORM,
        name: "候选助手",
        persona: "回答",
        harness: "codex",
        model: "primary",
        providerId: "openai",
        fallbackModel: " backup ",
        fallbackProviderId: " openai ",
        fallbackReasoningLevel: " low ",
        baseConfig: {
          model: "old",
          fallbacks: [
            {
              model: "old-backup",
              sessionMode: "plan",
              apiProviderId: 7,
              custom: "keep",
            },
          ],
        },
      }),
    );

    await act(async () => {
      await result.current.submit(submitEvent());
    });

    expect(apiMock.agentsCreate).toHaveBeenCalledWith({
      name: "候选助手",
      persona: "回答",
      workspaceDir: null,
      harness: "codex",
      modelConfig: {
        model: "primary",
        providerId: "openai",
        fallbacks: [
          {
            custom: "keep",
            model: "backup",
            providerId: "openai",
            reasoningLevel: "low",
          },
        ],
      },
    });
  });

  it("清空候选后提交不再包含 fallbacks", async () => {
    const { result } = setup();
    await waitForLoads(result);
    act(() =>
      result.current.setForm({
        ...EMPTY_FORM,
        name: "无候选",
        persona: "回答",
        harness: "codex",
        model: "primary",
        providerId: "openai",
        baseConfig: {
          model: "primary",
          providerId: "openai",
          fallbacks: [{ model: "backup", custom: "keep" }],
        },
      }),
    );

    await act(async () => {
      await result.current.submit(submitEvent());
    });

    const [payload] = apiMock.agentsCreate.mock.calls[0] as [
      { modelConfig: Record<string, unknown> },
    ];
    expect(payload.modelConfig).toEqual({
      model: "primary",
      providerId: "openai",
    });
    expect("fallbacks" in payload.modelConfig).toBe(false);
  });

  it("主模型改成候选同项、切换 harness 都会清空候选", async () => {
    apiMock.harnessModels.mockResolvedValue(catalog);
    const { result } = setup();
    await waitForLoads(result);
    act(() =>
      result.current.setForm({
        ...EMPTY_FORM,
        harness: "moder",
        model: "primary",
        providerId: "openai",
        fallbackModel: "backup",
        fallbackProviderId: "openai",
        fallbackReasoningLevel: "low",
      }),
    );

    act(() => result.current.changeModel("openai:backup"));
    expect(result.current.form.fallbackModel).toBe("");

    act(() =>
      result.current.setForm({
        ...result.current.form,
        fallbackModel: "backup",
        fallbackProviderId: "openai",
        fallbackReasoningLevel: "low",
      }),
    );
    act(() => result.current.changeHarness("zcode"));
    expect(result.current.form.fallbackModel).toBe("");
    expect(result.current.form.fallbackReasoningLevel).toBe("");
  });

  it("切换供应商或自定义 ACP agent 都会清空候选", async () => {
    const { result } = setup();
    await waitForLoads(result);
    act(() =>
      result.current.setForm({
        ...EMPTY_FORM,
        harness: "acp",
        customHarnessId: "5",
        apiProviderId: "7",
        fallbackModel: "backup",
        fallbackProviderId: "openai",
        fallbackReasoningLevel: "low",
      }),
    );

    act(() => result.current.changeCustomHarness("6"));
    expect(result.current.form.fallbackModel).toBe("");

    act(() =>
      result.current.setForm({
        ...result.current.form,
        fallbackModel: "backup",
        fallbackProviderId: "openai",
        fallbackReasoningLevel: "low",
      }),
    );
    act(() => result.current.changeApiProvider("8"));
    expect(result.current.form.fallbackModel).toBe("");
    expect(result.current.form.fallbackProviderId).toBe("");
  });

  it("候选下拉 handler 写入模型与供应商并联动思考等级", async () => {
    apiMock.harnessModels.mockResolvedValue(catalog);
    const { result } = setup();
    await waitForLoads(result);
    act(() =>
      result.current.setForm({
        ...EMPTY_FORM,
        model: "primary",
        providerId: "openai",
      }),
    );

    act(() => result.current.changeFallbackModel("openai:backup"));
    expect(result.current.form.fallbackModel).toBe("backup");
    expect(result.current.form.fallbackProviderId).toBe("openai");
    expect(result.current.form.fallbackReasoningLevel).toBe("");
    expect(result.current.fallbackModelSelectValue).toBe("openai:backup");
    expect(result.current.fallbackReasoningLevels).toEqual(["low", "high"]);
    expect(result.current.canChooseFallbackReasoning).toBe(true);

    act(() => result.current.changeFallbackReasoningLevel("high"));
    expect(result.current.form.fallbackReasoningLevel).toBe("high");
    expect(result.current.fallbackReasoningSelectValue).toBe("high");

    act(() => result.current.changeFallbackModel(""));
    expect(result.current.form.fallbackModel).toBe("");
    expect(result.current.form.fallbackProviderId).toBe("");
    expect(result.current.form.fallbackReasoningLevel).toBe("");
    expect(result.current.canChooseFallbackReasoning).toBe(false);
  });

  it("候选目录排除主模型当前项，思考等级来自候选模型声明", async () => {
    apiMock.harnessModels.mockResolvedValue(catalog);
    const { result } = setup();
    await waitForLoads(result);
    act(() =>
      result.current.setForm({
        ...EMPTY_FORM,
        model: "primary",
        providerId: "openai",
        fallbackModel: "backup",
        fallbackProviderId: "openai",
      }),
    );

    expect(
      result.current.fallbackModelGroups.flatMap((group) =>
        group.models.map((model) => model.modelId),
      ),
    ).toEqual(["backup"]);
    expect(result.current.fallbackReasoningLevels).toEqual(["low", "high"]);
    expect(result.current.canChooseFallbackReasoning).toBe(true);
  });
});
