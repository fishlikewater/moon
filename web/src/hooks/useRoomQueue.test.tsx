// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { QueueJob, QueueSnapshot } from "@moon/shared";
import { useRoomQueue } from "./useRoomQueue";

const mocks = vi.hoisted(() => ({
  queue: vi.fn(),
  cancelQueueJob: vi.fn(),
  setQueuePaused: vi.fn(),
  promoteQueueJob: vi.fn(),
  stepQueue: vi.fn(),
  stopAllQueue: vi.fn(),
  moveQueueJob: vi.fn(),
}));

vi.mock("../api/client", () => ({
  api: {
    rooms: {
      queue: mocks.queue,
      cancelQueueJob: mocks.cancelQueueJob,
      setQueuePaused: mocks.setQueuePaused,
      promoteQueueJob: mocks.promoteQueueJob,
      stepQueue: mocks.stepQueue,
      stopAllQueue: mocks.stopAllQueue,
      moveQueueJob: mocks.moveQueueJob,
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

function snapshot(overrides: Partial<QueueSnapshot> = {}): QueueSnapshot {
  return { roomId: 1, paused: false, busy: false, jobs: [], ...overrides };
}

function queueJob(overrides: Partial<QueueJob> = {}): QueueJob {
  return {
    id: 1,
    roomId: 1,
    agentId: null,
    label: "排队消息",
    kind: "chat",
    state: "waiting",
    position: 1,
    enqueuedAt: 1_000,
    startedAt: null,
    finishedAt: null,
    error: null,
    messageId: null,
    batchId: null,
    batchIndex: null,
    batchTotal: null,
    ...overrides,
  };
}

function renderQueue(
  overrides: Partial<Parameters<typeof useRoomQueue>[0]> = {},
) {
  const onRefresh = vi.fn();
  const view = renderHook(
    (props: Parameters<typeof useRoomQueue>[0]) => useRoomQueue(props),
    {
      initialProps: { roomId: 1, refreshKey: 0, onRefresh, ...overrides },
    },
  );
  return { ...view, onRefresh };
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.clearAllMocks();
  mocks.queue.mockResolvedValue(snapshot());
  mocks.cancelQueueJob.mockResolvedValue(undefined);
  mocks.setQueuePaused.mockResolvedValue(snapshot());
  mocks.promoteQueueJob.mockResolvedValue(snapshot());
  mocks.stepQueue.mockResolvedValue(snapshot());
  mocks.stopAllQueue.mockResolvedValue(snapshot());
  mocks.moveQueueJob.mockResolvedValue(snapshot());
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("useRoomQueue", () => {
  it("加载队列快照并按 2.5 秒轮询", async () => {
    const { result } = renderQueue();
    await act(async () => {});
    expect(mocks.queue).toHaveBeenCalledWith(1);
    expect(result.current.queue?.paused).toBe(false);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(2500);
    });
    expect(mocks.queue).toHaveBeenCalledTimes(2);
  });

  it("轮询失败保留上次快照并置 queueError", async () => {
    const initial = snapshot({ jobs: [queueJob()] });
    mocks.queue.mockResolvedValueOnce(initial);
    const { result } = renderQueue();
    await act(async () => {});
    expect(result.current.queue?.jobs).toHaveLength(1);

    mocks.queue.mockRejectedValueOnce(new Error("刷新失败"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2500);
    });
    expect(result.current.queue).toEqual(initial);
    expect(result.current.queueError).toBe(true);
  });

  it("refreshKey 变化时立即重拉", async () => {
    const { rerender } = renderQueue();
    await act(async () => {});
    expect(mocks.queue).toHaveBeenCalledTimes(1);

    rerender({ roomId: 1, refreshKey: 1, onRefresh: vi.fn() });
    await act(async () => {});
    expect(mocks.queue).toHaveBeenCalledTimes(2);
  });

  it("roomId 为 null 时不请求并清空快照", async () => {
    const { result } = renderQueue({ roomId: null });
    await act(async () => {});
    expect(mocks.queue).not.toHaveBeenCalled();
    expect(result.current.queue).toBeNull();
  });

  it("取消任务成功后触发刷新并清空 busy id", async () => {
    const { result, onRefresh } = renderQueue();
    await act(async () => {});
    await act(async () => {
      await result.current.cancelQueueJob(5);
    });
    expect(mocks.cancelQueueJob).toHaveBeenCalledWith(1, 5);
    expect(onRefresh).toHaveBeenCalledTimes(1);
    expect(result.current.cancellingQueueJobId).toBeNull();
  });

  it("取消任务失败写入 notice 并清空 busy id", async () => {
    mocks.cancelQueueJob.mockRejectedValue(new Error("取消失败"));
    const { result } = renderQueue();
    await act(async () => {});
    await act(async () => {
      await result.current.cancelQueueJob(5);
    });
    expect(result.current.queueNotice).toBe("取消失败");
    expect(result.current.cancellingQueueJobId).toBeNull();
  });

  it("暂停切换用服务端快照回填并清 queueError", async () => {
    mocks.setQueuePaused.mockResolvedValue(snapshot({ paused: true }));
    const { result } = renderQueue();
    await act(async () => {});
    mocks.queue.mockRejectedValueOnce(new Error("刷新失败"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2500);
    });
    expect(result.current.queueError).toBe(true);

    await act(async () => {
      await result.current.toggleQueuePaused();
    });
    expect(mocks.setQueuePaused).toHaveBeenCalledWith(1, true);
    expect(result.current.queue?.paused).toBe(true);
    expect(result.current.queueError).toBe(false);
    expect(result.current.queuePauseBusy).toBe(false);
  });

  it("暂停失败写入 notice 并清空 busy", async () => {
    mocks.setQueuePaused.mockRejectedValue(new Error("暂停失败"));
    const { result } = renderQueue();
    await act(async () => {});
    await act(async () => {
      await result.current.toggleQueuePaused();
    });
    expect(result.current.queueNotice).toBe("暂停失败");
    expect(result.current.queuePauseBusy).toBe(false);
  });

  it("插队用服务端快照回填并清 queueError", async () => {
    const { result } = renderQueue();
    await act(async () => {});
    mocks.queue.mockRejectedValueOnce(new Error("刷新失败"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2500);
    });
    expect(result.current.queueError).toBe(true);

    await act(async () => {
      await result.current.promoteQueueJob(9);
    });
    expect(mocks.promoteQueueJob).toHaveBeenCalledWith(1, 9);
    expect(result.current.queueError).toBe(false);
    expect(result.current.promotingQueueJobId).toBeNull();
  });

  it("插队失败写入 notice", async () => {
    mocks.promoteQueueJob.mockRejectedValue(new Error("插队失败"));
    const { result } = renderQueue();
    await act(async () => {});
    await act(async () => {
      await result.current.promoteQueueJob(9);
    });
    expect(result.current.queueNotice).toBe("插队失败");
  });

  it("继续下一位用服务端快照回填并清空 busy", async () => {
    mocks.stepQueue.mockResolvedValue(snapshot({ paused: true }));
    const { result, onRefresh } = renderQueue();
    await act(async () => {});
    await act(async () => {
      await result.current.stepQueue();
    });
    expect(mocks.stepQueue).toHaveBeenCalledWith(1);
    expect(result.current.queue?.paused).toBe(true);
    expect(result.current.queueStepBusy).toBe(false);
    expect(onRefresh).not.toHaveBeenCalled();
  });

  it("继续下一位失败写入 notice", async () => {
    mocks.stepQueue.mockRejectedValue(new Error("放行失败"));
    const { result } = renderQueue();
    await act(async () => {});
    await act(async () => {
      await result.current.stepQueue();
    });
    expect(result.current.queueNotice).toBe("放行失败");
    expect(result.current.queueStepBusy).toBe(false);
  });

  it("停止全部用服务端快照回填并刷新运行态", async () => {
    mocks.stopAllQueue.mockResolvedValue(
      snapshot({ paused: false, busy: false }),
    );
    const { result, onRefresh } = renderQueue();
    await act(async () => {});
    await act(async () => {
      await result.current.stopAllQueue();
    });
    expect(mocks.stopAllQueue).toHaveBeenCalledWith(1);
    expect(result.current.queue?.busy).toBe(false);
    expect(onRefresh).toHaveBeenCalledTimes(1);
    expect(result.current.queueStopAllBusy).toBe(false);
  });

  it("停止全部失败写入 notice 且不刷新", async () => {
    mocks.stopAllQueue.mockRejectedValue(new Error("停止失败"));
    const { result, onRefresh } = renderQueue();
    await act(async () => {});
    await act(async () => {
      await result.current.stopAllQueue();
    });
    expect(result.current.queueNotice).toBe("停止失败");
    expect(onRefresh).not.toHaveBeenCalled();
    expect(result.current.queueStopAllBusy).toBe(false);
  });

  it("上移/下移携带方向并用服务端快照回填", async () => {
    mocks.moveQueueJob.mockResolvedValue(snapshot());
    const { result } = renderQueue();
    await act(async () => {});
    await act(async () => {
      await result.current.moveQueueJob(9, "up");
    });
    expect(mocks.moveQueueJob).toHaveBeenCalledWith(1, 9, "up");
    expect(result.current.movingQueueJobId).toBeNull();

    await act(async () => {
      await result.current.moveQueueJob(9, "down");
    });
    expect(mocks.moveQueueJob).toHaveBeenLastCalledWith(1, 9, "down");
  });

  it("上移/下移失败写入 notice", async () => {
    mocks.moveQueueJob.mockRejectedValue(new Error("移动失败"));
    const { result } = renderQueue();
    await act(async () => {});
    await act(async () => {
      await result.current.moveQueueJob(9, "down");
    });
    expect(result.current.queueNotice).toBe("移动失败");
    expect(result.current.movingQueueJobId).toBeNull();
  });

  it("reset 清空快照、错误与操作反馈", async () => {
    mocks.queue.mockResolvedValueOnce(snapshot({ jobs: [queueJob()] }));
    const { result } = renderQueue();
    await act(async () => {});
    mocks.queue.mockRejectedValueOnce(new Error("刷新失败"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2500);
    });
    mocks.cancelQueueJob.mockRejectedValue(new Error("取消失败"));
    await act(async () => {
      await result.current.cancelQueueJob(5);
    });
    expect(result.current.queueNotice).toBe("取消失败");
    expect(result.current.queueError).toBe(true);

    act(() => {
      result.current.reset();
    });
    expect(result.current.queue).toBeNull();
    expect(result.current.queueError).toBe(false);
    expect(result.current.queueNotice).toBeNull();
    expect(result.current.cancellingQueueJobId).toBeNull();
  });
});
