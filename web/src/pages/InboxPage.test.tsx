// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MemoryRouter } from "react-router-dom";
import type { InboxItem, InboxResponse } from "@moon/shared";
import { api } from "../api/client";
import { deviceScope } from "../runtime";
import InboxPage from "./InboxPage";

vi.mock("../api/client", () => ({
  api: {
    inbox: {
      list: vi.fn(),
      counts: vi.fn(),
      done: vi.fn(),
      snooze: vi.fn(),
    },
    rooms: {
      retryInteraction: vi.fn(),
      abandonInteraction: vi.fn(),
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

vi.mock("../runtime", () => ({
  deviceScope: vi.fn(() => null),
}));

function item(overrides: Partial<InboxItem> = {}): InboxItem {
  return {
    key: "run:2:failed",
    roomId: 1,
    roomName: "房间 A",
    agentId: 1,
    agentName: "小助手",
    reason: "failed",
    section: "needs_you",
    createdAt: Date.now() - 60_000,
    unreadCount: 0,
    interactionId: null,
    interactionStatus: null,
    runId: 2,
    snoozedUntil: null,
    ...overrides,
  };
}

function response(items: InboxItem[]): InboxResponse {
  return {
    items,
    counts: {
      needsYou: items.filter((entry) => entry.section === "needs_you").length,
      running: items.filter((entry) => entry.section === "running").length,
      snoozed: items.filter((entry) => entry.section === "snoozed").length,
      done: items.filter((entry) => entry.section === "done").length,
    },
  };
}

function renderPage(data: InboxResponse) {
  vi.mocked(api.inbox.list).mockResolvedValue(data);
  render(
    <MemoryRouter>
      <InboxPage />
    </MemoryRouter>,
  );
}

function rowFor(roomName: string): HTMLElement {
  const article = screen.getByText(roomName).closest("article");
  if (article === null) {
    throw new Error(`未找到房间行：${roomName}`);
  }
  return article;
}

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  vi.mocked(deviceScope).mockReturnValue(null);
});

describe("InboxPage", () => {
  it("渲染四分区，默认展开需要你与进行中", async () => {
    const needs = item();
    const running = item({
      key: "run:1:running",
      roomName: "房间 B",
      reason: "running",
      section: "running",
      interactionStatus: null,
    });
    const snoozed = item({
      key: "room:1:unread",
      roomName: "房间 C",
      reason: "unread",
      section: "snoozed",
      unreadCount: 3,
      agentId: null,
      agentName: null,
      snoozedUntil: Date.now() + 3_600_000,
    });
    renderPage(response([needs, running, snoozed]));

    expect(await screen.findByText("房间 A")).toBeTruthy();
    expect(screen.getAllByText("需要你").length).toBeGreaterThan(0);
    expect(screen.getAllByText("进行中").length).toBeGreaterThan(0);
    expect(screen.getByText("稍后处理")).toBeTruthy();
    expect(screen.getByText("已处理")).toBeTruthy();
    expect(screen.getByText("失败")).toBeTruthy();
    expect(screen.getAllByText("小助手").length).toBeGreaterThan(0);
    expect(screen.queryByText("未读")).toBeNull();

    fireEvent.click(screen.getByText("稍后处理"));
    expect(await screen.findByText("未读")).toBeTruthy();
    expect(screen.getByText("3")).toBeTruthy();
  });

  it("完成调用 done 并重新拉取", async () => {
    const failed = item();
    const done = { ...failed, section: "done" as const };
    vi.mocked(api.inbox.list)
      .mockResolvedValueOnce(response([failed]))
      .mockResolvedValueOnce(response([done]));
    vi.mocked(api.inbox.done).mockResolvedValue(done);
    render(
      <MemoryRouter>
        <InboxPage />
      </MemoryRouter>,
    );

    await screen.findByText("房间 A");
    const row = rowFor("房间 A");
    fireEvent.click(within(row).getByText("完成"));
    await waitFor(() =>
      expect(api.inbox.done).toHaveBeenCalledWith("run:2:failed"),
    );
    expect(
      await screen.findByText("现在没有需要你处理的事项", undefined, {
        timeout: 2000,
      }),
    ).toBeTruthy();
  });

  it("稍后菜单写入三档时长", async () => {
    const failed = item();
    vi.mocked(api.inbox.list).mockResolvedValue(response([failed]));
    vi.mocked(api.inbox.snooze).mockResolvedValue(failed);
    render(
      <MemoryRouter>
        <InboxPage />
      </MemoryRouter>,
    );

    await screen.findByText("房间 A");
    fireEvent.click(within(rowFor("房间 A")).getByText("稍后"));
    fireEvent.click(screen.getByText("1 小时"));
    await waitFor(() =>
      expect(api.inbox.snooze).toHaveBeenCalledWith("run:2:failed", "1h"),
    );
  });

  it("无主交互显示重新运行与放弃", async () => {
    const orphan = item({
      key: "interaction:9",
      reason: "approval",
      interactionId: 9,
      interactionStatus: "orphaned",
      runId: 3,
    });
    vi.mocked(api.inbox.list).mockResolvedValue(response([orphan]));
    vi.mocked(api.rooms.retryInteraction).mockResolvedValue({} as never);
    vi.mocked(api.rooms.abandonInteraction).mockResolvedValue({
      abandoned: true,
      interactionId: 9,
    });
    render(
      <MemoryRouter>
        <InboxPage />
      </MemoryRouter>,
    );

    await screen.findByText("房间 A");
    const row = rowFor("房间 A");
    fireEvent.click(within(row).getByText("重新运行"));
    await waitFor(() =>
      expect(api.rooms.retryInteraction).toHaveBeenCalledWith(1, 9),
    );

    fireEvent.click(within(row).getByText("放弃"));
    await waitFor(() =>
      expect(api.rooms.abandonInteraction).toHaveBeenCalledWith(1, 9),
    );
  });

  it("待处理交互只能去房间处理，不显示完成", async () => {
    const pending = item({
      key: "interaction:10",
      reason: "approval",
      interactionId: 10,
      interactionStatus: "pending",
    });
    renderPage(response([pending]));

    await screen.findByText("房间 A");
    const row = rowFor("房间 A");
    expect(within(row).getByText("去处理")).toBeTruthy();
    expect(within(row).queryByText("完成")).toBeNull();
  });

  it("首次加载失败只显示错误，不保留骨架", async () => {
    vi.mocked(api.inbox.list).mockRejectedValue(new Error("offline"));
    render(
      <MemoryRouter>
        <InboxPage />
      </MemoryRouter>,
    );

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("offline");
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("操作失败显示错误并保留旧列表", async () => {
    const failed = item();
    vi.mocked(api.inbox.list).mockResolvedValue(response([failed]));
    vi.mocked(api.inbox.done).mockRejectedValue(new Error("offline"));
    render(
      <MemoryRouter>
        <InboxPage />
      </MemoryRouter>,
    );

    await screen.findByText("房间 A");
    fireEvent.click(within(rowFor("房间 A")).getByText("完成"));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("offline");
    expect(screen.getByText("房间 A")).toBeTruthy();
  });

  it("只读设备禁用完成与稍后并显示提示", async () => {
    vi.mocked(deviceScope).mockReturnValue("read_only");
    const pending = item({
      key: "interaction:10",
      roomName: "房间 B",
      reason: "approval",
      interactionId: 10,
      interactionStatus: "pending",
    });
    renderPage(response([item(), pending]));

    expect(
      await screen.findByText(
        "此设备为只读权限：完成、稍后、重试与放弃不可用。",
      ),
    ).toBeTruthy();
    const row = rowFor("房间 A");
    expect(
      (within(row).getByText("完成") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (within(row).getByText("稍后") as HTMLButtonElement).disabled,
    ).toBe(true);
    fireEvent.click(within(row).getByText("完成"));
    expect(api.inbox.done).not.toHaveBeenCalled();

    // 只读限制只落在写操作上，待处理交互仍可回房间回答。
    const pendingRow = rowFor("房间 B");
    expect(within(pendingRow).getByText("去处理")).toBeTruthy();
    expect(within(pendingRow).queryByText("完成")).toBeNull();
  });

  it("可操作设备保持完成与稍后可用", async () => {
    vi.mocked(deviceScope).mockReturnValue("operable");
    renderPage(response([item()]));

    await screen.findByText("房间 A");
    const row = rowFor("房间 A");
    expect(
      (within(row).getByText("完成") as HTMLButtonElement).disabled,
    ).toBe(false);
    expect(
      (within(row).getByText("稍后") as HTMLButtonElement).disabled,
    ).toBe(false);
    expect(screen.queryByText(/此设备为只读权限/)).toBeNull();
  });

  it("只读设备禁用无主交互的重新运行与放弃", async () => {
    vi.mocked(deviceScope).mockReturnValue("read_only");
    const orphan = item({
      key: "interaction:9",
      reason: "approval",
      interactionId: 9,
      interactionStatus: "orphaned",
      runId: 3,
    });
    renderPage(response([orphan]));

    await screen.findByText("房间 A");
    const row = rowFor("房间 A");
    expect(
      (within(row).getByText("重新运行") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (within(row).getByText("放弃") as HTMLButtonElement).disabled,
    ).toBe(true);
  });
});
