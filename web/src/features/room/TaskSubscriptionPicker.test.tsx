// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Task } from "@moon/shared";
import { api } from "../../api/client";
import { TaskSubscriptionPicker } from "./TaskSubscriptionPicker";

vi.mock("../../api/client", () => ({
  api: {
    tasks: {
      list: vi.fn(),
      threadSubscriptions: vi.fn(),
      subscribeThread: vi.fn(),
      unsubscribeThread: vi.fn(),
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

vi.mock("../../runtime", () => ({
  deviceScope: vi.fn(() => null),
}));

function task(overrides: Partial<Task>): Task {
  return {
    id: 1,
    roomId: 9,
    title: "任务",
    description: "",
    status: "in_progress",
    priority: "normal",
    assigneeAgentId: null,
    dueAt: null,
    scheduledAt: null,
    plan: null,
    createdByAgentId: null,
    createdAt: 1,
    updatedAt: 1,
    worktreePath: null,
    worktreeBranch: null,
    sourceKind: null,
    sourceRef: null,
    sourceActor: null,
    policyVersion: null,
    rules: "",
    ...overrides,
  };
}

beforeEach(() => {
  vi.mocked(api.tasks.list).mockResolvedValue([
    task({ id: 1, title: "登录修复", status: "in_progress" }),
    task({ id: 2, title: "已取消", status: "cancelled" }),
    task({ id: 3, title: "验收卡片", status: "review" }),
  ]);
  vi.mocked(api.tasks.threadSubscriptions).mockResolvedValue([
    { id: 7, taskId: 3, threadRootId: 11, createdAt: 1 },
  ]);
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("TaskSubscriptionPicker", () => {
  it("显示已绑定任务并可解绑", async () => {
    render(<TaskSubscriptionPicker roomId={9} threadRootId={11} />);

    expect(await screen.findByText("验收卡片")).toBeTruthy();
    expect(screen.queryByText("未关联任务；话题消息不会自动交付。")).toBeNull();
    vi.mocked(api.tasks.unsubscribeThread).mockResolvedValue({ removed: true });

    fireEvent.click(screen.getByLabelText("解绑 验收卡片"));
    await waitFor(() => {
      expect(api.tasks.unsubscribeThread).toHaveBeenCalledWith(3, 11);
    });
  });

  it("打开菜单只列出可绑定任务并完成绑定", async () => {
    vi.mocked(api.tasks.subscribeThread).mockResolvedValue({
      id: 8,
      taskId: 1,
      threadRootId: 11,
      createdAt: 1,
    });
    render(<TaskSubscriptionPicker roomId={9} threadRootId={11} />);
    await screen.findByText("验收卡片");

    fireEvent.click(screen.getByText("选择任务"));
    expect(screen.getByText("#1 登录修复")).toBeTruthy();
    expect(screen.queryByText("#2 已取消")).toBeNull();
    expect(screen.queryByText("#3 验收卡片")).toBeNull();

    fireEvent.click(screen.getByText("#1 登录修复"));
    await waitFor(() => {
      expect(api.tasks.subscribeThread).toHaveBeenCalledWith(1, 11);
    });
  });

  it("加载失败显示可读错误", async () => {
    vi.mocked(api.tasks.list).mockRejectedValue(new Error("网络失败"));
    render(<TaskSubscriptionPicker roomId={9} threadRootId={11} />);

    expect(await screen.findByText("网络失败")).toBeTruthy();
  });
});
