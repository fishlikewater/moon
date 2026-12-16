import { describe, expect, it } from "vitest";
import type {
  Message,
  RoomEvent,
  RoomState,
  RunActivity,
} from "@moon/shared";
import {
  initialRoomChatState,
  mergeMessages,
  roomChatReducer,
  type RoomChatAction,
  type RoomChatState,
} from "./roomChatReducer";

const ROOM = 3;

function message(overrides: Partial<Message> = {}): Message {
  return {
    id: 1,
    roomId: ROOM,
    seq: 1,
    senderType: "agent",
    senderAgentId: 7,
    status: "streaming",
    kind: "reply",
    runId: 41,
    content: "",
    taskId: null,
    replyToMessageId: null,
    discussion: null,
    collaboration: null,
    attachments: [],
    reactions: [],
    createdAt: 1,
    ...overrides,
  };
}

function eventAction(
  payload: RoomEvent,
  atBottom = true,
  now = 1_000,
): RoomChatAction {
  return {
    kind: "event",
    event: payload,
    roomId: ROOM,
    atBottom,
    now,
  };
}

function activityAction(payload: RoomEvent): RoomChatAction {
  return {
    kind: "event",
    event: payload,
    roomId: ROOM,
    atBottom: true,
    now: 1_000,
    collectActivities: true,
  };
}

function apply(state: RoomChatState, action: RoomChatAction): RoomChatState {
  return roomChatReducer(state, action).state;
}

describe("roomChatReducer / 消息流", () => {
  it("message_delta 只累积到目标消息", () => {
    let state = apply(initialRoomChatState, {
      kind: "history",
      messages: [
        message({ id: 1, seq: 1, content: "你好" }),
        message({ id: 2, seq: 2, content: "另一条" }),
      ],
    });

    state = apply(
      state,
      eventAction({
        type: "message_delta",
        roomId: ROOM,
        messageId: 1,
        text: "，世界",
      }),
    );

    expect(state.messages.find((item) => item.id === 1)?.content).toBe(
      "你好，世界",
    );
    expect(state.messages.find((item) => item.id === 2)?.content).toBe("另一条");
  });

  it("message_delta 首片携带 createdAt 时更新目标消息时间，后续增量保持不变", () => {
    let state = apply(initialRoomChatState, {
      kind: "history",
      messages: [
        message({ id: 1, seq: 1, content: "另一条" }),
        message({ id: 2, seq: 2, content: "", createdAt: 100 }),
      ],
    });
    const untouched = state.messages[0];

    state = apply(
      state,
      eventAction({
        type: "message_delta",
        roomId: ROOM,
        messageId: 2,
        text: "首片",
        createdAt: 250,
      }),
    );
    expect(state.messages.find((item) => item.id === 2)).toMatchObject({
      content: "首片",
      createdAt: 250,
    });
    expect(state.messages[0]).toBe(untouched);

    state = apply(
      state,
      eventAction({
        type: "message_delta",
        roomId: ROOM,
        messageId: 2,
        text: "续片",
      }),
    );
    expect(state.messages.find((item) => item.id === 2)).toMatchObject({
      content: "首片续片",
      createdAt: 250,
    });
    expect(state.messages[0]).toBe(untouched);
  });

  it("2000 条消息上 300 次增量只替换目标消息对象", () => {
    const history = Array.from({ length: 2000 }, (_, index) =>
      message({
        id: index + 1,
        seq: index + 1,
        status: "final",
        content: `第 ${index + 1} 条`,
      }),
    );
    let state = apply(initialRoomChatState, { kind: "history", messages: history });
    const before = state.messages;

    for (let index = 0; index < 300; index += 1) {
      state = apply(
        state,
        eventAction({
          type: "message_delta",
          roomId: ROOM,
          messageId: 2000,
          text: ".",
        }),
      );
    }

    expect(state.messages).toHaveLength(2000);
    expect(state.messages[1999]?.content).toBe(`第 2000 条${".".repeat(300)}`);
    // 未命中的消息保持同一引用：流式更新是有界替换，不是全表对象重建。
    for (let index = 0; index < 1999; index += 1) {
      expect(state.messages[index]).toBe(before[index]);
    }
    expect(state.messages[1999]).not.toBe(before[1999]);
    expect(state.messages).not.toBe(before);
  });

  it("迟到的 message_final 即使正文更短也覆盖 streaming 版本", () => {
    const streamed = message({
      id: 5,
      seq: 5,
      status: "streaming",
      content: "很长很长的一段流式增量文本",
    });
    const finalized = message({
      id: 5,
      seq: 5,
      status: "final",
      content: "短",
    });

    let state = apply(initialRoomChatState, {
      kind: "history",
      messages: [streamed],
    });
    state = apply(
      state,
      eventAction({ type: "message_final", roomId: ROOM, message: finalized }),
    );

    expect(state.messages).toHaveLength(1);
    expect(state.messages[0].status).toBe("final");
    expect(state.messages[0].content).toBe("短");
  });

  it("message_started 追加阶段消息并登记运行归属", () => {
    const phase = message({ id: 9, seq: 9, runId: null });

    const state = apply(
      initialRoomChatState,
      eventAction({
        type: "message_started",
        roomId: ROOM,
        runId: 33,
        message: phase,
      }),
    );

    expect(state.runIdByMessageId[9]).toBe(33);
    expect(state.messages.map((item) => item.id)).toEqual([9]);
    // 阶段切换不改变运行登记本身。
    expect(state.activeRuns).toEqual({});
  });

  it("message_reactions_changed 只替换目标消息的反应", () => {
    let state = apply(initialRoomChatState, {
      kind: "history",
      messages: [
        message({ id: 1, seq: 1 }),
        message({ id: 2, seq: 2 }),
      ],
    });
    const reactions = [{ emoji: "👍", count: 2, reactedByMe: true }];

    state = apply(
      state,
      eventAction({
        type: "message_reactions_changed",
        roomId: ROOM,
        messageId: 2,
        reactions,
      }),
    );

    expect(state.messages[0].reactions).toEqual([]);
    expect(state.messages[1].reactions).toEqual(reactions);
  });
});

describe("roomChatReducer / 运行生命周期", () => {
  it("run_started 登记运行、播报并刷新队列", () => {
    const start = message({ id: 1, seq: 1, runId: 41 });

    const result = roomChatReducer(
      initialRoomChatState,
      eventAction(
        {
          type: "run_started",
          roomId: ROOM,
          runId: 41,
          agentId: 7,
          messageId: 1,
          message: start,
        },
        true,
        1_000,
      ),
    );

    expect(result.state.activeRuns[41]).toEqual({
      runId: 41,
      agentId: 7,
      messageId: 1,
      startedAt: 1_000,
    });
    expect(result.state.announcement).toBe("成员开始回复");
    expect(result.state.messages.map((item) => item.id)).toEqual([1]);
    expect(result.effects).toEqual([{ kind: "refresh", target: "queue" }]);
  });

  it("话题运行不清理主线播报与建议", () => {
    const state: RoomChatState = {
      ...initialRoomChatState,
      announcement: "主线播报",
      suggestion: { roomId: ROOM, runId: 9, text: "主线建议", createdAt: 1 },
    };
    const result = roomChatReducer(
      state,
      eventAction({
        type: "run_started",
        roomId: ROOM,
        runId: 42,
        agentId: 7,
        messageId: 4,
        message: message({ id: 4, seq: 4, runId: 42, threadRootId: 1 }),
      }),
    );

    expect(result.state.activeRuns[42]).toBeDefined();
    expect(result.state.announcement).toBe("主线播报");
    expect(result.state.suggestion).toEqual(state.suggestion);
    expect(result.state.messages.map((item) => item.id)).toEqual([4]);
  });

  it("话题回复落定不增加主线未读或播报", () => {
    const started = apply(
      initialRoomChatState,
      eventAction({
        type: "run_started",
        roomId: ROOM,
        runId: 42,
        agentId: 7,
        messageId: 4,
        message: message({ id: 4, seq: 4, runId: 42, threadRootId: 1 }),
      }),
    );
    const result = roomChatReducer(
      started,
      eventAction(
        {
          type: "message_final",
          roomId: ROOM,
          message: message({
            id: 5,
            seq: 5,
            runId: 42,
            threadRootId: 1,
            status: "final",
            content: "线程回复",
          }),
        },
        false,
        2_000,
      ),
    );

    expect(result.state.activeRuns[42]).toBeUndefined();
    expect(result.state.unseenCount).toBe(0);
    expect(result.state.announcement).toBe("");
    expect(result.state.messages.map((item) => item.id)).toEqual([4, 5]);
  });

  it("message_deleted 移除占位消息与对应运行态", () => {    let state = apply(
      initialRoomChatState,
      eventAction(
        {
          type: "run_started",
          roomId: ROOM,
          runId: 41,
          agentId: 7,
          messageId: 1,
          message: message({ id: 1, seq: 1, runId: 41 }),
        },
        true,
        1_000,
      ),
    );
    expect(state.activeRuns[41]).toBeDefined();

    state = apply(
      state,
      eventAction({
        type: "message_deleted",
        roomId: ROOM,
        messageId: 1,
        runId: 41,
      }),
    );

    expect(state.messages).toEqual([]);
    expect(state.activeRuns[41]).toBeUndefined();
    expect(state.runIdByMessageId[1]).toBeUndefined();
  });

  it("message_deleted 缺少 runId 时仍按消息映射清理运行态", () => {
    let state = apply(
      initialRoomChatState,
      eventAction({
        type: "run_started",
        roomId: ROOM,
        runId: 42,
        agentId: 7,
        messageId: 2,
        message: message({ id: 2, seq: 2, runId: 42 }),
      }),
    );

    state = apply(
      state,
      eventAction({
        type: "message_deleted",
        roomId: ROOM,
        messageId: 2,
        runId: null,
      }),
    );

    expect(state.messages).toEqual([]);
    expect(state.activeRuns[42]).toBeUndefined();
    expect(state.runIdByMessageId[2]).toBeUndefined();
  });

  it("progress 终态不结束运行，reply 终态结束并按 now 记录耗时", () => {
    const start = message({ id: 1, seq: 1, runId: 41 });
    let state = apply(
      initialRoomChatState,
      eventAction(
        {
          type: "run_started",
          roomId: ROOM,
          runId: 41,
          agentId: 7,
          messageId: 1,
          message: start,
        },
        true,
        1_000,
      ),
    );
    expect(Object.keys(state.activeRuns)).toEqual(["41"]);

    state = apply(
      state,
      eventAction(
        {
          type: "message_final",
          roomId: ROOM,
          message: message({
            id: 2,
            seq: 2,
            runId: 41,
            kind: "progress",
            status: "final",
            content: "阶段总结",
          }),
        },
        true,
        2_000,
      ),
    );
    expect(Object.keys(state.activeRuns)).toEqual(["41"]);
    expect(state.runDurations).toEqual({});

    state = apply(
      state,
      eventAction(
        {
          type: "message_final",
          roomId: ROOM,
          message: message({
            id: 3,
            seq: 3,
            runId: 41,
            kind: "reply",
            status: "final",
            content: "最终回复",
          }),
        },
        true,
        3_000,
      ),
    );
    expect(state.activeRuns).toEqual({});
    expect(state.runDurations[41]).toBe(2_000);
  });

  it("不贴底时累积未读数，贴底时不累积；mark_seen 清零", () => {
    const reply = message({
      id: 2,
      seq: 2,
      status: "final",
      content: "回复",
    });

    const away = apply(
      initialRoomChatState,
      eventAction(
        { type: "message_final", roomId: ROOM, message: reply },
        false,
      ),
    );
    expect(away.unseenCount).toBe(1);
    expect(away.announcement).toBe("成员回复已完成");

    const atBottom = apply(
      initialRoomChatState,
      eventAction({ type: "message_final", roomId: ROOM, message: reply }, true),
    );
    expect(atBottom.unseenCount).toBe(0);

    expect(apply(away, { kind: "mark_seen" }).unseenCount).toBe(0);
  });

  it("unseen_sync 用服务端值覆盖本地未读，负数归零", () => {
    const synced = apply(initialRoomChatState, {
      kind: "unseen_sync",
      count: 3,
    });
    expect(synced.unseenCount).toBe(3);
    expect(
      apply(synced, { kind: "unseen_sync", count: 5 }).unseenCount,
    ).toBe(5);
    expect(
      apply(synced, { kind: "unseen_sync", count: -2 }).unseenCount,
    ).toBe(0);
    expect(apply(synced, { kind: "mark_seen" }).unseenCount).toBe(0);
  });
});

describe("roomChatReducer / 房间与同步", () => {
  it("跨房间事件被丢弃，不改变状态也不产生副作用", () => {
    const result = roomChatReducer(
      initialRoomChatState,
      eventAction({
        type: "message_delta",
        roomId: ROOM + 1,
        messageId: 1,
        text: "别的房间",
      }),
    );

    expect(result.state).toBe(initialRoomChatState);
    expect(result.effects).toEqual([]);
  });

  it("state_changed 上抛完整快照，聊天状态不变", () => {
    const taskState: RoomState = {
      unit: "task",
      snapshot: {
        id: 8,
        roomId: ROOM,
        title: "看板任务",
        description: "",
        status: "in_progress",
        priority: "normal",
        assigneeAgentId: null,
        dueAt: null,
        scheduledAt: null,
        plan: null,
        createdByAgentId: 1,
        worktreePath: null,
        worktreeBranch: null,
        sourceKind: null,
        sourceRef: null,
        sourceActor: null,
        policyVersion: null,
    rules: "",
        createdAt: 1,
        updatedAt: 2,
      },
    };

    const result = roomChatReducer(
      initialRoomChatState,
      eventAction({ type: "state_changed", roomId: ROOM, state: taskState }),
    );

    expect(result.state).toBe(initialRoomChatState);
    expect(result.effects).toEqual([{ kind: "state", state: taskState }]);
  });

  it("history_cleared 触发三项刷新与整体重拉", () => {
    const result = roomChatReducer(
      initialRoomChatState,
      eventAction({ type: "history_cleared", roomId: ROOM }),
    );

    expect(result.effects).toContainEqual({
      kind: "refresh",
      target: "context",
    });
    expect(result.effects).toContainEqual({ kind: "refresh", target: "queue" });
    expect(result.effects).toContainEqual({ kind: "refresh", target: "files" });
    expect(result.effects).toContainEqual({ kind: "reload_messages" });
    expect(result.effects).toHaveLength(4);
  });

  it("resync 合并历史、按 streaming 重建运行并派发页面重拉", () => {
    const local = message({
      id: 1,
      seq: 1,
      runId: 41,
      status: "streaming",
      content: "本地增量更长",
    });
    let state = apply(initialRoomChatState, {
      kind: "history",
      messages: [local],
    });

    const result = roomChatReducer(state, {
      kind: "resync",
      messages: [
        message({
          id: 1,
          seq: 1,
          runId: 41,
          status: "streaming",
          content: "服务端",
        }),
        message({
          id: 2,
          seq: 2,
          runId: null,
          status: "final",
          senderAgentId: null,
          content: "已完成",
        }),
      ],
      now: 9_000,
    });

    // 合并保持单调：本地更长的流式正文不会被服务端旧快照截短。
    expect(result.state.messages.find((item) => item.id === 1)?.content).toBe(
      "本地增量更长",
    );
    expect(result.state.activeRuns[41]).toEqual({
      runId: 41,
      agentId: 7,
      messageId: 1,
      startedAt: 1,
    });
    expect(result.effects).toContainEqual({ kind: "resync" });
    expect(result.effects).toContainEqual({
      kind: "refresh",
      target: "context",
    });
  });

  it("history 从 streaming 消息重建活跃运行，startedAt 取消息创建时间", () => {
    const state = apply(initialRoomChatState, {
      kind: "history",
      messages: [
        message({
          id: 2,
          seq: 2,
          runId: 43,
          createdAt: 500,
          content: "仍在生成",
        }),
      ],
    });

    expect(state.activeRuns[43]).toEqual({
      runId: 43,
      agentId: 7,
      messageId: 2,
      startedAt: 500,
    });
  });

  it("history 优先用 runStartedAt 作为运行起点，内容锚定后仍保留工具阶段耗时", () => {
    const state = apply(initialRoomChatState, {
      kind: "history",
      messages: [
        message({
          id: 2,
          seq: 2,
          runId: 43,
          createdAt: 900,
          runStartedAt: 500,
          content: "首片内容后锚定",
        }),
      ],
    });

    expect(state.activeRuns[43]).toEqual({
      runId: 43,
      agentId: 7,
      messageId: 2,
      startedAt: 500,
    });
  });

  it("history 与 resync 保留本会话已登记起点，不被锚定后的 createdAt 覆盖", () => {
    let state = apply(
      initialRoomChatState,
      eventAction(
        {
          type: "run_started",
          roomId: ROOM,
          runId: 43,
          agentId: 7,
          messageId: 2,
          message: message({ id: 2, seq: 2, runId: 43, createdAt: 100 }),
        },
        true,
        400,
      ),
    );
    expect(state.activeRuns[43]?.startedAt).toBe(400);

    state = apply(state, {
      kind: "history",
      messages: [
        message({
          id: 2,
          seq: 2,
          runId: 43,
          createdAt: 900,
          content: "历史快照",
        }),
      ],
    });
    expect(state.activeRuns[43]?.startedAt).toBe(400);

    state = apply(state, {
      kind: "resync",
      messages: [
        message({
          id: 2,
          seq: 2,
          runId: 43,
          createdAt: 950,
          content: "重同步快照",
        }),
      ],
      now: 2_000,
    });
    expect(state.activeRuns[43]?.startedAt).toBe(400);
  });

  it("message_delta 锚定内容时间后，运行耗时仍从运行起点计算", () => {
    let state = apply(
      initialRoomChatState,
      eventAction(
        {
          type: "run_started",
          roomId: ROOM,
          runId: 43,
          agentId: 7,
          messageId: 2,
          message: message({ id: 2, seq: 2, runId: 43, createdAt: 1_000 }),
        },
        true,
        1_000,
      ),
    );
    state = apply(
      state,
      eventAction(
        {
          type: "message_delta",
          roomId: ROOM,
          messageId: 2,
          text: "首片",
          createdAt: 2_000,
        },
        true,
        2_000,
      ),
    );
    state = apply(
      state,
      eventAction(
        {
          type: "message_final",
          roomId: ROOM,
          message: message({
            id: 2,
            seq: 2,
            runId: 43,
            status: "final",
            content: "完成",
            createdAt: 2_000,
          }),
        },
        true,
        5_000,
      ),
    );

    expect(state.runDurations[43]).toBe(4_000);
  });

  it("history 没有 streaming 消息时清空旧的活跃运行", () => {
    let state = apply(initialRoomChatState, {
      kind: "history",
      messages: [message({ id: 1, seq: 1, runId: 41 })],
    });
    expect(Object.keys(state.activeRuns)).toEqual(["41"]);

    state = apply(state, {
      kind: "history",
      messages: [
        message({
          id: 1,
          seq: 1,
          runId: 41,
          status: "final",
          content: "完成",
        }),
      ],
    });

    expect(state.activeRuns).toEqual({});
  });

  it("replace_history 只按新快照重建，不保留幽灵运行", () => {
    let state = apply(initialRoomChatState, {
      kind: "history",
      messages: [message({ id: 1, seq: 1, runId: 41 })],
    });
    state = apply(state, {
      kind: "replace_history",
      messages: [
        message({
          id: 4,
          seq: 1,
          runId: 44,
          createdAt: 700,
          content: "新运行",
        }),
      ],
    });

    expect(Object.keys(state.activeRuns)).toEqual(["44"]);
    expect(state.activeRuns[44]?.startedAt).toBe(700);
  });

  it("resync 拉取失败时仍派发页面重拉", () => {
    const result = roomChatReducer(initialRoomChatState, {
      kind: "resync",
      messages: null,
      now: 1_000,
    });

    expect(result.state).toBe(initialRoomChatState);
    expect(result.effects).toContainEqual({ kind: "resync" });
  });

  it("reset 清空消息与运行登记", () => {
    const busy = apply(
      initialRoomChatState,
      eventAction({
        type: "run_started",
        roomId: ROOM,
        runId: 41,
        agentId: 7,
        messageId: 1,
        message: message({ id: 1, seq: 1, runId: 41 }),
      }),
    );
    expect(Object.keys(busy.activeRuns)).toEqual(["41"]);

    expect(apply(busy, { kind: "reset" })).toBe(initialRoomChatState);
  });

  it("interaction_requested 按 id 登记待审批", () => {
    const request = {
      id: "perm-1",
      kind: "permission" as const,
      title: "Bash 请求授权",
      detail: "风险等级：high",
      options: [
        {
          id: "allow_once",
          label: "允许一次",
          description: null,
          kind: "allow_once",
        },
      ],
      expiresAt: 9_000,
    };
    const state = apply(
      initialRoomChatState,
      eventAction({
        type: "interaction_requested",
        roomId: ROOM,
        runId: 41,
        request,
      }),
    );
    expect(state.pendingInteractions["perm-1"]).toEqual({
      runId: 41,
      request,
    });
  });

  it("interaction_resolved 移除对应待审批", () => {
    const request = {
      id: "perm-1",
      kind: "permission" as const,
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
      expiresAt: 9_000,
    };
    const requested = apply(
      initialRoomChatState,
      eventAction({
        type: "interaction_requested",
        roomId: ROOM,
        runId: 41,
        request,
      }),
    );
    const resolved = apply(
      requested,
      eventAction({
        type: "interaction_resolved",
        roomId: ROOM,
        runId: 41,
        interactionId: "perm-1",
        decision: { type: "selected", optionId: "allow_once" },
      }),
    );
    expect(resolved.pendingInteractions).toEqual({});
  });

  it("未知交互的结果事件不改变状态", () => {
    const result = roomChatReducer(initialRoomChatState, {
      kind: "event",
      event: {
        type: "interaction_resolved",
        roomId: ROOM,
        runId: 41,
        interactionId: "missing",
        decision: { type: "cancelled" },
      },
      roomId: ROOM,
      atBottom: true,
      now: 1_000,
    });
    expect(result.state).toBe(initialRoomChatState);
  });

  it("interactions_restored 合并服务端快照与本地待审批", () => {
    const request = {
      id: "perm-2",
      kind: "permission" as const,
      title: "Bash 请求授权",
      detail: null,
      options: [],
      expiresAt: 9_000,
    };
    const requested = apply(
      initialRoomChatState,
      eventAction({
        type: "interaction_requested",
        roomId: ROOM,
        runId: 42,
        request,
      }),
    );
    const restored = apply(requested, {
      kind: "interactions_restored",
      pending: [{ runId: 43, request: { ...request, id: "perm-3" } }],
      replace: false,
    });
    expect(Object.keys(restored.pendingInteractions).sort()).toEqual([
      "perm-2",
      "perm-3",
    ]);
  });

  it("interactions_restored replace 以服务端事实为准", () => {
    const request = {
      id: "perm-4",
      kind: "permission" as const,
      title: "Bash 请求授权",
      detail: null,
      options: [],
      expiresAt: 9_000,
    };
    const requested = apply(
      initialRoomChatState,
      eventAction({
        type: "interaction_requested",
        roomId: ROOM,
        runId: 42,
        request,
      }),
    );
    const restored = apply(requested, {
      kind: "interactions_restored",
      pending: [{ runId: 44, request: { ...request, id: "perm-5" } }],
      replace: true,
    });
    expect(Object.keys(restored.pendingInteractions)).toEqual(["perm-5"]);
    expect(restored.pendingInteractions["perm-5"].runId).toBe(44);
  });

  it("history_cleared 不清理待审批", () => {
    const request = {
      id: "perm-3",
      kind: "permission" as const,
      title: "Bash 请求授权",
      detail: null,
      options: [],
      expiresAt: 9_000,
    };
    const requested = apply(
      initialRoomChatState,
      eventAction({
        type: "interaction_requested",
        roomId: ROOM,
        runId: 43,
        request,
      }),
    );
    const cleared = apply(
      requested,
      eventAction({ type: "history_cleared", roomId: ROOM }),
    );
    expect(cleared.pendingInteractions["perm-3"]).toBeDefined();
  });

  it("message_final reply 清理该运行的待审批，其他运行保留", () => {
    const first = {
      id: "perm-a",
      kind: "permission" as const,
      title: "Bash 请求授权",
      detail: null,
      options: [],
      expiresAt: 9_000,
    };
    let state = apply(
      initialRoomChatState,
      eventAction({
        type: "interaction_requested",
        roomId: ROOM,
        runId: 51,
        request: first,
      }),
    );
    state = apply(
      state,
      eventAction({
        type: "interaction_requested",
        roomId: ROOM,
        runId: 52,
        request: { ...first, id: "perm-b" },
      }),
    );
    const finished = apply(
      state,
      eventAction({
        type: "message_final",
        roomId: ROOM,
        message: message({ runId: 51, status: "final", content: "完成" }),
      }),
    );
    expect(finished.pendingInteractions["perm-a"]).toBeUndefined();
    expect(finished.pendingInteractions["perm-b"]).toBeDefined();
  });

  it("interactions_restored 合并无主记录，interaction_removed 移除", () => {
    const orphaned = {
      id: 91,
      runId: 61,
      request: {
        id: "perm-old",
        kind: "permission" as const,
        title: "Bash 请求授权",
        detail: null,
        options: [],
        expiresAt: 9_000,
      },
      status: "orphaned" as const,
      createdAt: 1,
      resolvedAt: 2,
    };
    const restored = apply(initialRoomChatState, {
      kind: "interactions_restored",
      pending: [],
      orphaned: [orphaned],
      replace: false,
    });
    expect(restored.orphanedInteractions[91]).toEqual(orphaned);

    const removed = apply(restored, {
      kind: "interaction_removed",
      interactionId: 91,
    });
    expect(removed.orphanedInteractions).toEqual({});
  });

  it("interactions_restored replace 清空本地无主记录", () => {
    const orphaned = {
      id: 92,
      runId: 62,
      request: {
        id: "perm-stale",
        kind: "permission" as const,
        title: "Bash 请求授权",
        detail: null,
        options: [],
        expiresAt: 9_000,
      },
      status: "expired" as const,
      createdAt: 1,
      resolvedAt: 2,
    };
    const restored = apply(initialRoomChatState, {
      kind: "interactions_restored",
      pending: [],
      orphaned: [orphaned],
      replace: false,
    });
    const refreshed = apply(restored, {
      kind: "interactions_restored",
      pending: [],
      orphaned: [],
      replace: true,
    });
    expect(refreshed.orphanedInteractions).toEqual({});
  });
});

describe("mergeMessages", () => {
  it("按 id 去重并按 seq 升序", () => {
    const merged = mergeMessages(
      [message({ id: 2, seq: 2, content: "b" })],
      [message({ id: 1, seq: 1, content: "a" })],
    );

    expect(merged.map((item) => item.id)).toEqual([1, 2]);
  });

  it("软删清空的正文覆盖本地未删除副本，且不被更长正文复活", () => {
    const alive = message({
      id: 9,
      seq: 9,
      status: "final",
      content: "仍在本地的原文",
    });
    const deleted = message({
      id: 9,
      seq: 9,
      status: "final",
      content: "",
      deletedAt: 1_700_000_000_000,
    });

    const merged = mergeMessages([alive], [deleted]);
    expect(merged[0]?.deletedAt).toBe(1_700_000_000_000);
    expect(merged[0]?.content).toBe("");

    const replayed = mergeMessages([deleted], [alive]);
    expect(replayed[0]?.deletedAt).toBe(1_700_000_000_000);
    expect(replayed[0]?.content).toBe("");
  });
});

describe("roomChatReducer / 建议下一提示", () => {
  const suggestion = {
    roomId: ROOM,
    runId: 41,
    text: "补充一条回归测试",
    createdAt: 1,
  };

  /** 历史里最后一条智能体回复的 runId；建议只有与之匹配才展示。 */
  function withReply(runId: number): RoomChatState {
    return apply(initialRoomChatState, {
      kind: "history",
      messages: [message({ id: 1, seq: 1, runId, status: "final" })],
    });
  }

  function withSuggestion(
    state: RoomChatState,
    text = suggestion.text,
    runId = suggestion.runId,
  ): RoomChatState {
    return apply(
      state,
      eventAction({
        type: "suggestion_updated",
        roomId: ROOM,
        suggestion: { ...suggestion, runId, text },
      }),
    );
  }

  it("suggestion_updated 写入建议，新运行完成后替换", () => {
    let state = withSuggestion(withReply(41));
    expect(state.suggestion?.text).toBe("补充一条回归测试");

    // 新运行：run_started 立即清空；message_final 落库后新建议才被接受。
    state = apply(
      state,
      eventAction({
        type: "run_started",
        roomId: ROOM,
        runId: 42,
        agentId: 7,
        messageId: 2,
        message: message({ id: 2, seq: 2, runId: 42 }),
      }),
    );
    expect(state.suggestion).toBeNull();
    state = apply(
      state,
      eventAction({
        type: "message_final",
        roomId: ROOM,
        message: message({
          id: 2,
          seq: 2,
          runId: 42,
          status: "final",
          content: "完成",
        }),
      }),
    );
    state = withSuggestion(state, "再跑一次全量测试", 42);
    expect(state.suggestion).toMatchObject({
      runId: 42,
      text: "再跑一次全量测试",
    });
  });

  it("run_started 与 reset 都会清除建议", () => {
    const started = apply(
      withSuggestion(withReply(41)),
      eventAction({
        type: "run_started",
        roomId: ROOM,
        runId: 42,
        agentId: 7,
        messageId: 2,
        message: message({ id: 2, seq: 2, runId: 42 }),
      }),
    );
    expect(started.suggestion).toBeNull();

    const reset = apply(withSuggestion(withReply(41)), { kind: "reset" });
    expect(reset.suggestion).toBeNull();
  });

  it("dismiss_suggestion 只清除本地展示", () => {
    const dismissed = apply(withSuggestion(withReply(41)), {
      kind: "dismiss_suggestion",
    });
    expect(dismissed.suggestion).toBeNull();
    expect(dismissed.messages).toHaveLength(1);
  });

  it("历史快照的最后回复与建议 runId 不一致时丢弃", () => {
    const kept = withSuggestion(withReply(41));
    expect(kept.suggestion?.runId).toBe(41);

    const dropped = apply(kept, {
      kind: "replace_history",
      messages: [message({ id: 4, seq: 4, runId: 42, status: "final" })],
    });
    expect(dropped.suggestion).toBeNull();
  });

  it("restore_suggestion 只在 runId 匹配最后一条回复时保留", () => {
    const base = withReply(41);
    expect(
      apply(base, { kind: "restore_suggestion", suggestion }).suggestion?.runId,
    ).toBe(41);
    expect(
      apply(base, {
        kind: "restore_suggestion",
        suggestion: { ...suggestion, runId: 99 },
      }).suggestion,
    ).toBeNull();
  });

  it("补拉建议先于历史返回时暂存，历史到达后再判断", () => {
    const pending = apply(initialRoomChatState, {
      kind: "restore_suggestion",
      suggestion,
    });
    expect(pending.suggestion).toBeNull();
    expect(pending.pendingSuggestion?.runId).toBe(41);

    const matched = apply(pending, {
      kind: "history",
      messages: [message({ id: 5, seq: 5, runId: 41, status: "final" })],
    });
    expect(matched.suggestion?.runId).toBe(41);
    expect(matched.pendingSuggestion).toBeNull();

    const stale = apply(pending, {
      kind: "history",
      messages: [message({ id: 6, seq: 6, runId: 42, status: "final" })],
    });
    expect(stale.suggestion).toBeNull();
    expect(stale.pendingSuggestion).toBeNull();
  });

  it("旧运行晚到的建议事件不覆盖新建议", () => {
    // 最后一条回复是 42：runId 41 的事件直接过期，即使当前没有建议。
    expect(withSuggestion(withReply(42), "旧建议", 41).suggestion).toBeNull();

    let shown = withSuggestion(withReply(42), "新建议", 42);
    shown = withSuggestion(shown, "旧建议", 41);
    expect(shown.suggestion).toMatchObject({ runId: 42, text: "新建议" });
  });

  it("run_started 之后旧运行的晚到建议不再展示", () => {
    let state = withSuggestion(withReply(41));
    state = apply(
      state,
      eventAction({
        type: "run_started",
        roomId: ROOM,
        runId: 42,
        agentId: 7,
        messageId: 2,
        message: message({ id: 2, seq: 2, runId: 42 }),
      }),
    );
    expect(state.suggestion).toBeNull();
    state = withSuggestion(state, "旧运行的建议", 41);
    expect(state.suggestion).toBeNull();
  });

  it("事件先于历史到达时暂存，历史到达后再判断", () => {
    const pending = withSuggestion(initialRoomChatState);
    expect(pending.suggestion).toBeNull();
    expect(pending.pendingSuggestion?.runId).toBe(41);

    const matched = apply(pending, {
      kind: "history",
      messages: [message({ id: 5, seq: 5, runId: 41, status: "final" })],
    });
    expect(matched.suggestion?.runId).toBe(41);
    expect(matched.pendingSuggestion).toBeNull();
  });

  it("关闭建议条同时丢弃暂存的补拉结果", () => {
    const pending = apply(initialRoomChatState, {
      kind: "restore_suggestion",
      suggestion,
    });
    const dismissed = apply(pending, { kind: "dismiss_suggestion" });
    expect(dismissed.suggestion).toBeNull();
    expect(dismissed.pendingSuggestion).toBeNull();
  });
});

function activity(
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

describe("roomChatReducer / 运行活动", () => {
  it("同一运行按 seq 去重升序，超过 300 条保留最新", () => {
    let state = apply(
      initialRoomChatState,
      activityAction({
        type: "run_activity",
        roomId: ROOM,
        activity: activity(41, 2),
      }),
    );
    state = apply(
      state,
      activityAction({
        type: "run_activity",
        roomId: ROOM,
        activity: activity(41, 1),
      }),
    );
    state = apply(
      state,
      activityAction({
        type: "run_activity",
        roomId: ROOM,
        activity: activity(41, 2, "覆盖后的标题"),
      }),
    );

    expect(state.activitiesByRun[41]?.map((item) => item.seq)).toEqual([1, 2]);
    expect(state.activitiesByRun[41]?.[1]?.title).toBe("覆盖后的标题");

    for (let seq = 3; seq <= 301; seq += 1) {
      state = apply(
        state,
        activityAction({
          type: "run_activity",
          roomId: ROOM,
          activity: activity(41, seq),
        }),
      );
    }

    expect(state.activitiesByRun[41]).toHaveLength(300);
    expect(state.activitiesByRun[41]?.[0]?.seq).toBe(2);
    expect(state.activitiesByRun[41]?.at(-1)?.seq).toBe(301);
  });

  it("run_started 只初始化目标运行，不影响其它运行", () => {
    let state = apply(
      initialRoomChatState,
      activityAction({
        type: "run_activity",
        roomId: ROOM,
        activity: activity(41, 1),
      }),
    );
    state = apply(
      state,
      eventAction({
        type: "run_started",
        roomId: ROOM,
        runId: 42,
        agentId: 7,
        messageId: 2,
        message: message({ id: 2, seq: 2, runId: 42 }),
      }),
    );

    expect(state.activitiesByRun[41]).toHaveLength(1);
    expect(state.activitiesByRun[42]).toEqual([]);
  });

  it("history 合并历史活动与先到实时事件，同 seq 以快照为准且按 seq 升序", () => {
    let state = apply(
      initialRoomChatState,
      activityAction({
        type: "run_activity",
        roomId: ROOM,
        activity: activity(41, 2, "实时覆盖前"),
      }),
    );
    state = apply(
      state,
      activityAction({
        type: "run_activity",
        roomId: ROOM,
        activity: activity(41, 4),
      }),
    );

    const history = apply(state, {
      kind: "history",
      messages: [],
      activities: [activity(41, 1), activity(41, 2, "快照值"), activity(41, 3)],
    });

    expect(history.activitiesByRun[41]?.map((item) => item.seq)).toEqual([
      1, 2, 3, 4,
    ]);
    expect(history.activitiesByRun[41]?.[1]?.title).toBe("快照值");
    expect(history.activitiesByRun[41]?.[3]?.title).toBe("动作 4");

    const withoutSnapshot = apply(history, {
      kind: "history",
      messages: [],
    });
    expect(
      withoutSnapshot.activitiesByRun[41]?.map((item) => item.seq),
    ).toEqual([1, 2, 3, 4]);
  });

  it("replace_history 用新活动快照整体替换，缺省清空旧活动", () => {
    let state = apply(
      initialRoomChatState,
      activityAction({
        type: "run_activity",
        roomId: ROOM,
        activity: activity(41, 1),
      }),
    );
    state = apply(
      state,
      activityAction({
        type: "run_activity",
        roomId: ROOM,
        activity: activity(42, 1),
      }),
    );

    const replaced = apply(state, {
      kind: "replace_history",
      messages: [],
      activities: [activity(41, 5), activity(41, 6)],
    });
    expect(replaced.activitiesByRun).toEqual({
      41: [activity(41, 5), activity(41, 6)],
    });

    const cleared = apply(replaced, {
      kind: "replace_history",
      messages: [],
    });
    expect(cleared.activitiesByRun).toEqual({});
  });

  it("history 的活动快照超过 300 条时保留最新条目", () => {
    const incoming = Array.from({ length: 301 }, (_, index) =>
      activity(41, index + 1),
    );
    const state = apply(initialRoomChatState, {
      kind: "history",
      messages: [],
      activities: incoming,
    });

    expect(state.activitiesByRun[41]).toHaveLength(300);
    expect(state.activitiesByRun[41]?.[0]?.seq).toBe(2);
    expect(state.activitiesByRun[41]?.at(-1)?.seq).toBe(301);
  });

  it("resync 合并历史活动并保留先到实时事件，缺省快照或消息失败不丢现有活动", () => {
    let state = apply(
      initialRoomChatState,
      activityAction({
        type: "run_activity",
        roomId: ROOM,
        activity: activity(41, 2, "实时"),
      }),
    );
    state = apply(
      state,
      activityAction({
        type: "run_activity",
        roomId: ROOM,
        activity: activity(42, 1),
      }),
    );

    const resynced = apply(state, {
      kind: "resync",
      messages: [message({ id: 1, seq: 1, runId: 41, status: "final" })],
      now: 1,
      activities: [activity(41, 1), activity(41, 2, "服务端快照")],
    });
    expect(resynced.activitiesByRun[41]?.map((item) => item.seq)).toEqual([
      1, 2,
    ]);
    expect(resynced.activitiesByRun[41]?.[1]?.title).toBe("服务端快照");
    expect(resynced.activitiesByRun[42]?.map((item) => item.seq)).toEqual([1]);

    const degraded = apply(resynced, {
      kind: "resync",
      messages: [message({ id: 2, seq: 2, runId: 41, status: "final" })],
      now: 2,
    });
    expect(
      degraded.activitiesByRun[41]?.map((item) => item.seq),
    ).toEqual([1, 2]);
    expect(degraded.activitiesByRun[42]?.[0]?.seq).toBe(1);

    const failed = roomChatReducer(resynced, {
      kind: "resync",
      messages: null,
      now: 3,
      activities: [activity(41, 9)],
    });
    expect(failed.state).toBe(resynced);
    expect(failed.effects.map((effect) => effect.kind)).toEqual([
      "refresh",
      "refresh",
      "refresh",
      "resync",
    ]);
  });

  it("未启用活动收集时丢弃 run_activity（房间页默认）", () => {
    const state = apply(
      initialRoomChatState,
      eventAction({
        type: "run_activity",
        roomId: ROOM,
        activity: activity(41, 1),
      }),
    );

    expect(state.activitiesByRun).toEqual({});
  });
});
