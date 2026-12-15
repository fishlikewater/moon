// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type {
  Agent,
  AgentRun,
  Message,
  RunActivity,
  RunChanges,
  RunDetailResponse,
} from "@moon/shared";
import { api } from "../api/client";
import { RunDetailPanel } from "./RunDetailPanel";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

function run(overrides: Partial<AgentRun> = {}): AgentRun {
  return {
    id: 7,
    roomId: 3,
    agentId: 11,
    taskId: null,
    status: "succeeded",
    prompt: "@成员 修改工作区",
    result: null,
    error: null,
    harnessSessionId: null,
    createdAt: 1_000,
    finishedAt: 2_000,
    ...overrides,
  };
}

function detail(runOverrides: Partial<AgentRun> = {}): RunDetailResponse {
  return { run: run(runOverrides), activities: [], messages: [] };
}

function available(): RunChanges {
  return {
    availability: "available",
    reason: null,
    before: "before-sha",
    after: "after-sha",
    files: [
      {
        path: "src/a.txt",
        status: "M",
        insertions: 3,
        deletions: 1,
        binary: false,
        size: 42,
      },
      {
        path: "src/new.txt",
        status: "A",
        insertions: 2,
        deletions: 0,
        binary: false,
        size: 8,
      },
      {
        path: "logo.png",
        status: "D",
        insertions: null,
        deletions: null,
        binary: true,
        size: null,
      },
    ],
  };
}

function renderPanel(
  nextDetail: RunDetailResponse,
  running: boolean,
  agentById: ReadonlyMap<number, Agent> = new Map(),
  activities: RunActivity[] = [],
  messages: Message[] = [],
) {
  return render(
    <RunDetailPanel
      activeRuns={[]}
      recentRuns={[nextDetail.run]}
      selectedRunId={nextDetail.run.id}
      detail={nextDetail}
      activities={activities}
      messages={messages}
      loading={false}
      error={null}
      now={2_500}
      agentById={agentById}
      onSelect={() => {}}
    />,
  );
}

describe("RunDetailPanel 文件改动", () => {
  it("renders_change_files_and_unavailable_reason", async () => {
    vi.spyOn(api.runs, "changes").mockResolvedValue(available());
    renderPanel(detail(), false);

    await waitFor(() => {
      expect(screen.getByText("src/a.txt")).toBeTruthy();
    });
    expect(screen.getByText("src/new.txt")).toBeTruthy();
    expect(screen.getByText("logo.png")).toBeTruthy();
    expect(screen.getByText("+3 -1")).toBeTruthy();
    expect(screen.getByText("二进制")).toBeTruthy();
    expect(api.runs.changes).toHaveBeenCalledWith(3, 7);
    expect(screen.getByText("回退到此运行前")).toBeTruthy();

    cleanup();
    vi.restoreAllMocks();
    vi.spyOn(api.runs, "changes").mockResolvedValue({
      availability: "unavailable",
      reason: "工作区不是 Git 仓库，没有检查点。",
      before: null,
      after: null,
      files: [],
    });
    renderPanel(detail(), false);

    await waitFor(() => {
      expect(
        screen.getByText("工作区不是 Git 仓库，没有检查点。"),
      ).toBeTruthy();
    });
    expect(screen.queryByText("回退到此运行前")).toBeNull();
  });

  it("revert_requires_confirmation_and_reports_result", async () => {
    vi.spyOn(api.runs, "changes").mockResolvedValue(available());
    const revert = vi
      .spyOn(api.runs, "revert")
      .mockResolvedValue({ reverted: ["src/a.txt", "src/new.txt", "logo.png"] });
    renderPanel(detail(), false);

    fireEvent.click(await screen.findByText("回退到此运行前"));
    expect(screen.getByText(/确认回退？/)).toBeTruthy();
    expect(revert).not.toHaveBeenCalled();

    fireEvent.click(screen.getByText("确认回退"));
    await waitFor(() => {
      expect(screen.getByText("已恢复 3 个文件到这次运行前。")).toBeTruthy();
    });
    expect(revert).toHaveBeenCalledWith(3, 7);
    expect(screen.queryByText("回退到此运行前")).toBeNull();
  });

  it("确认态聚焦危险按钮且 Esc 取消并归还焦点", async () => {
    vi.spyOn(api.runs, "changes").mockResolvedValue(available());
    const revert = vi.spyOn(api.runs, "revert").mockResolvedValue({ reverted: [] });
    renderPanel(detail(), false);

    const trigger = await screen.findByText("回退到此运行前");
    fireEvent.click(trigger);

    const confirm = screen.getByText("确认回退");
    await waitFor(() => {
      expect(document.activeElement).toBe(confirm);
    });

    fireEvent.keyDown(screen.getByRole("alertdialog"), { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByRole("alertdialog")).toBeNull();
    });
    expect(revert).not.toHaveBeenCalled();
    await waitFor(() => {
      expect(document.activeElement).toBe(screen.getByText("回退到此运行前"));
    });
  });

  it("running 运行不查询改动也不提供回退", async () => {
    const changes = vi.spyOn(api.runs, "changes").mockResolvedValue(available());
    renderPanel(detail({ status: "running", finishedAt: null }), true);

    expect(screen.getByText("运行结束后可查看改动。")).toBeTruthy();
    expect(changes).not.toHaveBeenCalled();
    expect(screen.queryByText("回退到此运行前")).toBeNull();
  });
});

describe("RunDetailPanel 失败分类", () => {
  it("失败运行展示分类标签与建议动作，并保留原始错误", () => {
    vi.spyOn(api.runs, "changes").mockResolvedValue(
      { availability: "unavailable", reason: null, before: null, after: null, files: [] },
    );
    renderPanel(
      detail({
        status: "failed",
        error: "HTTP 402 Payment Required: insufficient quota",
        failureKind: "quota",
      }),
      false,
    );

    expect(screen.getByText("失败分类")).toBeTruthy();
    expect(screen.getByText("额度不足")).toBeTruthy();
    expect(screen.getByText(/充值或更换供应商后重试/)).toBeTruthy();
    expect(
      screen.getByText(/HTTP 402 Payment Required: insufficient quota/),
    ).toBeTruthy();
  });

  it("unknown 只显示标签，不展示建议", () => {
    vi.spyOn(api.runs, "changes").mockResolvedValue(
      { availability: "unavailable", reason: null, before: null, after: null, files: [] },
    );
    renderPanel(
      detail({ status: "failed", error: "怪问题", failureKind: "unknown" }),
      false,
    );

    expect(screen.getByText("未知失败")).toBeTruthy();
    const row = screen.getByText("失败分类").closest(".detail-row");
    expect(row).not.toBeNull();
    // 建议动作统一渲染为 `.muted.small` 并带 ` · ` 分隔；unknown 不应出现。
    expect(row!.querySelector(".muted.small")).toBeNull();
    expect(row!.textContent).not.toContain("·");
  });

  it("没有失败分类时不渲染分类行", () => {
    vi.spyOn(api.runs, "changes").mockResolvedValue(
      { availability: "unavailable", reason: null, before: null, after: null, files: [] },
    );
    renderPanel(detail(), false);

    expect(screen.queryByText("失败分类")).toBeNull();
  });
});

describe("RunDetailPanel 模型尝试", () => {
  function unavailableChanges() {
    return {
      availability: "unavailable" as const,
      reason: null,
      before: null,
      after: null,
      files: [],
    };
  }

  it("换路运行展示最终模型、已切换原因与两次尝试", () => {
    vi.spyOn(api.runs, "changes").mockResolvedValue(unavailableChanges());
    renderPanel(
      detail({
        modelId: "backup",
        modelAttempts: [
          { model: "primary", failureKind: "quota", error: "额度耗尽" },
          { model: "backup", failureKind: null, error: null },
        ],
      }),
      false,
    );

    expect(screen.getByText("最终模型")).toBeTruthy();
    expect(screen.getByText("已切换")).toBeTruthy();
    const modelRow = screen.getByText("最终模型").closest(".detail-row");
    expect(modelRow).not.toBeNull();
    expect(modelRow!.textContent).toContain("backup");
    expect(modelRow!.textContent).toContain("额度不足");

    const attempts = screen.getByLabelText("模型尝试");
    const summary = attempts.querySelector("summary");
    expect(summary?.textContent).toBe("模型尝试2");
    expect(
      within(attempts).getByText("primary").closest("li")!.className,
    ).toContain("is-status");
    expect(
      within(attempts).getByText("backup").closest("li")!.className,
    ).not.toContain("is-status");
    expect(screen.getByText("额度耗尽")).toBeTruthy();
    expect(within(attempts).getByText("额度不足")).toBeTruthy();
    expect(screen.getByText("成功")).toBeTruthy();
  });

  it("单次成功运行只展示最终模型，不渲染已切换与尝试列表", () => {
    vi.spyOn(api.runs, "changes").mockResolvedValue(unavailableChanges());
    renderPanel(
      detail({
        modelId: "primary",
        modelAttempts: [
          { model: "primary", failureKind: null, error: null },
        ],
      }),
      false,
    );

    expect(screen.getByText("最终模型")).toBeTruthy();
    expect(screen.queryByText("已切换")).toBeNull();
    expect(screen.queryByLabelText("模型尝试")).toBeNull();
    expect(screen.getAllByText("primary")).toHaveLength(1);
  });

  it("旧运行缺少模型字段时不渲染最终模型行", () => {
    vi.spyOn(api.runs, "changes").mockResolvedValue(unavailableChanges());
    renderPanel(detail({ modelId: null, modelAttempts: null }), false);

    expect(screen.queryByText("最终模型")).toBeNull();
    expect(screen.queryByLabelText("模型尝试")).toBeNull();
  });

  it("运行中换路时最后一次尝试标记进行中", () => {
    renderPanel(
      detail({
        status: "running",
        finishedAt: null,
        modelId: "backup",
        modelAttempts: [
          { model: "primary", failureKind: "provider", error: "上游 502" },
          { model: "backup", failureKind: null, error: null },
        ],
      }),
      true,
    );

    expect(screen.getByText("进行中")).toBeTruthy();
    const attempts = screen.getByLabelText("模型尝试");
    expect(attempts.querySelector("summary")?.textContent).toBe("模型尝试2");
  });
});
describe("RunDetailPanel 活动组", () => {
  function sampleActivities(): RunActivity[] {
    return [
      {
        runId: 7,
        seq: 1,
        kind: "reasoning",
        title: "思考",
        detail: "先读文件",
        at: 1_100,
      },
      {
        runId: 7,
        seq: 2,
        kind: "tool",
        title: "调用 shell",
        detail: "cargo test",
        toolCallId: "t1",
        toolName: "shell",
        input: '{"command":"cargo test"}',
        at: 1_200,
      },
      {
        runId: 7,
        seq: 3,
        kind: "tool",
        title: "shell 完成",
        detail: "通过",
        toolCallId: "t1",
        ok: true,
        at: 1_300,
      },
    ];
  }

  const unavailableChanges: RunChanges = {
    availability: "unavailable",
    reason: null,
    before: null,
    after: null,
    files: [],
  };

  it("运行中尾组显示当前活动摘要，展开可查看各项", () => {
    vi.spyOn(api.runs, "changes").mockResolvedValue(unavailableChanges);
    renderPanel(
      detail({ status: "running" }),
      true,
      new Map(),
      sampleActivities(),
    );

    expect(screen.getByRole("region", { name: "运行活动" })).toBeTruthy();
    const head = document.querySelector(
      "button.activity-group-head",
    ) as HTMLButtonElement;
    expect(head.getAttribute("aria-expanded")).toBe("false");
    const preview = document.querySelector(".activity-group-preview");
    expect(preview?.textContent).toContain("已执行");
    expect(preview?.textContent).toContain("cargo test");
    expect(preview?.querySelector(".activity-shimmer")).not.toBeNull();
    expect(document.querySelector(".activity-group-rail")).toBeNull();

    fireEvent.click(head);
    expect(head.getAttribute("aria-expanded")).toBe("true");
    expect(
      document.querySelectorAll(".activity-group-rail .activity-collapsible"),
    ).toHaveLength(2);
    expect(
      document.querySelector(".activity-group-rail .activity-reasoning-head")
        ?.textContent,
    ).toContain("思考");
    expect(
      document.querySelector(".activity-group-rail .activity-tool-head")
        ?.textContent,
    ).toContain("cargo test");
  });

  it("运行中仅最后一个活动块展示运行态，较早活动块按完成态渲染", () => {
    vi.spyOn(api.runs, "changes").mockResolvedValue(unavailableChanges);
    const progress: Message = {
      id: 33,
      roomId: 3,
      seq: 2,
      senderType: "agent",
      senderAgentId: 11,
      status: "final",
      kind: "progress",
      runId: 7,
      content: "阶段总结",
      taskId: null,
      createdAt: 1_250,
    };
    // 消息把活动切成两块：较早块是思考+未配对工具，最后一块是工具结果。
    renderPanel(
      detail({ status: "running" }),
      true,
      new Map(),
      sampleActivities(),
      [progress],
    );

    const groups = [
      ...document.querySelectorAll(".activity-group"),
    ] as HTMLElement[];
    expect(groups).toHaveLength(2);
    // 较早活动块不在运行态：显示完成统计而不是当前活动摘要。
    expect(groups[0]!.querySelector(".activity-group-preview")).toBeNull();
    expect(
      groups[0]!.querySelector(".activity-group-statistics")?.textContent,
    ).toBe("已执行 1 命令");
    // 最后活动块是运行中尾段（单条工具结果行）。
    expect(
      groups[1]!.querySelector(".activity-tool-head .activity-label")
        ?.textContent,
    ).toBe("已执行");
  });

  it("历史运行默认收起并显示统计行", () => {
    vi.spyOn(api.runs, "changes").mockResolvedValue(unavailableChanges);
    renderPanel(detail(), false, new Map(), sampleActivities());

    const head = document.querySelector(
      "button.activity-group-head",
    ) as HTMLButtonElement;
    expect(head.getAttribute("aria-expanded")).toBe("false");
    expect(
      document.querySelector(".activity-group-statistics")?.textContent,
    ).toBe("已执行 1 命令");
    expect(document.querySelector(".activity-group-rail")).toBeNull();
  });

  it("阶段总结按普通文本直接输出，不显示角色标签", () => {
    vi.spyOn(api.runs, "changes").mockResolvedValue({
      availability: "unavailable",
      reason: null,
      before: null,
      after: null,
      files: [],
    });
    const progress: Message = {
      id: 31,
      roomId: 3,
      seq: 1,
      senderType: "agent",
      senderAgentId: 11,
      status: "final",
      kind: "progress",
      runId: 7,
      content: "正在整理资料",
      taskId: null,
      createdAt: 1_500,
    };
    renderPanel(detail(), false, new Map(), [], [progress]);

    expect(screen.getByText("正在整理资料")).toBeTruthy();
    expect(screen.queryByText("阶段总结")).toBeNull();
  });
});
