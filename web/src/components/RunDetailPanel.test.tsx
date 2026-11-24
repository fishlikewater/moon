// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type {
  Agent,
  AgentRun,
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
      { path: "src/a.txt", status: "M", insertions: 3, deletions: 1, binary: false },
      { path: "src/new.txt", status: "A", insertions: 2, deletions: 0, binary: false },
      { path: "logo.png", status: "D", insertions: null, deletions: null, binary: true },
    ],
  };
}

function renderPanel(
  nextDetail: RunDetailResponse,
  running: boolean,
  agentById: ReadonlyMap<number, Agent> = new Map(),
) {
  return render(
    <RunDetailPanel
      activeRuns={[]}
      recentRuns={[nextDetail.run]}
      selectedRunId={nextDetail.run.id}
      detail={nextDetail}
      activities={[]}
      messages={[]}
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
