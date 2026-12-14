// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryRouter } from "react-router-dom";
import { api } from "../api/client";
import type {
  WorkflowDefinition,
  WorkflowRun,
  WorkflowRunDetail,
  WorkflowTrigger,
} from "../api/client";
import WorkflowsPage from "./WorkflowsPage";

vi.mock("../api/client", () => ({
  api: {
    workflows: {
      definitions: vi.fn(),
      listRuns: vi.fn(),
      getRun: vi.fn(),
      start: vi.fn(),
      resume: vi.fn(),
      cancel: vi.fn(),
      answer: vi.fn(),
      signal: vi.fn(),
    },
    workflowTriggers: {
      list: vi.fn(),
      create: vi.fn(),
      remove: vi.fn(),
    },
    rooms: { list: vi.fn() },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

const DEFINITIONS: WorkflowDefinition[] = [
  {
    name: "demo",
    version: 1,
    file: "demo.js",
    scriptHash: "hash",
    valid: true,
    error: null,
  },
  {
    name: "broken.js",
    version: 0,
    file: "broken.js",
    scriptHash: "hash",
    valid: false,
    error: "脚本没有注册 workflow",
  },
];

function run(overrides: Partial<WorkflowRun> = {}): WorkflowRun {
  return {
    id: 7,
    name: "demo",
    version: 1,
    scriptHash: "hash",
    roomId: 1,
    status: "paused",
    title: "演示",
    payload: null,
    result: null,
    error: null,
    createdAt: 1,
    updatedAt: 2,
    endedAt: null,
    triggerId: null,
    ...overrides,
  };
}

function detailWith(step: WorkflowRunDetail["steps"][number]): WorkflowRunDetail {
  return { run: run(), steps: [step] };
}

beforeEach(() => {
  vi.mocked(api.workflows.definitions).mockResolvedValue(DEFINITIONS);
  vi.mocked(api.workflows.listRuns).mockResolvedValue([run()]);
  vi.mocked(api.workflows.getRun).mockResolvedValue(detailWith({
    id: 1,
    runId: 7,
    name: "confirm",
    kind: "ask",
    status: "waiting",
    input: { question: "继续吗？", options: ["是", "否"] },
    result: null,
    error: null,
    startedAt: 1,
    finishedAt: null,
  }));
  vi.mocked(api.workflows.start).mockResolvedValue(run());
  vi.mocked(api.workflows.answer).mockResolvedValue(run());
  vi.mocked(api.workflows.signal).mockResolvedValue(run());
  vi.mocked(api.workflows.resume).mockResolvedValue(run());
  vi.mocked(api.workflows.cancel).mockResolvedValue(run());
  vi.mocked(api.workflowTriggers.list).mockResolvedValue([]);
  vi.mocked(api.workflowTriggers.create).mockResolvedValue({
    trigger: {
      id: 3,
      workflowName: "demo",
      version: 1,
      roomId: 1,
      name: "CI",
      createdAt: 1,
      lastTriggeredAt: null,
      callbackUrl: null,
    },
    token: "secret-token",
  });
  vi.mocked(api.workflowTriggers.remove).mockResolvedValue(undefined);
  vi.mocked(api.rooms.list).mockResolvedValue([
    {
      id: 1,
      name: "房间 A",
      roomType: "group",
      workspaceDir: ".",
      workspaceDirs: ["."],
      moderatorAgentId: null,
      memberIds: [],
      noMentionMode: "mentioned",
      discussionMaxRounds: 5,
      permissionMode: "auto",
      createdAt: 1,
      lastActivityAt: null,
    },
  ]);
  render(
    <MemoryRouter initialEntries={["/workflows"]}>
      <WorkflowsPage />
    </MemoryRouter>,
  );
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("WorkflowsPage", () => {
  it("renders definitions, runs and broken scripts", async () => {
    expect(await screen.findByText("demo")).toBeTruthy();
    expect(screen.getByText("脚本没有注册 workflow")).toBeTruthy();
    expect(await screen.findByText(/运行中|已暂停/)).toBeTruthy();
  });

  it("starts a run with parsed payload", async () => {
    await screen.findByText("demo");
    fireEvent.change(screen.getByLabelText("payload（JSON）"), {
      target: { value: '{"env":"prod"}' },
    });
    fireEvent.click(screen.getByRole("button", { name: "启动" }));
    await waitFor(() => {
      expect(api.workflows.start).toHaveBeenCalledWith("demo", 1, {
        env: "prod",
      });
    });
  });

  it("answers a waiting ask step", async () => {
    await screen.findByText("demo");
    fireEvent.click(screen.getByRole("button", { name: /#7 演示/ }));
    expect(await screen.findByText("继续吗？")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "是" }));
    await waitFor(() => {
      expect(api.workflows.answer).toHaveBeenCalledWith(7, "confirm", "是");
    });
  });

  it("sends a signal for a waiting wait step", async () => {
    vi.mocked(api.workflows.getRun).mockResolvedValue(
      detailWith({
        id: 2,
        runId: 7,
        name: "go",
        kind: "wait",
        status: "waiting",
        input: null,
        result: null,
        error: null,
        startedAt: 1,
        finishedAt: null,
      }),
    );
    await screen.findByText("demo");
    fireEvent.click(screen.getByRole("button", { name: /#7 演示/ }));
    expect(await screen.findByText("等待信号：go")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("signal payload（JSON）"), {
      target: { value: '{"ready":true}' },
    });
    fireEvent.click(screen.getByRole("button", { name: "发送信号" }));
    await waitFor(() => {
      expect(api.workflows.signal).toHaveBeenCalledWith(7, "go", {
        ready: true,
      });
    });
  });

  it("creates a trigger and shows the token once", async () => {
    await screen.findByText("demo");
    fireEvent.change(screen.getByLabelText("名称"), {
      target: { value: "CI" },
    });
    fireEvent.click(screen.getByRole("button", { name: "创建触发器" }));
    expect(await screen.findByText("secret-token")).toBeTruthy();
    expect(api.workflowTriggers.create).toHaveBeenCalledWith(1, {
      name: "CI",
      workflowName: "demo",
    });
    fireEvent.click(screen.getByRole("button", { name: "我已保存" }));
    expect(screen.queryByText("secret-token")).toBeNull();
  });

  it("resumes and cancels a paused run", async () => {
    vi.mocked(api.workflows.getRun).mockResolvedValue(
      detailWith({
        id: 9,
        runId: 7,
        name: "after",
        kind: "step",
        status: "done",
        input: null,
        result: null,
        error: null,
        startedAt: 1,
        finishedAt: 2,
      }),
    );
    await screen.findByText("demo");
    fireEvent.click(screen.getByRole("button", { name: /#7 演示/ }));
    fireEvent.click(await screen.findByRole("button", { name: "恢复" }));
    await waitFor(() => {
      expect(api.workflows.resume).toHaveBeenCalledWith(7);
    });
    fireEvent.click(screen.getByRole("button", { name: "取消" }));
    await waitFor(() => {
      expect(api.workflows.cancel).toHaveBeenCalledWith(7);
    });
  });

  it("shows an action error when answering fails", async () => {
    vi.mocked(api.workflows.answer).mockRejectedValue(new Error("回答失败"));
    await screen.findByText("demo");
    fireEvent.click(screen.getByRole("button", { name: /#7 演示/ }));
    expect(await screen.findByText("继续吗？")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "是" }));
    expect(await screen.findByText("回答失败")).toBeTruthy();
  });

  it("removes a trigger", async () => {
    const trigger: WorkflowTrigger = {
      id: 5,
      workflowName: "demo",
      version: 1,
      roomId: 1,
      name: "CI",
      createdAt: 1,
      lastTriggeredAt: null,
      callbackUrl: null,
    };
    vi.mocked(api.workflowTriggers.list).mockResolvedValue([trigger]);
    cleanup();
    render(
      <MemoryRouter initialEntries={["/workflows"]}>
        <WorkflowsPage />
      </MemoryRouter>,
    );
    expect(await screen.findByText("CI")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "删除" }));
    await waitFor(() => {
      expect(api.workflowTriggers.remove).toHaveBeenCalledWith(5);
    });
  });

  it("shows empty states when there is nothing to list", async () => {
    vi.mocked(api.workflows.definitions).mockResolvedValue([]);
    vi.mocked(api.workflows.listRuns).mockResolvedValue([]);
    cleanup();
    render(
      <MemoryRouter initialEntries={["/workflows"]}>
        <WorkflowsPage />
      </MemoryRouter>,
    );
    expect(await screen.findByText("还没有工作流")).toBeTruthy();
    expect(screen.getByText("还没有运行")).toBeTruthy();
    expect(await screen.findByText("该房间还没有触发器。")).toBeTruthy();
  });

  it("shows a load error", async () => {
    cleanup();
    vi.mocked(api.workflows.definitions).mockRejectedValue(
      new Error("定义加载失败"),
    );
    render(
      <MemoryRouter initialEntries={["/workflows"]}>
        <WorkflowsPage />
      </MemoryRouter>,
    );
    expect(await screen.findByText("定义加载失败")).toBeTruthy();
  });
});
