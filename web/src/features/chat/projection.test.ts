import { describe, expect, it } from "vitest";
import type { Message, RunActivity } from "@moon/shared";
import {
  dayKeyOf,
  formatDayLabel,
  projectChatTimeline,
} from "./projection";

const DAY_ONE = new Date(2026, 11, 1, 9, 0, 0).getTime();
const MINUTE = 60_000;

function message(
  id: number,
  seq: number,
  createdAt: number,
  overrides: Partial<Message> = {},
): Message {
  return {
    id,
    roomId: 20,
    seq,
    senderType: "agent",
    senderAgentId: 2,
    status: "final",
    kind: "reply",
    runId: null,
    content: `消息 ${id}`,
    taskId: null,
    createdAt,
    ...overrides,
  };
}

function activity(
  runId: number,
  seq: number,
  at: number,
): RunActivity {
  return {
    runId,
    seq,
    kind: "tool",
    title: `动作 ${seq}`,
    detail: null,
    at,
  };
}

describe("projectChatTimeline", () => {
  it("按本地日插入日期行，跨日首条不续接", () => {
    const rows = projectChatTimeline({
      messages: [
        message(1, 1, DAY_ONE),
        message(2, 2, DAY_ONE + MINUTE),
        message(3, 3, DAY_ONE + 24 * 60 * MINUTE),
      ],
    });

    expect(rows.map((row) => row.kind)).toEqual([
      "date",
      "message",
      "message",
      "date",
      "message",
    ]);
    const messages = rows.filter((row) => row.kind === "message");
    expect(messages[0]?.isContinuation).toBe(false);
    expect(messages[1]?.isContinuation).toBe(true);
    expect(messages[2]?.isContinuation).toBe(false);
    expect(rows.filter((row) => row.kind === "date")).toHaveLength(2);
  });

  it("复用 groupMessages 的续接规则：同发送者同 kind 才合并", () => {
    const rows = projectChatTimeline({
      messages: [
        message(1, 1, DAY_ONE),
        message(2, 2, DAY_ONE + MINUTE),
        message(3, 3, DAY_ONE + 2 * MINUTE, { kind: "progress" }),
        message(4, 4, DAY_ONE + 3 * MINUTE, { kind: "reply" }),
      ],
    });
    const messages = rows.filter((row) => row.kind === "message");

    expect(messages.map((row) => row.isContinuation)).toEqual([
      false,
      true,
      false,
      false,
    ]);
  });

  it("runId 优先取消息字段，缺失时回退映射；带出耗时", () => {
    const rows = projectChatTimeline({
      messages: [
        message(1, 1, DAY_ONE, { runId: 7 }),
        message(2, 2, DAY_ONE + MINUTE, { runId: null }),
      ],
      runIdByMessageId: { 2: 8 },
      runDurations: { 7: 1_500, 8: 2_500 },
    });
    const messages = rows.filter((row) => row.kind === "message");

    expect(messages[0]).toMatchObject({ runId: 7, durationMs: 1_500 });
    expect(messages[1]).toMatchObject({ runId: 8, durationMs: 2_500 });
  });

  it("活动组锚定到该运行首个最终回复之前，步骤先于回答展示", () => {
    const activitiesByRun = {
      1: [activity(1, 3, DAY_ONE + 30 * MINUTE), activity(1, 1, DAY_ONE + 10 * MINUTE)],
      2: [activity(2, 1, DAY_ONE + 40 * MINUTE)],
      9: [activity(9, 1, DAY_ONE + 50 * MINUTE)],
    };
    const rows = projectChatTimeline({
      messages: [
        message(1, 1, DAY_ONE, { runId: 1 }),
        message(2, 2, DAY_ONE + MINUTE, { runId: 2 }),
        message(3, 3, DAY_ONE + 2 * MINUTE, { runId: 1 }),
      ],
      activitiesByRun,
    });

    expect(rows.map((row) => row.key)).toEqual([
      "day:2026-12-01",
      "run:1",
      "msg:1",
      "run:2",
      "msg:2",
      "msg:3",
      "run:9",
    ]);
    const runOne = rows.find((row) => row.key === "run:1");
    expect(runOne?.kind).toBe("activities");
    if (runOne?.kind === "activities") {
      expect(runOne.activities.map((item) => item.seq)).toEqual([1, 3]);
    }
    // 输入数组保持原顺序，投影内部只生成排序副本。
    expect(activitiesByRun[1].map((item) => item.seq)).toEqual([3, 1]);
  });

  it("没有最终回复时活动组追加到该运行最后一条消息之后", () => {
    const rows = projectChatTimeline({
      messages: [
        message(1, 1, DAY_ONE, { runId: 5, kind: "progress" }),
        message(2, 2, DAY_ONE + MINUTE, { senderType: "user", runId: null }),
      ],
      activitiesByRun: {
        5: [activity(5, 1, DAY_ONE + 30_000)],
      },
    });

    expect(rows.map((row) => row.key)).toEqual([
      "day:2026-12-01",
      "msg:1",
      "run:5",
      "msg:2",
    ]);
  });

  it("无消息的多个活动组按首个活动时间排序", () => {
    const rows = projectChatTimeline({
      messages: [message(1, 1, DAY_ONE, { runId: 1 })],
      activitiesByRun: {
        2: [activity(2, 1, DAY_ONE + 5 * MINUTE)],
        3: [activity(3, 1, DAY_ONE + 10 * MINUTE)],
      },
    });
    const runKeys = rows
      .filter((row) => row.kind === "activities")
      .map((row) => row.key);
    expect(runKeys).toEqual(["run:2", "run:3"]);
  });

  it("2000 条消息保持顺序与唯一 key", () => {
    const messages = Array.from({ length: 2000 }, (_, index) =>
      message(index + 1, index + 1, DAY_ONE + index * 10_000),
    );
    const rows = projectChatTimeline({ messages });

    expect(rows).toHaveLength(2001);
    expect(rows[0]?.kind).toBe("date");
    expect(new Set(rows.map((row) => row.key)).size).toBe(rows.length);
    const messageRows = rows.filter((row) => row.kind === "message");
    expect(messageRows).toHaveLength(2000);
    expect(messageRows[0]?.message.seq).toBe(1);
    expect(messageRows.at(-1)?.message.seq).toBe(2000);
  });

  it("空输入返回空数组；日期文案覆盖今天/昨天/更早", () => {
    expect(projectChatTimeline({ messages: [] })).toEqual([]);

    expect(formatDayLabel(DAY_ONE, DAY_ONE + MINUTE)).toBe("今天");
    expect(formatDayLabel(DAY_ONE - 24 * 60 * MINUTE, DAY_ONE)).toBe("昨天");
    expect(formatDayLabel(DAY_ONE - 10 * 24 * 60 * MINUTE, DAY_ONE)).toBe(
      "2026年11月21日",
    );
    expect(dayKeyOf(DAY_ONE)).toBe("2026-12-01");
  });
});
