// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Message } from "@moon/shared";
import { useRoomMessageView } from "./useRoomMessageView";

function message(overrides: Partial<Message> = {}): Message {
  return {
    id: 1,
    roomId: 1,
    seq: 1,
    senderType: "agent",
    senderAgentId: 2,
    status: "final",
    kind: "reply",
    runId: null,
    content: "回复",
    taskId: null,
    createdAt: 1,
    ...overrides,
  };
}

function renderView(overrides: Record<string, unknown> = {}) {
  const resetStick = vi.fn();
  const view = renderHook(
    (props: Parameters<typeof useRoomMessageView>[0]) =>
      useRoomMessageView(props),
    {
      initialProps: {
        messages: [message(), message({ id: 2, senderType: "user", senderAgentId: null })],
        moderatorId: 9,
        agentNameById: new Map([[2, "成员2"]]),
        activeRuns: {},
        runningCount: 0,
        activitiesByRun: {},
        runIdByMessageId: {},
        resetStick,
        ...overrides,
      },
    },
  );
  return { ...view, resetStick };
}

beforeEach(() => {
  vi.useFakeTimers({ now: 1000 });
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("useRoomMessageView", () => {
  it("切换消息类别会清空成员筛选", () => {
    const { result } = renderView();
    act(() => {
      result.current.changeAgentFilter(2);
    });
    expect(result.current.agentFilter).toBe(2);
    act(() => {
      result.current.changeMessageFilter("members");
    });
    expect(result.current.messageFilter).toBe("members");
    expect(result.current.agentFilter).toBeNull();
  });

  it("选择成员时把类别回到 all", () => {
    const { result } = renderView();
    act(() => {
      result.current.changeMessageFilter("system");
    });
    act(() => {
      result.current.changeAgentFilter(2);
    });
    expect(result.current.messageFilter).toBe("all");
    expect(result.current.agentFilter).toBe(2);
  });

  it("resetFilters 回到全部消息", () => {
    const { result } = renderView();
    act(() => {
      result.current.changeAgentFilter(2);
      result.current.resetFilters();
    });
    expect(result.current.messageFilter).toBe("all");
    expect(result.current.agentFilter).toBeNull();
  });

  it("筛选变化触发回到最新", () => {
    const { result, resetStick } = renderView();
    resetStick.mockClear();
    act(() => {
      result.current.changeMessageFilter("members");
    });
    expect(resetStick).toHaveBeenCalled();
  });

  it("发送者名称按类型回退", () => {
    const { result } = renderView();
    expect(result.current.senderName(message())).toBe("成员2");
    expect(result.current.senderName(message({ senderAgentId: 9 }))).toBe(
      "智能体#9",
    );
    expect(
      result.current.senderName(
        message({ senderType: "user", senderAgentId: null }),
      ),
    ).toBe("我");
    expect(
      result.current.senderName(
        message({ senderType: "system", senderAgentId: null }),
      ),
    ).toBe("系统");
  });

  it("运行列表带成员名与已运行时长，并按秒更新", async () => {
    const { result } = renderView({
      runningCount: 1,
      activeRuns: {
        5: { runId: 5, agentId: 2, messageId: 1, startedAt: 500 },
      },
    });
    expect(result.current.runningRuns).toEqual([
      {
        runId: 5,
        agentId: 2,
        messageId: 1,
        startedAt: 500,
        name: "成员2",
        elapsedMs: 500,
      },
    ]);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(result.current.now).toBe(2000);
    expect(result.current.runningRuns[0]?.elapsedMs).toBe(1500);
  });

  it("成员筛选后只保留该成员消息", () => {
    const { result } = renderView();
    act(() => {
      result.current.changeAgentFilter(2);
    });
    expect(result.current.groupedMessages).toHaveLength(1);
    expect(
      result.current.groupedMessages.map((group) => group.message.id),
    ).toEqual([1]);
  });

  it("已有活动时隐藏房间空 streaming 占位，无活动或通过映射归属时按同样口径处理", () => {
    const placeholder = message({
      id: 3,
      seq: 3,
      status: "streaming",
      content: "",
      runId: 7,
    });
    const toolActivity = {
      runId: 7,
      seq: 1,
      kind: "tool" as const,
      title: "调用 shell",
      detail: null,
      at: 1,
    };

    const withActivities = renderView({
      messages: [message({ id: 1 }), placeholder],
      activitiesByRun: { 7: [toolActivity] },
    });
    expect(
      withActivities.result.current.groupedMessages.map(
        (group) => group.message.id,
      ),
    ).toEqual([1]);

    const withoutActivities = renderView({
      messages: [message({ id: 1 }), placeholder],
      activitiesByRun: {},
    });
    expect(
      withoutActivities.result.current.groupedMessages.map(
        (group) => group.message.id,
      ),
    ).toEqual([1, 3]);

    const mappedPlaceholder = message({
      id: 4,
      seq: 4,
      status: "streaming",
      content: "",
      runId: null,
    });
    const byMessageId = renderView({
      messages: [message({ id: 1 }), mappedPlaceholder],
      runIdByMessageId: { 4: 7 },
      activitiesByRun: { 7: [toolActivity] },
    });
    expect(
      byMessageId.result.current.groupedMessages.map(
        (group) => group.message.id,
      ),
    ).toEqual([1]);
  });

  it("话题回复不进入主线投影", () => {
    const { result } = renderView({
      messages: [
        message({ id: 1, senderType: "user", senderAgentId: null }),
        message({ id: 2, seq: 2, threadRootId: 1, content: "话题回复" }),
        message({ id: 3, seq: 3, senderType: "user", senderAgentId: null }),
      ],
    });
    expect(result.current.mainlineMessages.map((item) => item.id)).toEqual([
      1, 3,
    ]);
    expect(
      result.current.groupedMessages.map((group) => group.message.id),
    ).toEqual([1, 3]);
  });
});
