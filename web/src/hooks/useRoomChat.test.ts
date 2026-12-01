// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { InteractionRequest, Message, RoomEvent } from "@moon/shared";

vi.mock("../api/client", () => ({
  api: {
    messages: { list: vi.fn() },
    runs: { list: vi.fn(), interactions: vi.fn() },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

const roomEvents = vi.hoisted(() => ({
  handler: null as ((event: RoomEvent) => void) | null,
}));

vi.mock("../ws/useRoomEvents", () => ({
  useRoomEvents: (
    _roomId: number,
    handler: (event: RoomEvent) => void,
  ) => {
    roomEvents.handler = handler;
    return { connected: true, resyncToken: 0 };
  },
}));

import { api } from "../api/client";
import { useRoomChat } from "./useRoomChat";

const listRuns = vi.mocked(api.runs.list);
const listInteractions = vi.mocked(api.runs.interactions);
const listMessages = vi.mocked(api.messages.list);

function request(id: string): InteractionRequest {
  return {
    id,
    kind: "permission",
    title: "Bash 请求授权",
    detail: null,
    options: [
      {
        id: "allow_once",
        label: "允许一次",
        description: null,
        kind: "allow_once",
      },
    ],
    expiresAt: Date.now() + 60_000,
  };
}

beforeEach(() => {
  roomEvents.handler = null;
  listRuns.mockReset();
  listInteractions.mockReset();
  listMessages.mockReset();
  listMessages.mockResolvedValue([] as Message[]);
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("useRoomChat 待审批恢复", () => {
  it("页面加载时只查询运行中运行的待审批并登记", async () => {
    listRuns.mockResolvedValue([
      { id: 7, status: "running" },
      { id: 8, status: "succeeded" },
    ] as Awaited<ReturnType<typeof api.runs.list>>);
    listInteractions.mockResolvedValue([request("perm-9")]);

    const { result } = renderHook(() => useRoomChat(3));

    await waitFor(() => {
      expect(result.current.pendingInteractions).toHaveLength(1);
    });
    expect(result.current.pendingInteractions[0].runId).toBe(7);
    expect(result.current.pendingInteractions[0].request.id).toBe("perm-9");
    expect(listInteractions).toHaveBeenCalledTimes(1);
    expect(listInteractions).toHaveBeenCalledWith(3, 7);
  });

  it("没有待审批时保持空列表", async () => {
    listRuns.mockResolvedValue([
      { id: 9, status: "running" },
    ] as Awaited<ReturnType<typeof api.runs.list>>);
    listInteractions.mockResolvedValue([]);

    const { result } = renderHook(() => useRoomChat(4));

    await waitFor(() => {
      expect(listInteractions).toHaveBeenCalledWith(4, 9);
    });
    expect(result.current.pendingInteractions).toEqual([]);
  });
});

describe("useRoomChat 运行活动", () => {
  it("当前房间的 run_activity 写入 activitiesByRun", async () => {
    const { result } = renderHook(() =>
      useRoomChat(3, { collectActivities: true }),
    );
    await waitFor(() => {
      expect(listMessages).toHaveBeenCalledWith(3);
    });

    act(() => {
      roomEvents.handler?.({
        type: "run_activity",
        roomId: 3,
        activity: {
          runId: 7,
          seq: 1,
          kind: "tool",
          title: "读取文件",
          detail: null,
          at: 1,
        },
      });
    });

    await waitFor(() => {
      expect(result.current.activitiesByRun[7]).toHaveLength(1);
    });
    expect(result.current.activitiesByRun[7]?.[0]?.title).toBe("读取文件");
  });

  it("跨房间活动被丢弃", async () => {
    const { result } = renderHook(() =>
      useRoomChat(3, { collectActivities: true }),
    );
    await waitFor(() => {
      expect(listMessages).toHaveBeenCalledWith(3);
    });

    act(() => {
      roomEvents.handler?.({
        type: "run_activity",
        roomId: 4,
        activity: {
          runId: 7,
          seq: 1,
          kind: "tool",
          title: "别处的事件",
          detail: null,
          at: 1,
        },
      });
    });

    expect(result.current.activitiesByRun).toEqual({});
  });

  it("滚动停止后才判定贴底，测量瞬时位置不会把贴底置为 false", async () => {
    const { result, unmount } = renderHook(() =>
      useRoomChat(3, { deferScrollSettle: true }),
    );
    await waitFor(() => {
      expect(listMessages).toHaveBeenCalledWith(3);
    });
    const list = {
      scrollHeight: 1000,
      scrollTop: 5,
      clientHeight: 800,
    };
    (result.current.listRef as { current: unknown }).current = list;

    // 首帧仍在底部；瞬时 distance=195 只安排复核，不立即改判定。
    act(() => result.current.onListScroll());
    expect(result.current.stickToBottom).toBe(true);

    // 测量把总高从 1000 拉到 1200 并钳制位置：几何变化期间不改判定。
    list.scrollHeight = 1200;
    list.scrollTop = 0;
    act(() => result.current.onListScroll());
    expect(result.current.stickToBottom).toBe(true);
    list.scrollTop = 400;
    act(() => result.current.onListScroll());
    expect(result.current.stickToBottom).toBe(true);

    // 用户上滚且总高不变：立即置为不贴底，不等几何稳定。
    list.scrollTop = 0;
    act(() => result.current.onListScroll());
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 200));
    });
    expect(result.current.stickToBottom).toBe(false);

    // 回到底部立即恢复贴底，不需要等待。
    list.scrollTop = 400;
    act(() => result.current.onListScroll());
    expect(result.current.stickToBottom).toBe(true);
    unmount();
  });

  it("几何稳定窗口忽略测量期滚动，上滚意图立即取消贴底", async () => {
    const { result, unmount } = renderHook(() =>
      useRoomChat(3, { deferScrollSettle: true }),
    );
    await waitFor(() => {
      expect(listMessages).toHaveBeenCalledWith(3);
    });
    const list = {
      scrollHeight: 1000,
      scrollTop: 0,
      clientHeight: 800,
    };
    (result.current.listRef as { current: unknown }).current = list;

    act(() => result.current.beginGeometrySettle());
    // 测量期的瞬时远底位置被忽略，贴底状态不变。
    act(() => result.current.onListScroll());
    expect(result.current.stickToBottom).toBe(true);
    // 测量锚点可能只移动 scrollTop 而不改变总高；窗口内同样忽略，不当作上滚。
    list.scrollTop = 60;
    act(() => result.current.onListScroll());
    expect(result.current.stickToBottom).toBe(true);

    // 稳定窗口结束后重新贴底。
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 300));
    });
    expect(list.scrollTop).toBe(1000);
    expect(result.current.stickToBottom).toBe(true);

    // 上滚意图立即取消贴底，不等滚动事件。
    act(() => result.current.endGeometrySettle(true));
    expect(result.current.stickToBottom).toBe(false);
    unmount();
  });

  it("未启用延迟判定时逐事件更新贴底（房间默认）", async () => {
    const { result } = renderHook(() => useRoomChat(3));
    await waitFor(() => {
      expect(listMessages).toHaveBeenCalledWith(3);
    });
    const list = {
      scrollHeight: 1000,
      scrollTop: 0,
      clientHeight: 800,
    };
    (result.current.listRef as { current: unknown }).current = list;

    act(() => result.current.onListScroll());
    expect(result.current.stickToBottom).toBe(false);
  });

  it("未启用收集时不保留活动（房间默认）", async () => {
    const { result } = renderHook(() => useRoomChat(3));
    await waitFor(() => {
      expect(listMessages).toHaveBeenCalledWith(3);
    });

    act(() => {
      roomEvents.handler?.({
        type: "run_activity",
        roomId: 3,
        activity: {
          runId: 7,
          seq: 1,
          kind: "tool",
          title: "房间不需要",
          detail: null,
          at: 1,
        },
      });
    });

    expect(result.current.activitiesByRun).toEqual({});
  });
});