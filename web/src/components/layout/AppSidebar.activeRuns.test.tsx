// @vitest-environment jsdom
import { act, cleanup, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent, Room } from "@moon/shared";
import { AppSidebar } from "./AppSidebar";
import type { NavSummary } from "../../useNavSummary";

const env = vi.hoisted(() => ({
  agents: vi.fn(),
  rooms: vi.fn(),
  active: vi.fn(),
}));

vi.mock("../../api/client", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../api/client")>();
  return {
    ...actual,
    api: {
      ...actual.api,
      agents: { ...actual.api.agents, list: env.agents },
      rooms: { ...actual.api.rooms, list: env.rooms },
      runs: { ...actual.api.runs, active: env.active },
    },
  };
});

const summary: NavSummary = {
  agentCount: 2,
  roomCount: 0,
  recentRooms: [],
  roomOverviews: {},
  inboxNeedsYou: null,
};

function agent(id: number, name: string): Agent {
  return {
    id,
    name,
    persona: `${name} 的人设`,
    harness: "fake",
    modelConfig: null,
    builtinRole: null,
    customHarnessId: null,
    workspaceDir: null,
    createdAt: id,
  };
}

function directRoom(id: number, agentId: number): Room {
  return {
    id,
    name: `与智能体 ${agentId} 对话`,
    roomType: "direct",
    workspaceDir: `E:/tmp/direct-${id}`,
    workspaceDirs: [`E:/tmp/direct-${id}`],
    moderatorAgentId: null,
    memberIds: [agentId],
    noMentionMode: "mentioned",
    discussionMaxRounds: 5,
    permissionMode: "auto",
    createdAt: id,
    lastActivityAt: null,
  };
}

function renderSidebar() {
  return render(
    <MemoryRouter initialEntries={["/agents"]}>
      <AppSidebar brand={<span>Moon</span>} summary={summary} />
    </MemoryRouter>,
  );
}

describe("AppSidebar 运行点读取服务端活跃运行", () => {
  beforeEach(() => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    env.agents.mockResolvedValue([agent(1, "小助手"), agent(2, "审稿人")]);
    env.rooms.mockResolvedValue([directRoom(42, 1), directRoom(43, 2)]);
  });

  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    vi.useRealTimers();
  });

  it("按 roomId 只给运行中的直聊显示运行点", async () => {
    env.active.mockResolvedValue([{ roomId: 42 }]);

    renderSidebar();

    const dot = await screen.findByLabelText("正在运行");
    expect(dot.closest("a")?.getAttribute("href")).toBe("/chat/room/42");
    expect(screen.getAllByLabelText("正在运行")).toHaveLength(1);
  });

  it("运行结束后下一次轮询移除运行点", async () => {
    env.active.mockResolvedValue([{ roomId: 42 }]);
    renderSidebar();
    await screen.findByLabelText("正在运行");

    env.active.mockResolvedValue([]);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(30_000);
    });

    expect(screen.queryByLabelText("正在运行")).toBeNull();
    expect(screen.getByText("小助手")).toBeTruthy();
  });

  it("慢轮询不能把已结束的直聊重新标为运行中", async () => {
    let release!: (runs: { roomId: number }[]) => void;
    const slow = new Promise<{ roomId: number }[]>((resolve) => { release = resolve; });
    env.active.mockResolvedValueOnce([{ roomId: 42 }]).mockReturnValueOnce(slow).mockResolvedValue([]);
    renderSidebar();
    await screen.findByLabelText("正在运行");
    await act(async () => { await vi.advanceTimersByTimeAsync(60_000); });
    expect(screen.queryByLabelText("正在运行")).toBeNull();
    await act(async () => { release([{ roomId: 42 }]); });
    expect(screen.queryByLabelText("正在运行")).toBeNull();
  });

  it("活跃接口失败时列表仍渲染且保留上一次运行点", async () => {
    env.active.mockResolvedValue([{ roomId: 42 }]);
    renderSidebar();
    await screen.findByLabelText("正在运行");

    env.active.mockRejectedValue(new Error("活跃查询失败"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(30_000);
    });

    expect(screen.getByText("小助手")).toBeTruthy();
    expect(screen.getByText("审稿人")).toBeTruthy();
    expect(screen.getByLabelText("正在运行")).toBeTruthy();
  });
});
