// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CollaborationBatch, Discussion } from "@moon/shared";
import { useRoomDiscussion } from "./useRoomDiscussion";

const mocks = vi.hoisted(() => ({
  discussionsLatest: vi.fn(),
  collaborationsLatest: vi.fn(),
  discussionsStop: vi.fn(),
  discussionsResume: vi.fn(),
  collaborationsStop: vi.fn(),
  collaborationsContinue: vi.fn(),
  collaborationsSkip: vi.fn(),
  collaborationsRework: vi.fn(),
}));

vi.mock("../api/client", () => ({
  api: {
    discussions: {
      latest: mocks.discussionsLatest,
      stop: mocks.discussionsStop,
      resume: mocks.discussionsResume,
    },
    collaborations: {
      latest: mocks.collaborationsLatest,
      stop: mocks.collaborationsStop,
      continueBatch: mocks.collaborationsContinue,
      skipStep: mocks.collaborationsSkip,
      reworkStep: mocks.collaborationsRework,
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

function discussion(overrides: Partial<Discussion> = {}): Discussion {
  return {
    id: 1,
    roomId: 1,
    topic: "话题",
    status: "running",
    currentRound: 1,
    maxRounds: 3,
    participantIds: [2, 3],
    createdByAgentId: 9,
    stopReason: null,
    summary: null,
    createdAt: 1,
    updatedAt: 10,
    ...overrides,
  };
}

function collaboration(
  overrides: Partial<CollaborationBatch> = {},
): CollaborationBatch {
  return {
    id: 1,
    roomId: 1,
    moderatorAgentId: 9,
    userMessageId: 1,
    status: "running",
    currentRound: 1,
    maxRounds: 3,
    stopReason: null,
    stopRequested: false,
    awaitingStep: false,
    pendingAssignmentId: null,
    summary: null,
    reviewRunId: null,
    assignments: [],
    createdAt: 1,
    updatedAt: 10,
    ...overrides,
  };
}

function renderDiscussion(
  overrides: Partial<Parameters<typeof useRoomDiscussion>[0]> = {},
) {
  const agentNameById = new Map([
    [2, "成员2"],
    [3, "成员3"],
  ]);
  const onError = vi.fn();
  const view = renderHook(
    (props: Parameters<typeof useRoomDiscussion>[0]) =>
      useRoomDiscussion(props),
    {
      initialProps: { roomId: 1, agentNameById, onError, ...overrides },
    },
  );
  return { ...view, onError };
}

beforeEach(() => {
  vi.clearAllMocks();
  mocks.discussionsLatest.mockResolvedValue(null);
  mocks.collaborationsLatest.mockResolvedValue(null);
});

afterEach(() => {
  cleanup();
});

describe("useRoomDiscussion", () => {
  it("实时快照按 updatedAt 单调接受，旧快照被丢弃", () => {
    const { result } = renderDiscussion();
    act(() => {
      result.current.applyState({
        unit: "discussion",
        snapshot: discussion({ updatedAt: 20, topic: "新话题" }),
      });
      result.current.applyState({
        unit: "collaboration",
        snapshot: collaboration({ updatedAt: 20, summary: "新汇总" }),
      });
    });
    expect(result.current.discussion?.topic).toBe("新话题");
    expect(result.current.collaboration?.summary).toBe("新汇总");

    act(() => {
      result.current.applyState({
        unit: "discussion",
        snapshot: discussion({ updatedAt: 10, topic: "旧话题" }),
      });
      result.current.applyState({
        unit: "collaboration",
        snapshot: collaboration({ updatedAt: 10, summary: "旧汇总" }),
      });
    });
    expect(result.current.discussion?.topic).toBe("新话题");
    expect(result.current.collaboration?.summary).toBe("新汇总");
  });

  it("重同步拉取两个快照，且不覆盖更新的实时状态", async () => {
    mocks.discussionsLatest.mockResolvedValue(
      discussion({ updatedAt: 20, topic: "REST 讨论" }),
    );
    mocks.collaborationsLatest.mockResolvedValue(
      collaboration({ updatedAt: 20, summary: "REST 汇总" }),
    );
    const { result } = renderDiscussion();
    act(() => {
      result.current.applyState({
        unit: "discussion",
        snapshot: discussion({ updatedAt: 30, topic: "实时讨论" }),
      });
    });
    await act(async () => {
      await result.current.refreshSnapshots();
    });
    expect(mocks.discussionsLatest).toHaveBeenCalledWith(1);
    expect(mocks.collaborationsLatest).toHaveBeenCalledWith(1);
    expect(result.current.discussion?.topic).toBe("实时讨论");
    expect(result.current.collaboration?.summary).toBe("REST 汇总");
  });

  it("房间加载初始化：两个快照生效，委派只接受不旧的快照", () => {
    const { result } = renderDiscussion();
    act(() => {
      result.current.initialize(
        discussion({ id: 2, topic: "加载讨论" }),
        collaboration({ id: 3, summary: "加载汇总" }),
      );
    });
    expect(result.current.discussion?.topic).toBe("加载讨论");
    expect(result.current.collaboration?.summary).toBe("加载汇总");

    act(() => {
      result.current.applyState({
        unit: "collaboration",
        snapshot: collaboration({ id: 3, summary: "实时汇总", updatedAt: 30 }),
      });
      result.current.initialize(
        discussion({ id: 2, topic: "加载讨论" }),
        collaboration({ id: 3, summary: "旧汇总", updatedAt: 20 }),
      );
    });
    expect(result.current.collaboration?.summary).toBe("实时汇总");
  });

  it("重同步失败时把错误交给页面", async () => {
    mocks.discussionsLatest.mockRejectedValue(new Error("拉取失败"));
    const { result, onError } = renderDiscussion();
    await act(async () => {
      await result.current.refreshSnapshots();
    });
    expect(onError).toHaveBeenCalledWith("拉取失败");
  });

  it("停止讨论只在 running 时调用 API，并回填服务端快照", async () => {
    const stopped = discussion({
      id: 5,
      status: "stopped",
      stopReason: "user_stop",
      updatedAt: 40,
    });
    mocks.discussionsStop.mockResolvedValue(stopped);
    const { result } = renderDiscussion();
    act(() => {
      result.current.applyState({ unit: "discussion", snapshot: discussion({ id: 5 }) });
    });
    await act(async () => {
      await result.current.stopDiscussion();
    });
    expect(mocks.discussionsStop).toHaveBeenCalledWith(1, 5);
    expect(result.current.discussion?.status).toBe("stopped");
    expect(result.current.discussionStopReason).toBe("用户手动停止");

    mocks.discussionsStop.mockClear();
    await act(async () => {
      await result.current.stopDiscussion();
    });
    expect(mocks.discussionsStop).not.toHaveBeenCalled();
  });

  it("停止失败写入讨论错误", async () => {
    mocks.discussionsStop.mockRejectedValue(new Error("停止失败"));
    const { result } = renderDiscussion();
    act(() => {
      result.current.applyState({ unit: "discussion", snapshot: discussion() });
    });
    await act(async () => {
      await result.current.stopDiscussion();
    });
    expect(result.current.discussionError).toBe("停止失败");
    expect(result.current.stoppingDiscussion).toBe(false);
  });

  it("续跑只对 failed 讨论调用 API", async () => {
    mocks.discussionsResume.mockResolvedValue(
      discussion({ id: 7, status: "running", updatedAt: 50 }),
    );
    const { result } = renderDiscussion();
    act(() => {
      result.current.applyState({
        unit: "discussion",
        snapshot: discussion({ id: 7, status: "completed" }),
      });
    });
    await act(async () => {
      await result.current.resumeDiscussion();
    });
    expect(mocks.discussionsResume).not.toHaveBeenCalled();

    act(() => {
      result.current.applyState({
        unit: "discussion",
        snapshot: discussion({ id: 7, status: "failed", updatedAt: 30 }),
      });
    });
    await act(async () => {
      await result.current.resumeDiscussion();
    });
    expect(mocks.discussionsResume).toHaveBeenCalledWith(1, 7);
    expect(result.current.discussion?.status).toBe("running");
  });

  it("续跑失败写入讨论错误", async () => {
    mocks.discussionsResume.mockRejectedValue(new Error("续跑失败"));
    const { result } = renderDiscussion();
    act(() => {
      result.current.applyState({
        unit: "discussion",
        snapshot: discussion({ status: "failed" }),
      });
    });
    await act(async () => {
      await result.current.resumeDiscussion();
    });
    expect(result.current.discussionError).toBe("续跑失败");
    expect(result.current.resumingDiscussion).toBe(false);
  });

  it("停止委派只在 running 且未请求停止时调用 API", async () => {
    mocks.collaborationsStop.mockResolvedValue(
      collaboration({ id: 8, stopRequested: true, updatedAt: 60 }),
    );
    const { result } = renderDiscussion();
    act(() => {
      result.current.applyState({
        unit: "collaboration",
        snapshot: collaboration({ id: 8 }),
      });
    });
    await act(async () => {
      await result.current.stopCollaboration();
    });
    expect(mocks.collaborationsStop).toHaveBeenCalledWith(1, 8);
    expect(result.current.collaboration?.stopRequested).toBe(true);
    expect(result.current.collaborationStopReason).toBeNull();

    mocks.collaborationsStop.mockClear();
    await act(async () => {
      await result.current.stopCollaboration();
    });
    expect(mocks.collaborationsStop).not.toHaveBeenCalled();
  });

  it("停止委派失败写入委派错误", async () => {
    mocks.collaborationsStop.mockRejectedValue(new Error("取消失败"));
    const { result } = renderDiscussion();
    act(() => {
      result.current.applyState({
        unit: "collaboration",
        snapshot: collaboration(),
      });
    });
    await act(async () => {
      await result.current.stopCollaboration();
    });
    expect(result.current.collaborationError).toBe("取消失败");
    expect(result.current.stoppingCollaboration).toBe(false);
  });

  it("继续、跳过与返工调用对应接口并接受较新快照", async () => {
    mocks.collaborationsContinue.mockResolvedValue(
      collaboration({ updatedAt: 11, awaitingStep: false }),
    );
    mocks.collaborationsSkip.mockResolvedValue(
      collaboration({ updatedAt: 12, pendingAssignmentId: 2 }),
    );
    mocks.collaborationsRework.mockResolvedValue(
      collaboration({ updatedAt: 13, awaitingStep: false }),
    );
    const { result } = renderDiscussion();
    act(() => {
      result.current.applyState({
        unit: "collaboration",
        snapshot: collaboration({ updatedAt: 10 }),
      });
    });

    await act(async () => {
      await result.current.continueCollaboration();
    });
    expect(mocks.collaborationsContinue).toHaveBeenCalledWith(1, 1);
    expect(result.current.collaboration?.updatedAt).toBe(11);

    await act(async () => {
      await result.current.skipCollaborationStep();
    });
    expect(mocks.collaborationsSkip).toHaveBeenCalledWith(1, 1);
    expect(result.current.collaboration?.updatedAt).toBe(12);

    await act(async () => {
      await result.current.reworkCollaborationStep("补充说明");
    });
    expect(mocks.collaborationsRework).toHaveBeenCalledWith(
      1,
      1,
      "补充说明",
    );
    expect(result.current.collaboration?.updatedAt).toBe(13);
    expect(result.current.collaborationError).toBeNull();
  });

  it("旧的动作响应不覆盖较新的实时快照", async () => {
    mocks.collaborationsContinue.mockResolvedValue(
      collaboration({ updatedAt: 5, awaitingStep: false }),
    );
    const { result } = renderDiscussion();
    act(() => {
      result.current.applyState({
        unit: "collaboration",
        snapshot: collaboration({ updatedAt: 20 }),
      });
    });
    await act(async () => {
      await result.current.continueCollaboration();
    });
    expect(result.current.collaboration?.updatedAt).toBe(20);
  });

  it("动作进行中保持忙碌且并发点击只发一次", async () => {
    let resolve!: (value: CollaborationBatch) => void;
    mocks.collaborationsContinue.mockReturnValue(
      new Promise<CollaborationBatch>((done) => {
        resolve = done;
      }),
    );
    const { result } = renderDiscussion();
    act(() => {
      result.current.applyState({
        unit: "collaboration",
        snapshot: collaboration({ updatedAt: 10 }),
      });
    });
    let pending!: Promise<void>;
    act(() => {
      pending = result.current.continueCollaboration();
    });
    expect(result.current.collaborationActionBusy).toBe(true);
    await act(async () => {
      await result.current.continueCollaboration();
    });
    expect(mocks.collaborationsContinue).toHaveBeenCalledTimes(1);
    await act(async () => {
      resolve(collaboration({ updatedAt: 11, awaitingStep: false }));
      await pending;
    });
    expect(result.current.collaborationActionBusy).toBe(false);
  });

  it("动作失败写入委派错误并复位忙碌", async () => {
    mocks.collaborationsSkip.mockRejectedValue(new Error("跳过失败"));
    const { result } = renderDiscussion();
    act(() => {
      result.current.applyState({
        unit: "collaboration",
        snapshot: collaboration({ updatedAt: 10 }),
      });
    });
    await act(async () => {
      await result.current.skipCollaborationStep();
    });
    expect(result.current.collaborationError).toBe("跳过失败");
    expect(result.current.collaborationActionBusy).toBe(false);
  });

  it("参与者名称按 agentNameById 解析，未知成员回退编号", () => {
    const { result } = renderDiscussion();
    act(() => {
      result.current.applyState({
        unit: "discussion",
        snapshot: discussion({ participantIds: [2, 4] }),
      });
    });
    expect(result.current.discussionParticipantNames).toBe("成员2、#4");
  });

  it("当前轮委派按指派状态计数", () => {
    const { result } = renderDiscussion();
    act(() => {
      result.current.applyState({
        unit: "collaboration",
        snapshot: collaboration({
          currentRound: 2,
          assignments: [
            {
              id: 1,
              batchId: 1,
              round: 1,
              agentId: 2,
              instruction: "旧轮",
              status: "succeeded",
              runId: 1,
              messageId: 1,
              error: null,
              startedAt: 1,
              attempt: 1,
              feedback: null,
              createdAt: 1,
              finishedAt: 2,
            },
            {
              id: 2,
              batchId: 1,
              round: 2,
              agentId: 3,
              instruction: "本轮",
              status: "running",
              runId: 2,
              messageId: null,
              error: null,
              startedAt: 3,
              attempt: 1,
              feedback: null,
              createdAt: 3,
              finishedAt: null,
            },
          ],
        }),
      });
    });
    expect(result.current.collaborationRoundAssignments).toHaveLength(1);
    expect(result.current.collaborationCounts).toMatchObject({
      total: 1,
      running: 1,
    });
  });
});
