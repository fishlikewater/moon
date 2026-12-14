// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Task } from "@moon/shared";
import { api } from "../api/client";
import TaskWorktreeSection from "./TaskWorktreeSection";

vi.mock("../api/client", () => ({
  api: {
    tasks: {
      worktree: vi.fn(),
      mergeWorktree: vi.fn(),
      removeWorktree: vi.fn(),
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

function task(overrides: Partial<Task> = {}): Task {
  return {
    id: 31,
    roomId: 4,
    title: "隔离任务",
    description: "",
    status: "review",
    priority: "normal",
    assigneeAgentId: null,
    dueAt: null,
    scheduledAt: null,
    plan: null,
    createdByAgentId: null,
    worktreePath: "/data/worktrees/task-31",
    worktreeBranch: "moon/task-31",
    sourceKind: null,
    sourceRef: null,
    sourceActor: null,
    policyVersion: null,
    rules: "",
    createdAt: 1,
    updatedAt: 1,
    ...overrides,
  };
}

const cleanStatus = {
  path: "/data/worktrees/task-31",
  branch: "moon/task-31",
  exists: true,
  dirty: false,
};

describe("TaskWorktreeSection", () => {
  beforeEach(() => {
    vi.mocked(api.tasks.worktree).mockReset();
    vi.mocked(api.tasks.mergeWorktree).mockReset();
    vi.mocked(api.tasks.removeWorktree).mockReset();
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("未启用时不请求状态接口", () => {
    render(
      <TaskWorktreeSection
        task={task({ worktreePath: null, worktreeBranch: null })}
      />,
    );

    expect(screen.getByText(/未启用/)).toBeTruthy();
    expect(api.tasks.worktree).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "合并到主分支" })).toBeNull();
  });

  it("展示状态，合并必须确认后才调用接口", async () => {
    vi.mocked(api.tasks.worktree).mockResolvedValue(cleanStatus);
    vi.mocked(api.tasks.mergeWorktree).mockResolvedValue({ merged: true });

    render(<TaskWorktreeSection task={task()} />);

    expect(await screen.findByText("干净")).toBeTruthy();
    expect(screen.getByText("moon/task-31")).toBeTruthy();
    expect(screen.getByText("/data/worktrees/task-31")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "合并到主分支" }));
    const confirm = screen.getByRole("alertdialog", { name: "确认 worktree 操作" });
    expect(api.tasks.mergeWorktree).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "确认合并" }));
    await waitFor(() =>
      expect(api.tasks.mergeWorktree).toHaveBeenCalledWith(31),
    );
    await waitFor(() =>
      expect(screen.queryByRole("alertdialog")).toBeNull(),
    );
    expect(confirm).toBeTruthy();
    expect(screen.getByRole("status").textContent).toContain("合并回主工作区");
  });

  it("合并冲突展示服务端错误且不显示成功提示", async () => {
    vi.mocked(api.tasks.worktree).mockResolvedValue(cleanStatus);
    vi.mocked(api.tasks.mergeWorktree).mockRejectedValue(
      new Error("合并存在冲突，主工作区未改动"),
    );

    render(<TaskWorktreeSection task={task()} />);

    await screen.findByText("干净");
    fireEvent.click(screen.getByRole("button", { name: "合并到主分支" }));
    fireEvent.click(screen.getByRole("button", { name: "确认合并" }));

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe("合并存在冲突，主工作区未改动");
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.getByRole("button", { name: "合并到主分支" })).toBeTruthy();
  });

  it("清理后切换到已清理状态", async () => {
    vi.mocked(api.tasks.worktree).mockResolvedValue(cleanStatus);
    vi.mocked(api.tasks.removeWorktree).mockResolvedValue({ removed: true });

    render(<TaskWorktreeSection task={task()} />);

    await screen.findByText("干净");
    fireEvent.click(screen.getByRole("button", { name: "清理 worktree" }));
    expect(api.tasks.removeWorktree).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "确认清理" }));

    await waitFor(() =>
      expect(api.tasks.removeWorktree).toHaveBeenCalledWith(31),
    );
    expect(
      (await screen.findByRole("status")).textContent,
    ).toContain("已清理任务 worktree");
    expect(screen.queryByRole("button", { name: "清理 worktree" })).toBeNull();
  });

  it("合并成功后焦点归还触发按钮", async () => {
    vi.mocked(api.tasks.worktree).mockResolvedValue(cleanStatus);
    vi.mocked(api.tasks.mergeWorktree).mockResolvedValue({ merged: true });

    render(<TaskWorktreeSection task={task()} />);

    await screen.findByText("干净");
    const trigger = screen.getByRole("button", { name: "合并到主分支" });
    fireEvent.click(trigger);
    fireEvent.click(screen.getByRole("button", { name: "确认合并" }));

    await waitFor(() =>
      expect(document.activeElement?.textContent).toBe("合并到主分支"),
    );
  });

  it("切换任务时清掉上一任务的已清理状态", async () => {
    vi.mocked(api.tasks.worktree).mockResolvedValue(cleanStatus);
    vi.mocked(api.tasks.removeWorktree).mockResolvedValue({ removed: true });

    const { rerender } = render(<TaskWorktreeSection task={task()} />);
    await screen.findByText("干净");
    fireEvent.click(screen.getByRole("button", { name: "清理 worktree" }));
    fireEvent.click(screen.getByRole("button", { name: "确认清理" }));
    await screen.findByText(/已清理任务 worktree/);

    rerender(<TaskWorktreeSection task={task({ id: 32 })} />);
    expect(screen.queryByText(/已清理任务 worktree/)).toBeNull();
    expect(screen.getByRole("button", { name: "合并到主分支" })).toBeTruthy();
  });

  it("任务进行中禁用合并与清理", async () => {
    vi.mocked(api.tasks.worktree).mockResolvedValue(cleanStatus);

    render(<TaskWorktreeSection task={task({ status: "in_progress" })} />);

    await screen.findByText("干净");
    expect(screen.getByText("任务进行中，结束后可合并或清理。")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "合并到主分支" })).toBeNull();
  });
});
