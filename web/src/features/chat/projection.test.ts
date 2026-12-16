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

  it("活动按发生时间与消息交错分段，不再集中锚定到首个回复之前", () => {
    const activitiesByRun = {
      1: [
        activity(1, 2, DAY_ONE + 120_000),
        activity(1, 1, DAY_ONE + 30_000),
      ],
    };
    const rows = projectChatTimeline({
      messages: [
        message(1, 1, DAY_ONE, {
          senderType: "user",
          senderAgentId: null,
          runId: null,
        }),
        message(2, 2, DAY_ONE + MINUTE, { runId: 1, kind: "progress" }),
        message(3, 3, DAY_ONE + 3 * MINUTE, { runId: 1, kind: "reply" }),
      ],
      activitiesByRun,
    });

    expect(rows.map((row) => row.key)).toEqual([
      "day:2026-12-01",
      "msg:1",
      "run:1:1",
      "msg:2",
      "run:1:2",
      "msg:3",
    ]);
    const first = rows.find((row) => row.key === "run:1:1");
    expect(first?.kind).toBe("activities");
    if (first?.kind === "activities") {
      expect(first.runId).toBe(1);
      expect(first.activities.map((item) => item.seq)).toEqual([1]);
    }
    // 输入数组保持原顺序，投影内部只生成排序副本。
    expect(activitiesByRun[1].map((item) => item.seq)).toEqual([2, 1]);
  });

  it("活动与消息同毫秒时消息在前", () => {
    const rows = projectChatTimeline({
      messages: [
        message(1, 1, DAY_ONE, {
          senderType: "user",
          senderAgentId: null,
          runId: null,
        }),
        message(2, 2, DAY_ONE + MINUTE, { runId: 5 }),
      ],
      activitiesByRun: {
        5: [activity(5, 1, DAY_ONE + MINUTE)],
      },
    });

    expect(rows.map((row) => row.key)).toEqual([
      "day:2026-12-01",
      "msg:1",
      "msg:2",
      "run:5:1",
    ]);
  });

  it("活动早于所有消息时位于行首之前", () => {
    const rows = projectChatTimeline({
      messages: [message(1, 1, DAY_ONE)],
      activitiesByRun: { 3: [activity(3, 1, DAY_ONE - MINUTE)] },
    });

    expect(rows.map((row) => row.key)).toEqual([
      "run:3:1",
      "day:2026-12-01",
      "msg:1",
    ]);
  });

  it("无归属消息的运行按首活动时间锚定到全局消息之后并按时间排序", () => {
    const rows = projectChatTimeline({
      messages: [
        message(1, 1, DAY_ONE),
        message(2, 2, DAY_ONE + 10 * MINUTE),
      ],
      activitiesByRun: {
        2: [activity(2, 1, DAY_ONE + 5 * MINUTE)],
        4: [activity(4, 1, DAY_ONE + 5 * MINUTE)],
        3: [activity(3, 1, DAY_ONE + 15 * MINUTE)],
      },
    });

    expect(rows.map((row) => row.key)).toEqual([
      "day:2026-12-01",
      "msg:1",
      "run:2:1",
      "run:4:1",
      "msg:2",
      "run:3:1",
    ]);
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

  it("隐藏空失败智能体回复，不生成消息行与日期行并保留活动与系统失败提示", () => {
    const rows = projectChatTimeline({
      messages: [
        message(1, 1, DAY_ONE, {
          senderType: "user",
          senderAgentId: null,
          runId: null,
        }),
        message(2, 2, DAY_ONE + MINUTE, {
          status: "failed",
          content: "",
          runId: 5,
        }),
        message(3, 3, DAY_ONE + 2 * MINUTE, {
          senderType: "system",
          senderAgentId: null,
          runId: null,
          content: "智能体「小助手」运行失败：boom",
        }),
      ],
      activitiesByRun: { 5: [activity(5, 1, DAY_ONE + 30_000)] },
    });

    expect(rows.map((row) => row.key)).toEqual([
      "day:2026-12-01",
      "msg:1",
      "run:5:1",
      "msg:3",
    ]);
    expect(
      rows.some(
        (row) => row.kind === "message" && row.message.id === 2,
      ),
    ).toBe(false);
  });

  it("仅含空失败智能体回复时投影为空，不留下孤立日期行", () => {
    const rows = projectChatTimeline({
      messages: [
        message(1, 1, DAY_ONE, {
          status: "failed",
          content: "",
          runId: 9,
        }),
      ],
    });

    expect(rows).toEqual([]);
  });

  it("已有活动时隐藏空 streaming 占位，活动不排在占位消息之后", () => {
    const rows = projectChatTimeline({
      messages: [
        message(1, 1, DAY_ONE, {
          senderType: "user",
          senderAgentId: null,
          runId: null,
        }),
        message(2, 2, DAY_ONE + MINUTE, {
          status: "streaming",
          content: "",
          runId: 7,
        }),
      ],
      activitiesByRun: { 7: [activity(7, 1, DAY_ONE + 2 * MINUTE)] },
    });

    expect(rows.map((row) => row.key)).toEqual([
      "day:2026-12-01",
      "msg:1",
      "run:7:1",
    ]);
    expect(
      rows.some((row) => row.kind === "message" && row.message.id === 2),
    ).toBe(false);
  });

  it("仅剩空 streaming 占位且已有活动时只投影活动行，不生成孤立日期行", () => {
    const rows = projectChatTimeline({
      messages: [
        message(1, 1, DAY_ONE, {
          status: "streaming",
          content: "",
          runId: 7,
        }),
      ],
      activitiesByRun: { 7: [activity(7, 1, DAY_ONE)] },
    });

    expect(rows.map((row) => row.key)).toEqual(["run:7:1"]);
  });

  it("无活动、已有正文或非 streaming 时不隐藏 streaming 消息", () => {
    const placeholder = message(2, 2, DAY_ONE + MINUTE, {
      status: "streaming",
      content: "",
      runId: 7,
    });
    const withContent = message(3, 3, DAY_ONE + 2 * MINUTE, {
      status: "streaming",
      content: "正在输出",
      runId: 7,
    });
    const withoutActivities = projectChatTimeline({
      messages: [placeholder],
      activitiesByRun: { 7: [] },
    });
    expect(withoutActivities.map((row) => row.key)).toEqual([
      "day:2026-12-01",
      "msg:2",
    ]);

    const withActivities = projectChatTimeline({
      messages: [placeholder, withContent],
      activitiesByRun: { 7: [activity(7, 1, DAY_ONE + 3 * MINUTE)] },
    });
    expect(withActivities.map((row) => row.key)).toEqual([
      "day:2026-12-01",
      "msg:3",
      "run:7:1",
    ]);
  });

  it("空 streaming 占位通过 runIdByMessageId 归属到有活动的运行时同样隐藏", () => {
    const rows = projectChatTimeline({
      messages: [
        message(2, 2, DAY_ONE, {
          status: "streaming",
          content: "",
          runId: null,
        }),
      ],
      runIdByMessageId: { 2: 7 },
      activitiesByRun: { 7: [activity(7, 1, DAY_ONE)] },
    });

    expect(rows.map((row) => row.key)).toEqual(["run:7:1"]);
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
