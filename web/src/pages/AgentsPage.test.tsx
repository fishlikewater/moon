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
import { MemoryRouter, useLocation } from "react-router-dom";
import type {
  Agent,
  ApiProvider,
  CustomHarness,
  AgentRun,
  HarnessModelCatalog,
} from "@moon/shared";
import { api } from "../api/client";
import { CUSTOM_MODEL_VALUE } from "../hooks/useAgentForm";
import AgentsPage from "./AgentsPage";

vi.mock("../api/client", () => ({
  api: {
    agents: {
      list: vi.fn(),
      create: vi.fn(),
      update: vi.fn(),
      remove: vi.fn(),
    },
    apiProviders: { list: vi.fn() },
    customHarnesses: { list: vi.fn() },
    harnesses: { models: vi.fn() },
    acpRegistry: { list: vi.fn() },
    runs: { active: vi.fn() },
    onboarding: {
      status: vi.fn().mockRejectedValue(new Error("skip")),
      createSampleRoom: vi.fn(),
    },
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

function LocationProbe() {
  const location = useLocation();
  return <div data-testid="location">{location.pathname}</div>;
}

function run(overrides: Partial<AgentRun> = {}): AgentRun {
  return {
    id: 9,
    roomId: 3,
    agentId: 2,
    taskId: null,
    status: "running",
    prompt: "修复登录 bug",
    result: null,
    error: null,
    harnessSessionId: null,
    createdAt: 1,
    finishedAt: null,
    ...overrides,
  };
}

function renderPage(
  agents: Agent[],
  models: HarnessModelCatalog | null = null,
  activeRuns: AgentRun[] = [],
) {
  vi.mocked(api.agents.list).mockResolvedValue(agents);
  vi.mocked(api.runs.active).mockResolvedValue(activeRuns);
  vi.mocked(api.agents.create).mockResolvedValue(agent());
  vi.mocked(api.agents.update).mockResolvedValue(agent());
  vi.mocked(api.agents.remove).mockResolvedValue(undefined);
  vi.mocked(api.apiProviders.list).mockResolvedValue([]);
  vi.mocked(api.customHarnesses.list).mockResolvedValue([]);
  if (models === null) {
    vi.mocked(api.harnesses.models).mockRejectedValue(new Error("skip"));
  } else {
    vi.mocked(api.harnesses.models).mockResolvedValue(models);
  }
  vi.mocked(api.acpRegistry.list).mockResolvedValue({
    agents: [],
    source: "snapshot",
    fetchedAt: 1,
  });
  render(
    <MemoryRouter initialEntries={["/agents"]}>
      <AgentsPage />
      <LocationProbe />
    </MemoryRouter>,
  );
}

async function openItemMenu(agentName: string): Promise<HTMLElement> {
  const item = (await screen.findByText(agentName)).closest("li");
  if (item === null) {
    throw new Error("智能体项未渲染");
  }
  expect(item.getAttribute("aria-haspopup")).toBe("menu");
  const notPrevented = fireEvent.contextMenu(item, {
    clientX: 120,
    clientY: 160,
  });
  expect(notPrevented).toBe(false);
  return screen.findByRole("menu", { name: "智能体操作" });
}

function menuLabels(menu: HTMLElement): (string | undefined)[] {
  return within(menu)
    .getAllByRole("menuitem")
    .map((item) => item.textContent?.trim());
}

describe("AgentsPage 右键菜单", () => {
  beforeEach(() => {
    vi.mocked(api.agents.list).mockReset();
    vi.mocked(api.agents.create).mockReset();
    vi.mocked(api.agents.update).mockReset();
    vi.mocked(api.agents.remove).mockReset();
    vi.mocked(api.apiProviders.list).mockReset();
    vi.mocked(api.customHarnesses.list).mockReset();
    vi.mocked(api.harnesses.models).mockReset();
    vi.mocked(api.acpRegistry.list).mockReset();
    vi.mocked(api.runs.active).mockReset();
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("普通智能体菜单为开始对话、编辑、技能、工作方法、例行任务、暂停、删除", async () => {
    renderPage([agent()]);

    const menu = await openItemMenu("小助手");

    expect(menuLabels(menu)).toEqual([
      "开始对话",
      "编辑",
      "技能",
      "工作方法",
      "例行任务",
      "暂停",
      "删除",
    ]);
    expect(within(menu).getAllByRole("separator")).toHaveLength(1);
  });

  it("内置智能体没有删除项且不尾随分隔符", async () => {
    renderPage([agent({ builtinRole: "moderator", name: "主持人" })]);

    const menu = await openItemMenu("主持人");

    expect(menuLabels(menu)).toEqual(["开始对话", "编辑"]);
    expect(within(menu).queryAllByRole("separator")).toHaveLength(0);
    expect(within(menu).getAllByRole("menuitem").at(-1)?.textContent).toBe(
      "编辑",
    );
  });

  it("开始对话走路由导航", async () => {
    renderPage([agent()]);

    const menu = await openItemMenu("小助手");
    fireEvent.click(within(menu).getByRole("menuitem", { name: "开始对话" }));

    await waitFor(() =>
      expect(screen.getByTestId("location").textContent).toBe("/chat/2"),
    );
  });

  it("技能走路由导航", async () => {
    renderPage([agent()]);

    const menu = await openItemMenu("小助手");
    fireEvent.click(within(menu).getByRole("menuitem", { name: "技能" }));

    await waitFor(() =>
      expect(screen.getByTestId("location").textContent).toBe(
        "/agents/2/skills",
      ),
    );
  });

  it("工作方法走路由导航", async () => {
    renderPage([agent()]);

    const menu = await openItemMenu("小助手");
    fireEvent.click(within(menu).getByRole("menuitem", { name: "工作方法" }));

    await waitFor(() =>
      expect(screen.getByTestId("location").textContent).toBe(
        "/agents/2/work-methods",
      ),
    );
  });

  it("例行任务走路由导航", async () => {
    renderPage([agent()]);

    const menu = await openItemMenu("小助手");
    fireEvent.click(within(menu).getByRole("menuitem", { name: "例行任务" }));

    await waitFor(() =>
      expect(screen.getByTestId("location").textContent).toBe(
        "/agents/2/routines",
      ),
    );
  });

  it("编辑打开现有智能体表单", async () => {
    renderPage([agent()]);

    const menu = await openItemMenu("小助手");
    fireEvent.click(within(menu).getByRole("menuitem", { name: "编辑" }));

    const dialog = await screen.findByRole("dialog");
    expect(
      (within(dialog).getByDisplayValue("小助手") as HTMLInputElement).value,
    ).toBe("小助手");
    expect(
      (
        within(dialog).getByDisplayValue(
          "回答并给出结论。",
        ) as HTMLTextAreaElement
      ).value,
    ).toBe("回答并给出结论。");
  });

  it("Esc 关闭编辑对话框并归还焦点", async () => {
    renderPage([agent()]);

    const editButton = await screen.findByRole("button", {
      name: "编辑智能体 小助手",
    });
    editButton.focus();
    fireEvent.click(editButton);

    expect(await screen.findByRole("dialog")).toBeTruthy();

    fireEvent.keyDown(document, { key: "Escape" });

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(editButton);
  });

  it("保存中 Esc 与关闭按钮不关闭对话框", async () => {
    let resolveUpdate: (value: Agent) => void = () => {};
    renderPage([agent()]);
    vi.mocked(api.agents.update).mockImplementation(
      () =>
        new Promise<Agent>((resolve) => {
          resolveUpdate = resolve;
        }),
    );

    const menu = await openItemMenu("小助手");
    fireEvent.click(within(menu).getByRole("menuitem", { name: "编辑" }));
    const dialog = await screen.findByRole("dialog");

    const form = dialog.querySelector("form");
    expect(form).not.toBeNull();
    fireEvent.submit(form as HTMLFormElement);

    await waitFor(() => expect(api.agents.update).toHaveBeenCalled());
    await waitFor(() =>
      expect(
        (
          within(dialog).getByRole("button", {
            name: "保存中…",
          }) as HTMLButtonElement
        ).disabled,
      ).toBe(true),
    );

    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.getByRole("dialog")).toBeTruthy();

    fireEvent.click(
      within(dialog).getByRole("button", { name: "关闭智能体表单" }),
    );
    expect(screen.getByRole("dialog")).toBeTruthy();

    resolveUpdate(agent());
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("删除复用确认与接口调用", async () => {
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(true);
    renderPage([agent()]);

    const menu = await openItemMenu("小助手");
    fireEvent.click(within(menu).getByRole("menuitem", { name: "删除" }));

    await waitFor(() => expect(api.agents.remove).toHaveBeenCalledWith(2));
    expect(confirm).toHaveBeenCalledTimes(1);
  });

  it("暂停与恢复通过 PATCH status 切换并刷新列表", async () => {
    renderPage([agent()]);

    let menu = await openItemMenu("小助手");
    fireEvent.click(within(menu).getByRole("menuitem", { name: "暂停" }));
    await waitFor(() => {
      expect(api.agents.update).toHaveBeenCalledWith(2, { status: "paused" });
    });
    expect(api.agents.list).toHaveBeenCalledTimes(2);

    cleanup();
    vi.restoreAllMocks();
    renderPage([agent({ status: "paused" })]);

    menu = await openItemMenu("小助手");
    expect(within(menu).getByRole("menuitem", { name: "恢复" })).toBeTruthy();
    fireEvent.click(within(menu).getByRole("menuitem", { name: "恢复" }));
    await waitFor(() => {
      expect(api.agents.update).toHaveBeenCalledWith(2, { status: "active" });
    });
  });

  it("暂停与运行中展示徽章和运行摘要", async () => {
    renderPage(
      [agent({ status: "paused" })],
      null,
      [run({ prompt: "修复登录 bug 并补测试" })],
    );

    expect(await screen.findByText("已暂停")).toBeTruthy();
    expect(screen.getByText("运行中")).toBeTruthy();
    expect(screen.getByText("正在运行：修复登录 bug 并补测试")).toBeTruthy();
  });

  it("没有运行中记录时不展示运行徽章与摘要", async () => {
    renderPage([agent()]);

    expect(await screen.findByText("小助手")).toBeTruthy();
    expect(screen.queryByText("运行中")).toBeNull();
    expect(screen.queryByText(/正在运行：/)).toBeNull();
  });
});

describe("AgentsPage 智能体表单", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  const catalog: HarnessModelCatalog = {
    harness: "zcode",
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
      {
        key: "openai:plain",
        providerId: "openai",
        providerName: "OpenAI",
        modelId: "plain",
        reasoningLevels: [],
        defaultReasoningLevel: null,
      },
    ],
  };

  it("选择候选模型后联动思考等级、排除主模型并禁用未声明等级", async () => {
    renderPage([], catalog);

    fireEvent.click(
      await screen.findByRole("button", { name: "新建智能体" }),
    );
    const dialog = await screen.findByRole("dialog");
    const mainModel = within(dialog).getByLabelText("模型") as HTMLSelectElement;
    const fallbackModel = within(dialog).getByLabelText(
      "候选模型（可选）",
    ) as HTMLSelectElement;
    const fallbackReasoning = within(dialog).getByLabelText(
      "候选思考等级",
    ) as HTMLSelectElement;

    await waitFor(() =>
      expect(
        [...fallbackModel.options].map((item) => item.textContent),
      ).toEqual(["不自动切换", "primary", "backup", "plain"]),
    );
    const describedBy = fallbackModel.getAttribute("aria-describedby");
    expect(describedBy).toBe("agent-fallback-model-hint-0");
    expect(fallbackReasoning.getAttribute("aria-describedby")).toBe(
      describedBy,
    );

    fireEvent.change(mainModel, { target: { value: "openai:primary" } });
    await waitFor(() =>
      expect(
        [...fallbackModel.options].map((item) => item.textContent),
      ).toEqual(["不自动切换", "backup", "plain"]),
    );

    fireEvent.change(fallbackModel, { target: { value: "openai:backup" } });
    expect(fallbackModel.value).toBe("openai:backup");
    expect(fallbackReasoning.disabled).toBe(false);
    expect(
      [...fallbackReasoning.options].map((item) => item.textContent),
    ).toEqual(["使用候选模型默认", "low", "high"]);

    fireEvent.change(fallbackModel, { target: { value: "openai:plain" } });
    expect(fallbackReasoning.disabled).toBe(true);
    expect(
      [...fallbackReasoning.options].map((item) => item.textContent),
    ).toEqual(["使用候选模型默认"]);
    expect(
      within(dialog).getByText(
        "仅当主模型遇到额度、鉴权、超时或上游故障，且尚未产生输出、工具调用或审批时切换一次；之后不再换回。",
      ).tagName,
    ).toBe("SPAN");
  });

  it("编辑时保留目录外的候选模型并禁用思考等级", async () => {
    const target = agent({
      modelConfig: {
        model: "primary",
        providerId: "openai",
        fallbacks: [
          {
            model: "retired",
            providerId: "old",
            reasoningLevel: "high",
          },
        ],
      },
    });
    renderPage([target], catalog);

    fireEvent.click(
      await screen.findByRole("button", {
        name: "编辑智能体 小助手",
      }),
    );
    const dialog = await screen.findByRole("dialog");
    const fallbackModel = within(dialog).getByLabelText(
      "候选模型（可选）",
    ) as HTMLSelectElement;
    const fallbackReasoning = within(dialog).getByLabelText(
      "候选思考等级",
    ) as HTMLSelectElement;

    await waitFor(() =>
      expect(
        [...fallbackModel.options].map((item) => item.textContent),
      ).toEqual([
        "不自动切换",
        "当前候选：old / retired（不在列表中）",
        "backup",
        "plain",
      ]),
    );
    expect(fallbackModel.value).toBe(CUSTOM_MODEL_VALUE);
    expect(fallbackReasoning.disabled).toBe(true);
  });

  // 供应商 hint 的桥接名单来自注册表 providerBridge 派生字段（后端实时计算）；
  // 组件层回归保护：改回硬编码名单或破坏去重时这里必须失败。
  describe("供应商 hint 桥接名单", () => {
    const provider: ApiProvider = {
      id: 7,
      name: "magpie",
      protocol: "openai",
      baseUrl: "https://api.example.com",
      apiKey: "key",
      enabled: true,
      models: [],
      agentCount: 0,
      createdAt: 1,
      updatedAt: 1,
    };

    function acpHarness(
      id: number,
      name: string,
      args: string[],
      providerBridge: string | null,
    ): CustomHarness {
      return {
        id,
        name,
        command: "npx.cmd",
        args,
        env: {},
        createdAt: 1,
        agentCount: 0,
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
        probedAt: null,
        probeError: null,
        probeFailedAt: null,
        authMethods: [],
        providerBridge,
      };
    }

    async function openAcpFormWith(
      providers: ApiProvider[],
      harnesses: CustomHarness[],
    ) {
      vi.mocked(api.agents.list).mockResolvedValue([]);
      vi.mocked(api.runs.active).mockResolvedValue([]);
      vi.mocked(api.apiProviders.list).mockResolvedValue(providers);
      vi.mocked(api.customHarnesses.list).mockResolvedValue(harnesses);
      vi.mocked(api.harnesses.models).mockResolvedValue(catalog);
      vi.mocked(api.acpRegistry.list).mockResolvedValue({
        agents: [],
        source: "snapshot",
        fetchedAt: 1,
      });
      render(
        <MemoryRouter initialEntries={["/agents"]}>
          <AgentsPage />
        </MemoryRouter>,
      );

      fireEvent.click(
        await screen.findByRole("button", { name: "新建智能体" }),
      );
      const dialog = await screen.findByRole("dialog");
      const harnessSelect = within(dialog).getByLabelText(
        "harness",
      ) as HTMLSelectElement;
      fireEvent.change(harnessSelect, { target: { value: "acp" } });
      const customSelect = await within(dialog).findByLabelText(
        "选择自定义 ACP agent",
      ) as HTMLSelectElement;
      fireEvent.change(customSelect, { target: { value: "8" } });
      const providerSelect = within(dialog).getByLabelText(
        "选择模型供应商",
      ) as HTMLSelectElement;
      fireEvent.change(providerSelect, { target: { value: "7" } });
      return dialog;
    }

    it("hint 名单来自 providerBridge 去重而非硬编码", async () => {
      const dialog = await openAcpFormWith(
        [provider],
        [
          acpHarness(5, "Qoder CLI", ["-y", "@qoder-ai/qodercli", "--acp"], "Qoder CLI"),
          acpHarness(6, "Kimi Code", ["-y", "@moonshot-ai/kimi-code", "acp"], "Kimi Code"),
          acpHarness(7, "Qoder 副本", ["-y", "@qoder-ai/qodercli", "--acp"], "Qoder CLI"),
          acpHarness(8, "Other ACP", ["-y", "@example/other-acp", "--acp"], null),
        ],
      );

      // hook 层 modelHints 的名单句（非桥接 agent 绑定供应商时的提示）。
      const hint = await waitFor(() => {
        const found = [...dialog.querySelectorAll(".field-hint")].find((el) =>
          (el.textContent ?? "").includes("仅在切换到"),
        );
        expect(found).toBeDefined();
        return found;
      });
      const hint_text = hint?.textContent ?? "";
      expect(hint_text).toContain("仅在切换到 Qoder CLI / Kimi Code 后生效");
      // 去重必须精确：重复的 Qoder 条目只能在名单里出现一次。
      expect((hint_text.match(/Qoder CLI/g) ?? []).length).toBe(1);
      expect(hint_text).not.toContain("Claude");

      // AgentFormModal 可见 provider 字段 hint（真分支模板串）：
      // 非桥接场景 hook 不产出「写入隔离配置」句，此 hint 只能来自组件。
      const providerHint = await waitFor(() => {
        const found = [...dialog.querySelectorAll(".field-hint")].find((el) =>
          (el.textContent ?? "").includes("会写入隔离配置并注册该模型"),
        );
        expect(found).toBeDefined();
        return found;
      });
      const provider_text = providerHint?.textContent ?? "";
      expect(provider_text).toContain(
        "Qoder CLI / Kimi Code 会写入隔离配置并注册该模型",
      );
      expect((provider_text.match(/Qoder CLI/g) ?? []).length).toBe(1);
      expect(provider_text).not.toContain("Claude");
      expect(provider_text).not.toContain("Codex ACP");
    });

    it("注册表无桥接 agent 时 hint 回退到无名单版本", async () => {
      const dialog = await openAcpFormWith([provider], [
        acpHarness(8, "Other ACP", ["-y", "@example/other-acp", "--acp"], null),
      ]);

      await waitFor(() => {
        expect(dialog.textContent).toContain(
          "绑定支持桥接的 ACP agent 后会写入隔离配置并注册该模型",
        );
      });
    });

    it("仅通用桥接时提示只注入连接信息且不写配置", async () => {
      const dialog = await openAcpFormWith([provider], [
        acpHarness(8, "Gemini ACP", ["-y", "@google/gemini-cli", "--acp"], "通用桥接"),
      ]);

      await waitFor(() => {
        const hints = [...dialog.querySelectorAll(".field-hint")].map(
          (el) => el.textContent ?? "",
        );
        // 组件层 field-hint 三态之「仅 generic」：单独说明句出现。
        expect(
          hints.some((text) =>
            text.includes("仅注入供应商连接信息（环境变量），不写入配置"),
          ),
        ).toBe(true);
      });
      const hints = [...dialog.querySelectorAll(".field-hint")].map(
        (el) => el.textContent ?? "",
      );
      const providerHint = hints.find((text) =>
        text.includes("仅注入供应商连接信息（环境变量），不写入配置"),
      );
      // 通用桥接不得被描述为写配置桥接。
      expect(providerHint).not.toContain("会写入隔离配置并注册该模型");
      // hook 层（页面夹具供应商未配置模型）只出手填提示，也不声称写配置。
      const noModelHint = hints.find((text) => text.includes("未配置模型"));
      expect(noModelHint).toBeDefined();
      expect(noModelHint).not.toContain("写入隔离配置");
    });

    it("混合名单时通用桥接单独说明、写配置桥接点名", async () => {
      const dialog = await openAcpFormWith([provider], [
        acpHarness(5, "Qoder CLI", ["-y", "@qoder-ai/qodercli", "--acp"], "Qoder CLI"),
        acpHarness(8, "Gemini ACP", ["-y", "@google/gemini-cli", "--acp"], "通用桥接"),
      ]);

      // 组件层 field-hint 三态之「混合」：写配置桥接点名，通用桥接补单独句。
      const providerHint = await waitFor(() => {
        const found = [...dialog.querySelectorAll(".field-hint")]
          .map((el) => el.textContent ?? "")
          .find((text) => text.includes("会写入隔离配置并注册该模型"));
        expect(found).toBeDefined();
        return found;
      });
      // map 后 find 得到的是 string，不是元素。
      const text = providerHint ?? "";
      expect(text).toContain(
        "Qoder CLI 会写入隔离配置并注册该模型；「通用桥接」仅注入连接信息（环境变量）",
      );
      // 通用桥接不得混入写配置名单位置。
      expect(text).not.toMatch(/通用桥接\s*会写入/);
      expect(text).not.toContain("Gemini ACP");
    });
  });
});
