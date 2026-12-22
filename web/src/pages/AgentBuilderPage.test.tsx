// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryRouter } from "react-router-dom";
import type {
  Agent,
  ApiProvider,
  CustomHarness,
  HarnessModelCatalog,
  HarnessModelOption,
} from "@moon/shared";
import { SUGGESTIONS, WELCOME_TEXT } from "../hooks/useAgentBuilder";
import AgentBuilderPage from "./AgentBuilderPage";

const apiMock = vi.hoisted(() => ({
  agentsList: vi.fn(),
  agentsCreate: vi.fn(),
  providersList: vi.fn(),
  customList: vi.fn(),
  harnessModels: vi.fn(),
  builderChat: vi.fn(),
  acpRegistryList: vi.fn(),
}));

vi.mock("../api/client", () => ({
  api: {
    agents: { list: apiMock.agentsList, create: apiMock.agentsCreate },
    apiProviders: { list: apiMock.providersList },
    customHarnesses: { list: apiMock.customList },
    harnesses: { models: apiMock.harnessModels },
    agentBuilder: { chat: apiMock.builderChat },
    acpRegistry: { list: apiMock.acpRegistryList },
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

function provider(overrides: Partial<ApiProvider> = {}): ApiProvider {
  return {
    id: 7,
    name: "Claude Pro",
    protocol: "anthropic",
    baseUrl: "https://api.example.com",
    apiKey: "",
    enabled: true,
    models: [],
    agentCount: 0,
    createdAt: 1,
    updatedAt: 1,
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

function renderPage() {
  render(
    <MemoryRouter initialEntries={["/agents/builder"]}>
      <AgentBuilderPage />
    </MemoryRouter>,
  );
}

beforeEach(() => {
  window.localStorage.clear();
  // jsdom 不实现 scrollIntoView；聊天区的滚动定位 effect 需要它存在。
  Object.defineProperty(Element.prototype, "scrollIntoView", {
    configurable: true,
    value: vi.fn(),
  });
  apiMock.agentsList.mockReset().mockResolvedValue([]);
  apiMock.agentsCreate.mockReset();
  apiMock.providersList.mockReset().mockResolvedValue([]);
  apiMock.customList.mockReset().mockResolvedValue([]);
  apiMock.harnessModels.mockReset().mockResolvedValue(catalog());
  apiMock.builderChat.mockReset();
  apiMock.acpRegistryList
    .mockReset()
    .mockResolvedValue({ agents: [], source: "snapshot", fetchedAt: 1 });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("AgentBuilderPage 聊天区", () => {
  it("首屏展示欢迎语与三条建议，点击建议后发送并显示助手回复", async () => {
    apiMock.builderChat.mockResolvedValue({
      reply: "收到，我来整理草稿。",
      draft: null,
      notes: [],
      run: {
        status: "completed",
        model: null,
        durationMs: null,
        tokenCount: null,
        toolCallCount: null,
        contextSize: null,
      },
    });
    renderPage();

    expect(screen.getByText(WELCOME_TEXT)).toBeTruthy();
    for (const suggestion of SUGGESTIONS) {
      expect(screen.getByRole("button", { name: suggestion })).toBeTruthy();
    }

    fireEvent.click(screen.getByRole("button", { name: SUGGESTIONS[0] }));

    await screen.findByText("收到，我来整理草稿。");
    expect(apiMock.builderChat).toHaveBeenCalledWith({
      messages: [{ role: "user", content: SUGGESTIONS[0] }],
      assistantModelConfig: null,
      assistantHarness: "moder",
      assistantCustomHarnessId: null,
    });
  });

  it("助手回复携带 run 时展示状态、模型与耗时", async () => {
    apiMock.builderChat.mockResolvedValue({
      reply: "草稿已更新。",
      draft: null,
      notes: [],
      run: {
        status: "completed",
        model: "zcode-model",
        durationMs: 1500,
        tokenCount: 1234,
        toolCallCount: 2,
        contextSize: null,
      },
    });
    renderPage();

    fireEvent.click(screen.getByRole("button", { name: SUGGESTIONS[0] }));

    const summary = await screen.findByText(
      "已完成 · zcode-model · 1.5 秒 · 1.23K tokens",
    );
    const run = summary.closest("details");
    expect(run).not.toBeNull();
    const scope = within(run as HTMLElement);
    expect(scope.getByText("1.23K").title).toBe("1,234");
    expect(scope.getByText("状态").nextElementSibling?.textContent).toBe(
      "已完成",
    );
    expect(scope.getByText("模型").nextElementSibling?.textContent).toBe(
      "zcode-model",
    );
    expect(scope.getByText("耗时").nextElementSibling?.textContent).toBe(
      "1.5 秒",
    );
  });
});

describe("AgentBuilderPage 草稿区", () => {
  it("填写名称与人设后创建智能体，提交 trim 值并显示成功 banner", async () => {
    apiMock.agentsCreate.mockResolvedValue(
      agent({ name: "评审员", persona: "严格评审", harness: "zcode" }),
    );
    renderPage();

    fireEvent.change(screen.getByPlaceholderText("例如：代码评审员"), {
      target: { value: "  评审员  " },
    });
    fireEvent.change(
      screen.getByPlaceholderText("描述职责、擅长领域、工作方式与输出偏好"),
      { target: { value: "严格评审" } },
    );

    const createButton = screen.getByRole("button", {
      name: "创建智能体",
    }) as HTMLButtonElement;
    await waitFor(() => expect(createButton.disabled).toBe(false));
    fireEvent.click(createButton);

    await screen.findByText("已创建智能体「评审员」。");
    expect(apiMock.agentsCreate).toHaveBeenCalledWith({
      name: "评审员",
      persona: "严格评审",
      harness: "moder",
      modelConfig: null,
    });
  });

  it("点击清空草稿后名称输入框回到空值", async () => {
    renderPage();

    const nameInput = screen.getByPlaceholderText(
      "例如：代码评审员",
    ) as HTMLInputElement;
    fireEvent.change(nameInput, { target: { value: "临时草稿" } });
    expect(nameInput.value).toBe("临时草稿");

    fireEvent.click(screen.getByRole("button", { name: "清空草稿" }));

    await waitFor(() => expect(nameInput.value).toBe(""));
  });

  it("harness 切到 ACP 后展示自定义 agent、供应商字段与候选项", async () => {
    apiMock.customList.mockResolvedValue([customHarness()]);
    apiMock.providersList.mockResolvedValue([provider()]);
    renderPage();

    const harnessSelect = screen.getByRole("combobox", {
      name: "选择智能体 harness",
    });

    fireEvent.change(harnessSelect as HTMLSelectElement, {
      target: { value: "acp" },
    });

    expect(await screen.findByText("自定义 ACP agent")).toBeTruthy();
    expect(screen.getByText("模型供应商（可选）")).toBeTruthy();
    const agentOption = await screen.findByRole("option", {
      name: "Claude ACP（claude）",
    });
    expect((agentOption as HTMLOptionElement).value).toBe("5");
    const providerOption = await screen.findByRole("option", {
      name: "Claude Pro（Anthropic 兼容）",
    });
    expect((providerOption as HTMLOptionElement).value).toBe("7");
  });

  it("助手 harness 切到 ACP 后可选择 ACP agent 与供应商", async () => {
    apiMock.customList.mockResolvedValue([customHarness()]);
    apiMock.providersList.mockResolvedValue([provider()]);
    renderPage();

    const assistantHarness = screen.getByRole("combobox", {
      name: "选择助手 harness",
    }) as HTMLSelectElement;
    fireEvent.change(assistantHarness, { target: { value: "acp" } });

    expect(await screen.findByText("自定义 ACP agent")).toBeTruthy();
    const agentSelect = screen.getByRole("combobox", {
      name: "选择助手 ACP agent",
    }) as HTMLSelectElement;
    const agentOption = await screen.findByRole("option", {
      name: "Claude ACP（claude）",
    });
    expect((agentOption as HTMLOptionElement).value).toBe("5");
    fireEvent.change(agentSelect, { target: { value: "5" } });
    expect(agentSelect.value).toBe("5");

    screen.getByRole("combobox", { name: "选择助手模型供应商" });
    const providerOption = await screen.findByRole("option", {
      name: "Claude Pro（Anthropic 兼容）",
    });
    expect((providerOption as HTMLOptionElement).value).toBe("7");
  });

  it("助手 harness 列表包含 moder 且不展示测试专用 fake", () => {
    renderPage();

    const assistantHarness = screen.getByRole("combobox", {
      name: "选择助手 harness",
    }) as HTMLSelectElement;
    expect(assistantHarness.value).toBe("moder");
    expect(
      Array.from(assistantHarness.options).map((option) => option.value),
    ).toEqual(["moder", "zcode", "codex", "acp"]);
    expect(
      Array.from(assistantHarness.options).find(
        (option) => option.value === "moder",
      )?.textContent,
    ).toBe("Moder");
  });
});
