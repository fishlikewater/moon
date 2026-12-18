// @vitest-environment jsdom
import { act, renderHook } from "@testing-library/react";
import type { Agent, Room } from "@moon/shared";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "./api/client";
import {
  loadNavSummary,
  loadSidebarAgents,
  NAV_SUMMARY_REFRESH_MS,
  useNavSummary,
} from "./useNavSummary";

vi.mock("./api/client", () => ({
  api: {
    agents: { list: vi.fn() },
    rooms: { list: vi.fn(), overview: vi.fn() },
    inbox: { counts: vi.fn() },
  },
}));

afterEach(() => {
  vi.clearAllMocks();
});

function agent(id: number): Agent {
  return {
    id,
    name: `智能体 ${id}`,
    persona: "",
    harness: "fake",
    customHarnessId: null,
    workspaceDir: null,
    modelConfig: null,
    builtinRole: null,
    createdAt: id,
  };
}

function room(id: number, createdAt: number): Room {
  return {
    id,
    name: `房间 ${id}`,
    roomType: "group",
    workspaceDir: `E:/tmp/room-${id}`,
    workspaceDirs: [`E:/tmp/room-${id}`],
    moderatorAgentId: null,
    memberIds: [],
    noMentionMode: "mentioned",
    discussionMaxRounds: 5,
    permissionMode: "auto",
    createdAt,
    lastActivityAt: null,
  };
}

const emptyCounts = { needsYou: 0, running: 0, snoozed: 0, done: 0 };

describe("loadNavSummary", () => {
  it("局部失败只影响对应区块", async () => {
    const summary = await loadNavSummary({
      listAgents: async () => [agent(1), agent(2), agent(3)],
      listRooms: async () => {
        throw new Error("offline");
      },
      getOverview: async () => [],
      getInboxCounts: async () => ({ needsYou: 0, running: 0, snoozed: 0, done: 0 }),
    });

    expect(summary.agentCount).toBe(3);
    expect(summary.roomCount).toBeNull();
    expect(summary.recentRooms).toEqual([]);
  });

  it("旧房间有新活动时排在新建房间之前，空活动回退创建时间并截断到 5 个", async () => {
    const rooms = [
      room(1, 30),
      { ...room(2, 10), lastActivityAt: 90 },
      room(3, 70),
      room(4, 20),
      room(5, 60),
      room(6, 40),
      room(7, 50),
    ];

    const summary = await loadNavSummary({
      listAgents: async () => [agent(1)],
      listRooms: async () => rooms,
      getOverview: async () => [],
      getInboxCounts: async () => ({ needsYou: 0, running: 0, snoozed: 0, done: 0 }),
    });

    expect(summary.roomCount).toBe(7);
    expect(summary.recentRooms.map((item) => item.id)).toEqual([2, 3, 5, 7, 6]);
  });

  it("同步抛出的依赖错误也被隔离", async () => {
    const summary = await loadNavSummary({
      listAgents: () => {
        throw new Error("sync failure");
      },
      listRooms: async () => [room(1, 1)],
      getOverview: async () => [],
      getInboxCounts: async () => ({ needsYou: 0, running: 0, snoozed: 0, done: 0 }),
    });

    expect(summary.agentCount).toBeNull();
    expect(summary.roomCount).toBe(1);
    expect(summary.recentRooms.map((item) => item.id)).toEqual([1]);
  });

  it("概览按房间 id 建立映射，失败时不影响计数", async () => {
    const entry = {
      room: room(4, 20),
      status: "needs_you" as const,
      unreadCount: 2,
      pendingInteractionCount: 1,
      orphanedInteractionCount: 0,
      lastReadSeq: 3,
    };
    const summary = await loadNavSummary({
      listAgents: async () => [agent(1)],
      listRooms: async () => [room(4, 20)],
      getOverview: async () => [entry],
      getInboxCounts: async () => ({ needsYou: 0, running: 0, snoozed: 0, done: 0 }),
    });
    expect(summary.roomOverviews[4]).toEqual(entry);

    const failed = await loadNavSummary({
      listAgents: async () => [agent(1)],
      listRooms: async () => [room(4, 20)],
      getOverview: async () => {
        throw new Error("offline");
      },
      getInboxCounts: async () => ({ needsYou: 0, running: 0, snoozed: 0, done: 0 }),
    });
    expect(failed.roomCount).toBe(1);
    expect(failed.roomOverviews).toEqual({});
  });

  it("收件箱计数映射 needsYou，失败时为 null", async () => {
    const summary = await loadNavSummary({
      listAgents: async () => [agent(1)],
      listRooms: async () => [room(1, 1)],
      getOverview: async () => [],
      getInboxCounts: async () => ({ needsYou: 7, running: 2, snoozed: 1, done: 3 }),
    });
    expect(summary.inboxNeedsYou).toBe(7);

    const failed = await loadNavSummary({
      listAgents: async () => [agent(1)],
      listRooms: async () => [room(1, 1)],
      getOverview: async () => [],
      getInboxCounts: async () => {
        throw new Error("offline");
      },
    });
    expect(failed.inboxNeedsYou).toBeNull();
    expect(failed.agentCount).toBe(1);
  });
});

const emptyInboxCounts = { needsYou: 0, running: 0, snoozed: 0, done: 0 };

describe("useNavSummary 轮询", () => {
  it("同批摘要和直聊共享一次读取，完成后的导航可看到新增智能体", async () => {
    vi.mocked(api.agents.list).mockResolvedValueOnce([agent(1)]).mockResolvedValue([agent(1), agent(2)]);
    vi.mocked(api.rooms.list).mockResolvedValue([]);
    vi.mocked(api.rooms.overview).mockResolvedValue([]);
    vi.mocked(api.inbox.counts).mockResolvedValue(emptyInboxCounts);
    const [summary, directAgents] = await Promise.all([loadNavSummary(), loadSidebarAgents()]);
    expect(summary.agentCount).toBe(1);
    expect(directAgents.map((entry) => entry.id)).toEqual([1]);
    expect((await loadNavSummary()).agentCount).toBe(2);
  });

  it("先返回的最新计数不会被慢轮询或迟到的初始摘要覆盖", async () => {
    vi.useFakeTimers();
    let finishAgents!: (agents: Agent[]) => void;
    let finishPoll!: (counts: typeof emptyInboxCounts) => void;
    vi.mocked(api.agents.list).mockReturnValueOnce(new Promise((resolve) => { finishAgents = resolve; }));
    vi.mocked(api.rooms.list).mockResolvedValue([]);
    vi.mocked(api.rooms.overview).mockResolvedValue([]);
    vi.mocked(api.inbox.counts)
      .mockResolvedValueOnce(emptyInboxCounts)
      .mockReturnValueOnce(new Promise((resolve) => { finishPoll = resolve; }))
      .mockResolvedValueOnce({ ...emptyInboxCounts, needsYou: 7 });
    const { result, unmount } = renderHook(() => useNavSummary("/rooms"));
    try {
      await act(async () => { await vi.advanceTimersByTimeAsync(2 * NAV_SUMMARY_REFRESH_MS); });
      expect(result.current.inboxNeedsYou).toBe(7);
      await act(async () => {
        finishPoll({ ...emptyInboxCounts, needsYou: 4 });
        finishAgents([agent(1)]);
      });
      expect(result.current.agentCount).toBe(1);
      expect(result.current.inboxNeedsYou).toBe(7);
    } finally {
      unmount();
      vi.useRealTimers();
    }
  });

  it("每 30 秒只刷新收件箱计数，失败保留旧值", async () => {
    vi.useFakeTimers();
    try {
      vi.mocked(api.agents.list).mockResolvedValue([agent(1)]);
      vi.mocked(api.rooms.list).mockResolvedValue([room(1, 1)]);
      vi.mocked(api.rooms.overview).mockResolvedValue([]);
      vi.mocked(api.inbox.counts).mockResolvedValue({
        ...emptyInboxCounts,
        needsYou: 5,
      });

      const { result, unmount } = renderHook(() => useNavSummary("/agents"));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(result.current.inboxNeedsYou).toBe(5);
      expect(result.current.agentCount).toBe(1);

      vi.mocked(api.inbox.counts).mockResolvedValue({
        needsYou: 9,
        running: 1,
        snoozed: 0,
        done: 0,
      });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(NAV_SUMMARY_REFRESH_MS - 1);
      });
      expect(result.current.inboxNeedsYou).toBe(5);

      await act(async () => {
        await vi.advanceTimersByTimeAsync(1);
      });
      expect(result.current.inboxNeedsYou).toBe(9);
      expect(api.agents.list).toHaveBeenCalledTimes(1);

      vi.mocked(api.inbox.counts).mockRejectedValue(new Error("offline"));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(NAV_SUMMARY_REFRESH_MS);
      });
      expect(result.current.inboxNeedsYou).toBe(9);

      unmount();
    } finally {
      vi.useRealTimers();
    }
  });
});
