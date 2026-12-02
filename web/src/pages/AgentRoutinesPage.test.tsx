// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import type { Agent, AgentRoutine } from "@moon/shared";
import { api } from "../api/client";
import AgentRoutinesPage, {
  formatRoutineTime,
  routineStatusLabel,
} from "./AgentRoutinesPage";

vi.mock("../api/client", () => ({
  api: {
    agents: {
      list: vi.fn(),
      routines: {
        list: vi.fn(),
        create: vi.fn(),
        update: vi.fn(),
        remove: vi.fn(),
      },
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
    skills: null,
    createdAt: 1,
    ...overrides,
  };
}

function routine(overrides: Partial<AgentRoutine> = {}): AgentRoutine {
  return {
    id: 1,
    agentId: 2,
    roomId: 10,
    name: "每日巡检",
    cron: "0 9 * * *",
    prompt: "检查构建并汇报",
    enabled: true,
    lastTriggeredAt: 1_700_000_000_000,
    lastStatus: "triggered",
    lastError: null,
    nextRunAt: 1_700_003_600_000,
    createdAt: 1,
    updatedAt: 1,
    ...overrides,
  };
}

function renderPage(entry = "/agents/2/routines") {
  render(
    <MemoryRouter initialEntries={[entry]}>
      <Routes>
        <Route path="/agents/:id/routines" element={<AgentRoutinesPage />} />
      </Routes>
    </MemoryRouter>,
  );
}

function mockList(routines: AgentRoutine[]) {
  vi.mocked(api.agents.list).mockResolvedValue([agent()]);
  vi.mocked(api.agents.routines.list).mockResolvedValue(routines);
}

describe("AgentRoutinesPage", () => {
  beforeEach(() => {
    vi.mocked(api.agents.list).mockReset();
    vi.mocked(api.agents.routines.list).mockReset();
    vi.mocked(api.agents.routines.create).mockReset();
    vi.mocked(api.agents.routines.update).mockReset();
    vi.mocked(api.agents.routines.remove).mockReset();
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("渲染任务列表、状态与最近错误", async () => {
    const first = routine();
    const second = routine({
      id: 2,
      name: "失败任务",
      cron: "30 8 * * 1-5",
      prompt: "失败的例行指令",
      enabled: false,
      lastTriggeredAt: 1_700_100_000_000,
      lastStatus: "failed",
      lastError: "直聊不存在",
      nextRunAt: 1_700_103_600_000,
    });
    mockList([first, second]);
    renderPage();

    expect(await screen.findByText("每日巡检")).toBeTruthy();
    expect(screen.getByText("0 9 * * *")).toBeTruthy();
    expect(screen.getByText("最近状态：已触发")).toBeTruthy();
    expect(screen.getByText("失败任务")).toBeTruthy();
    expect(screen.getByText("最近状态：失败")).toBeTruthy();
    expect(screen.getByText("直聊不存在")).toBeTruthy();
    expect(screen.getByText("检查构建并汇报")).toBeTruthy();
    expect(
      screen.getByText(`下次运行：${formatRoutineTime(first.nextRunAt)}`),
    ).toBeTruthy();
    expect(
      screen.getByText(`最近触发：${formatRoutineTime(first.lastTriggeredAt)}`),
    ).toBeTruthy();
    // 第一条启用：状态徽章「启用」+ 切换按钮「停用」；第二条相反。
    expect(
      screen.getAllByText("启用").length + screen.getAllByText("停用").length,
    ).toBe(4);
  });

  it("空列表提示新建", async () => {
    mockList([]);
    renderPage();

    expect(
      await screen.findByText("还没有例行任务；点击「新建例行任务」添加。"),
    ).toBeTruthy();
  });

  it("新建任务提交裁剪后的输入并刷新列表", async () => {
    const created = routine({ id: 3, name: "新建任务", prompt: "执行检查" });
    vi.mocked(api.agents.routines.list)
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce([created]);
    vi.mocked(api.agents.list).mockResolvedValue([agent()]);
    vi.mocked(api.agents.routines.create).mockResolvedValue(created);
    renderPage();

    await screen.findByText("还没有例行任务；点击「新建例行任务」添加。");
    fireEvent.click(screen.getByRole("button", { name: "新建例行任务" }));
    fireEvent.change(screen.getByLabelText("名称"), {
      target: { value: "  新建任务  " },
    });
    fireEvent.change(screen.getByLabelText("cron 表达式"), {
      target: { value: " 0 9 * * * " },
    });
    fireEvent.change(screen.getByLabelText("指令"), {
      target: { value: " 执行检查 " },
    });
    fireEvent.click(screen.getByRole("button", { name: "创建" }));

    await waitFor(() =>
      expect(api.agents.routines.create).toHaveBeenCalledWith(2, {
        name: "新建任务",
        cron: "0 9 * * *",
        prompt: "执行检查",
        enabled: true,
      }),
    );
    expect(await screen.findByText("新建任务")).toBeTruthy();
  });

  it("空字段阻止提交并提示", async () => {
    mockList([]);
    renderPage();

    await screen.findByText("还没有例行任务；点击「新建例行任务」添加。");
    fireEvent.click(screen.getByRole("button", { name: "新建例行任务" }));
    fireEvent.click(screen.getByRole("button", { name: "创建" }));

    expect(
      await screen.findByText("名称、cron 与指令不能为空"),
    ).toBeTruthy();
    expect(api.agents.routines.create).not.toHaveBeenCalled();
  });

  it("编辑回填字段并提交更新", async () => {
    const existing = routine();
    const updated = routine({ name: "改名后的巡检" });
    vi.mocked(api.agents.routines.list)
      .mockResolvedValueOnce([existing])
      .mockResolvedValueOnce([updated]);
    vi.mocked(api.agents.list).mockResolvedValue([agent()]);
    vi.mocked(api.agents.routines.update).mockResolvedValue(updated);
    renderPage();

    await screen.findByText("每日巡检");
    fireEvent.click(screen.getByRole("button", { name: "编辑" }));
    expect(
      (screen.getByLabelText("名称") as HTMLInputElement).value,
    ).toBe("每日巡检");
    fireEvent.change(screen.getByLabelText("名称"), {
      target: { value: " 改名后的巡检 " },
    });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));

    await waitFor(() =>
      expect(api.agents.routines.update).toHaveBeenCalledWith(2, 1, {
        name: "改名后的巡检",
        cron: "0 9 * * *",
        prompt: "检查构建并汇报",
        enabled: true,
      }),
    );
    expect(await screen.findByText("改名后的巡检")).toBeTruthy();
  });

  it("启停只提交 enabled 并刷新", async () => {
    const enabled = routine();
    const disabled = routine({ enabled: false });
    vi.mocked(api.agents.routines.list)
      .mockResolvedValueOnce([enabled])
      .mockResolvedValueOnce([disabled])
      .mockResolvedValueOnce([enabled]);
    vi.mocked(api.agents.list).mockResolvedValue([agent()]);
    vi.mocked(api.agents.routines.update).mockResolvedValue(disabled);
    renderPage();

    await screen.findByText("每日巡检");
    fireEvent.click(screen.getByRole("button", { name: "停用" }));
    await waitFor(() =>
      expect(api.agents.routines.update).toHaveBeenCalledWith(2, 1, {
        enabled: false,
      }),
    );

    fireEvent.click(await screen.findByRole("button", { name: "启用" }));
    await waitFor(() =>
      expect(api.agents.routines.update).toHaveBeenLastCalledWith(2, 1, {
        enabled: true,
      }),
    );
  });

  it("删除需确认，取消时不调用接口", async () => {
    const existing = routine();
    vi.mocked(api.agents.routines.list)
      .mockResolvedValueOnce([existing])
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce([existing]);
    vi.mocked(api.agents.list).mockResolvedValue([agent()]);
    vi.mocked(api.agents.routines.remove).mockResolvedValue(undefined);
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
    renderPage();

    await screen.findByText("每日巡检");
    fireEvent.click(screen.getByRole("button", { name: "删除" }));
    expect(confirm).toHaveBeenCalledWith("删除例行任务「每日巡检」？");
    expect(api.agents.routines.remove).not.toHaveBeenCalled();

    confirm.mockReturnValue(true);
    fireEvent.click(screen.getByRole("button", { name: "删除" }));
    await waitFor(() =>
      expect(api.agents.routines.remove).toHaveBeenCalledWith(2, 1),
    );
    expect(
      await screen.findByText("还没有例行任务；点击「新建例行任务」添加。"),
    ).toBeTruthy();
  });

  it("加载失败显示错误并可重试", async () => {
    vi.mocked(api.agents.list).mockResolvedValue([agent()]);
    vi.mocked(api.agents.routines.list)
      .mockRejectedValueOnce(new Error("网络错误"))
      .mockResolvedValueOnce([routine()]);
    renderPage();

    expect(await screen.findByText("网络错误")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "重试" }));
    expect(await screen.findByText("每日巡检")).toBeTruthy();
  });

  it("智能体不存在时不渲染列表", async () => {
    vi.mocked(api.agents.list).mockResolvedValue([]);
    vi.mocked(api.agents.routines.list).mockResolvedValue([]);
    renderPage();

    expect(await screen.findByText("智能体不存在")).toBeTruthy();
    expect(screen.queryByText("新建例行任务")).toBeNull();
  });

  it("保存失败显示服务端文案", async () => {
    mockList([]);
    vi.mocked(api.agents.routines.create).mockRejectedValue(
      new Error("cron 分字段超出范围"),
    );
    renderPage();

    await screen.findByText("还没有例行任务；点击「新建例行任务」添加。");
    fireEvent.click(screen.getByRole("button", { name: "新建例行任务" }));
    fireEvent.change(screen.getByLabelText("名称"), {
      target: { value: "坏任务" },
    });
    fireEvent.change(screen.getByLabelText("指令"), {
      target: { value: "执行" },
    });
    fireEvent.click(screen.getByRole("button", { name: "创建" }));

    expect(await screen.findByText("cron 分字段超出范围")).toBeTruthy();
  });
});

describe("例行任务展示辅助", () => {
  it("状态文案覆盖全部结果", () => {
    expect(routineStatusLabel(null)).toBe("未运行");
    expect(routineStatusLabel("triggered")).toBe("已触发");
    expect(routineStatusLabel("skipped_paused")).toBe("已跳过（暂停）");
    expect(routineStatusLabel("skipped_busy")).toBe("已跳过（占用）");
    expect(routineStatusLabel("failed")).toBe("失败");
  });

  it("时间空值显示破折号，非空按本地时间", () => {
    expect(formatRoutineTime(null)).toBe("—");
    expect(formatRoutineTime(1_700_000_000_000)).toBe(
      new Date(1_700_000_000_000).toLocaleString(),
    );
  });
});
