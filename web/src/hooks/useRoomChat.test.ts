// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  InteractionRequest,
  Message,
  RoomEvent,
  RunActivity,
} from "@moon/shared";

vi.mock("../api/client", () => ({
  api: {
    messages: { list: vi.fn() },
    runs: { activities: vi.fn() },
    rooms: {
      interactions: vi.fn(),
      retryInteraction: vi.fn(),
      abandonInteraction: vi.fn(),
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

const roomEvents = vi.hoisted(() => ({
  handler: null as ((event: RoomEvent) => void) | null,
  resyncToken: 0,
}));

vi.mock("../ws/useRoomEvents", () => ({
  useRoomEvents: (
    _roomId: number,
    handler: (event: RoomEvent) => void,
  ) => {
    roomEvents.handler = handler;
    return { connected: true, resyncToken: roomEvents.resyncToken };
  },
}));

import { api } from "../api/client";
import { useRoomChat } from "./useRoomChat";

const listRoomInteractions = vi.mocked(api.rooms.interactions);
const retryRoomInteraction = vi.mocked(api.rooms.retryInteraction);
const abandonRoomInteraction = vi.mocked(api.rooms.abandonInteraction);
const listMessages = vi.mocked(api.messages.list);
const listActivities = vi.mocked(api.runs.activities);

function historyMessage(overrides: Partial<Message> = {}): Message {
  return {
    id: 9,
    roomId: 3,
    seq: 1,
    senderType: "agent",
    senderAgentId: 2,
    status: "final",
    kind: "reply",
    runId: 7,
    content: "历史回复",
    taskId: null,
    createdAt: 1,
    ...overrides,
  };
}

function runActivity(
  runId: number,
  seq: number,
  title = `动作 ${seq}`,
): RunActivity {
  return {
    runId,
    seq,
    kind: "tool",
    title,
    detail: null,
    at: seq,
  };
}

function record(
  id: number,
  requestId: string,
  runId: number,
  status: "pending" | "orphaned" | "expired" | "cancelled",
) {
  return {
    id,
    runId,
    request: request(requestId),
    status,
    createdAt: Date.now(),
    resolvedAt: status === "pending" ? null : Date.now(),
  };
}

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
  roomEvents.resyncToken = 0;
  listRoomInteractions.mockReset();
  listRoomInteractions.mockResolvedValue([]);
  retryRoomInteraction.mockReset();
  abandonRoomInteraction.mockReset();
  listMessages.mockReset();
  listMessages.mockResolvedValue([] as Message[]);
  listActivities.mockReset();
  listActivities.mockResolvedValue([] as RunActivity[]);
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("useRoomChat 待审批恢复", () => {
  it("页面加载时一次请求恢复待审批与无主记录", async () => {
    listRoomInteractions.mockResolvedValue([
      record(11, "perm-9", 7, "pending"),
      record(12, "perm-8", 8, "orphaned"),
    ]);

    const { result } = renderHook(() => useRoomChat(3));

    await waitFor(() => {
      expect(result.current.pendingInteractions).toHaveLength(1);
    });
    expect(result.current.pendingInteractions[0].runId).toBe(7);
    expect(result.current.pendingInteractions[0].request.id).toBe("perm-9");
    expect(result.current.orphanedInteractions).toHaveLength(1);
    expect(result.current.orphanedInteractions[0].id).toBe(12);
    expect(result.current.orphanedInteractions[0].status).toBe("orphaned");
    expect(listRoomInteractions).toHaveBeenCalledTimes(1);
    expect(listRoomInteractions).toHaveBeenCalledWith(3);
  });

  it("没有交互时保持空列表", async () => {
    listRoomInteractions.mockResolvedValue([]);

    const { result } = renderHook(() => useRoomChat(4));

    await waitFor(() => {
      expect(listRoomInteractions).toHaveBeenCalledWith(4);
    });
    expect(result.current.pendingInteractions).toEqual([]);
    expect(result.current.orphanedInteractions).toEqual([]);
  });

  it("retry 成功后移除无主记录并刷新队列", async () => {
    listRoomInteractions.mockResolvedValue([
      record(21, "perm-7", 9, "orphaned"),
    ]);
    retryRoomInteraction.mockResolvedValue(
      {} as Awaited<ReturnType<typeof api.rooms.retryInteraction>>,
    );

    const { result } = renderHook(() => useRoomChat(5));
    await waitFor(() => {
      expect(result.current.orphanedInteractions).toHaveLength(1);
    });

    await act(async () => {
      await result.current.retryInteraction(21);
    });

    expect(retryRoomInteraction).toHaveBeenCalledWith(5, 21);
    expect(result.current.orphanedInteractions).toEqual([]);
    expect(result.current.queueRefreshKey).toBe(1);
  });

  it("abandon 成功后移除无主记录", async () => {
    listRoomInteractions.mockResolvedValue([
      record(31, "perm-6", 10, "orphaned"),
    ]);
    abandonRoomInteraction.mockResolvedValue({
      abandoned: true,
      interactionId: 31,
    });

    const { result } = renderHook(() => useRoomChat(6));
    await waitFor(
      () => {
        expect(result.current.orphanedInteractions).toHaveLength(1);
      },
      { timeout: 10_000 },
    );

    await act(async () => {
      await result.current.abandonInteraction(31);
    });

    expect(abandonRoomInteraction).toHaveBeenCalledWith(6, 31);
    expect(result.current.orphanedInteractions).toEqual([]);
  }, 15_000);
});

describe("useRoomChat 运行活动", () => {
  it("进入房间加载历史活动，并与快照返回前的实时事件合并", async () => {
    let resolveHistory!: (messages: Message[]) => void;
    let resolveActivities!: (activities: RunActivity[]) => void;
    listMessages.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveHistory = resolve;
        }),
    );
    listActivities.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveActivities = resolve;
        }),
    );

    const { result } = renderHook(() =>
      useRoomChat(3, { collectActivities: true }),
    );
    await waitFor(
      () => {
        expect(listActivities).toHaveBeenCalledWith(3);
      },
      { timeout: 10_000 },
    );

    act(() => {
      roomEvents.handler?.({
        type: "run_activity",
        roomId: 3,
        activity: runActivity(7, 2, "实时活动"),
      });
    });
    await waitFor(
      () => {
        expect(result.current.activitiesByRun[7]).toHaveLength(1);
      },
      { timeout: 10_000 },
    );

    await act(async () => {
      resolveActivities([runActivity(7, 1, "历史活动")]);
      resolveHistory([historyMessage()]);
    });

    await waitFor(() => {
      expect(result.current.historyLoading).toBe(false);
    });
    expect(result.current.activitiesByRun[7]?.map((item) => item.seq)).toEqual(
      [1, 2],
    );
    expect(result.current.activitiesByRun[7]?.map((item) => item.title)).toEqual(
      ["历史活动", "实时活动"],
    );
  }, 15_000);

  it("历史活动拉取失败降级：消息照常加载且不报历史错误", async () => {
    const onError = vi.fn();
    listMessages.mockResolvedValueOnce([historyMessage()]);
    listActivities.mockRejectedValueOnce(new Error("activities down"));

    const { result } = renderHook(() =>
      useRoomChat(3, { collectActivities: true, onError }),
    );

    await waitFor(() => {
      expect(result.current.historyLoading).toBe(false);
    });
    expect(result.current.messages).toHaveLength(1);
    expect(result.current.messages[0]?.content).toBe("历史回复");
    expect(result.current.activitiesByRun).toEqual({});
    expect(onError).not.toHaveBeenCalled();
  });

  it("切房后旧的手动重载不能覆盖新房间历史", async () => {
    listMessages.mockResolvedValueOnce([historyMessage()]);
    const { result, rerender } = renderHook((roomId: number) => useRoomChat(roomId), { initialProps: 3 });
    await waitFor(() => expect(result.current.messages[0]?.roomId).toBe(3));
    let release!: (messages: Message[]) => void;
    listMessages.mockReturnValueOnce(new Promise<Message[]>((resolve) => { release = resolve; }));
    const late = result.current.reloadMessages();
    listMessages.mockResolvedValueOnce([historyMessage({ roomId: 4, id: 20 })]);
    rerender(4);
    await waitFor(() => expect(result.current.messages[0]?.roomId).toBe(4));
    await act(async () => { release([historyMessage()]); await late; });
    expect(result.current.messages.map((entry) => entry.roomId)).toEqual([4]);
  });

  it("断线重同步成功后，旧的手动重载不能覆盖新消息", async () => {
    const { result, rerender } = renderHook(() => useRoomChat(3));
    await waitFor(() => expect(result.current.historyLoading).toBe(false));
    let release!: (messages: Message[]) => void;
    listMessages.mockReturnValueOnce(new Promise<Message[]>((resolve) => { release = resolve; }));
    const late = result.current.reloadMessages();
    listMessages.mockResolvedValueOnce([historyMessage({ id: 44, content: "重连后的消息" })]);
    roomEvents.resyncToken = 1;
    rerender();
    await waitFor(() => expect(result.current.messages[0]?.id).toBe(44));
    await act(async () => { release([]); await late; });
    expect(result.current.messages[0]?.content).toBe("重连后的消息");
  });

  it("reloadMessages 用新活动快照整体替换旧活动", async () => {
    listMessages.mockResolvedValueOnce([historyMessage()]);
    listActivities.mockResolvedValueOnce([runActivity(7, 1, "旧活动")]);
    const { result } = renderHook(() =>
      useRoomChat(3, { collectActivities: true }),
    );
    await waitFor(() => {
      expect(result.current.activitiesByRun[7]).toHaveLength(1);
    });

    listMessages.mockResolvedValueOnce([
      historyMessage({ id: 10, seq: 2, runId: 8 }),
    ]);
    listActivities.mockResolvedValueOnce([runActivity(8, 1, "新活动")]);
    await act(async () => {
      await result.current.reloadMessages();
    });

    expect(result.current.activitiesByRun[8]).toEqual([
      runActivity(8, 1, "新活动"),
    ]);
    expect(result.current.activitiesByRun[7]).toBeUndefined();
  });

  it("重同步拉取消息与历史活动并写入状态", async () => {
    const { result, rerender } = renderHook(
      ({ roomId }: { roomId: number }) =>
        useRoomChat(roomId, { collectActivities: true }),
      { initialProps: { roomId: 3 } },
    );
    await waitFor(() => {
      expect(result.current.historyLoading).toBe(false);
    });

    listMessages.mockResolvedValueOnce([historyMessage()]);
    listActivities.mockResolvedValueOnce([runActivity(7, 1, "重同步活动")]);
    roomEvents.resyncToken = 1;
    rerender({ roomId: 3 });

    await waitFor(() => {
      expect(result.current.activitiesByRun[7]?.[0]?.title).toBe("重同步活动");
    });
    expect(result.current.messages[0]?.content).toBe("历史回复");
    expect(listActivities).toHaveBeenLastCalledWith(3);
  });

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

  it("未启用收集时不拉取也不保留活动（房间默认）", async () => {
    const { result } = renderHook(() => useRoomChat(3));
    await waitFor(() => {
      expect(listMessages).toHaveBeenCalledWith(3);
    });
    expect(listActivities).not.toHaveBeenCalled();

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

describe("useRoomChat 实时事件合帧", () => {
  it("同一帧内多个事件只提交一次状态并按顺序合并", async () => {
    let renders = 0;
    const { result } = renderHook(() => {
      renders += 1;
      return useRoomChat(3, { collectActivities: true });
    });
    await waitFor(() => {
      expect(result.current.historyLoading).toBe(false);
    });

    renders = 0;
    act(() => {
      roomEvents.handler?.({
        type: "run_activity",
        roomId: 3,
        activity: {
          runId: 7,
          seq: 1,
          kind: "tool",
          title: "活动 1",
          detail: null,
          at: 1,
        },
      });
    });
    act(() => {
      roomEvents.handler?.({
        type: "run_activity",
        roomId: 3,
        activity: {
          runId: 7,
          seq: 2,
          kind: "tool",
          title: "活动 2",
          detail: null,
          at: 2,
        },
      });
    });
    act(() => {
      roomEvents.handler?.({
        type: "run_activity",
        roomId: 3,
        activity: {
          runId: 7,
          seq: 3,
          kind: "tool",
          title: "活动 3",
          detail: null,
          at: 3,
        },
      });
    });
    // 每条事件各自 act 后仍没有提交；若退回逐事件 dispatch，这里会是 3。
    expect(renders).toBe(0);

    await act(async () => {
      await new Promise<void>((resolve) => {
        window.requestAnimationFrame(() => resolve());
      });
    });

    expect(
      result.current.activitiesByRun[7]?.map((activity) => activity.seq),
    ).toEqual([1, 2, 3]);
    expect(renders).toBe(1);
  });

  it("同一帧的流式事件按到达顺序得到与逐条处理一致的最终消息", async () => {
    const { result } = renderHook(() => useRoomChat(3));
    await waitFor(() => {
      expect(result.current.historyLoading).toBe(false);
    });

    const streaming: Message = {
      id: 9,
      roomId: 3,
      seq: 3,
      senderType: "agent",
      senderAgentId: 2,
      status: "streaming",
      kind: "reply",
      runId: 7,
      content: "",
      taskId: null,
      createdAt: 3,
    };
    await act(async () => {
      roomEvents.handler?.({
        type: "run_started",
        roomId: 3,
        runId: 7,
        agentId: 2,
        messageId: 9,
        message: streaming,
      });
      roomEvents.handler?.({
        type: "message_delta",
        roomId: 3,
        messageId: 9,
        text: "你",
      });
      roomEvents.handler?.({
        type: "message_delta",
        roomId: 3,
        messageId: 9,
        text: "好",
      });
      roomEvents.handler?.({
        type: "message_final",
        roomId: 3,
        message: { ...streaming, status: "final", content: "你好" },
      });
      await new Promise<void>((resolve) => {
        window.requestAnimationFrame(() => resolve());
      });
    });

    expect(result.current.messages).toHaveLength(1);
    expect(result.current.messages[0]?.content).toBe("你好");
    expect(result.current.messages[0]?.status).toBe("final");
  });

  it("切房丢弃尚未提交的旧房间事件", async () => {
    const { result, rerender } = renderHook(
      ({ roomId }: { roomId: number }) =>
        useRoomChat(roomId, { collectActivities: true }),
      { initialProps: { roomId: 3 } },
    );
    await waitFor(() => {
      expect(result.current.historyLoading).toBe(false);
    });
    listMessages.mockClear();

    act(() => {
      roomEvents.handler?.({
        type: "history_cleared",
        roomId: 3,
      });
    });
    rerender({ roomId: 4 });
    await waitFor(() => {
      expect(result.current.historyLoading).toBe(false);
    });
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 30));
    });

    expect(
      listMessages.mock.calls.filter(([roomId]) => roomId === 4),
    ).toHaveLength(1);
    expect(result.current.activitiesByRun).toEqual({});
  });
});
