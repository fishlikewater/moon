import { describe, expect, it } from "vitest";
import type { Message } from "@moon/shared";
import {
  MESSAGE_RAIL_MAX_ANCHORS,
  MESSAGE_RAIL_SUMMARY_CHARS,
  messageRailAnchors,
} from "./messageRailModel";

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

function userMessage(id: number, content = `用户消息 ${id}`): Message {
  return message({
    id,
    seq: id,
    senderType: "user",
    senderAgentId: null,
    content,
  });
}

function fillers(count: number, startId = 1000): Message[] {
  return Array.from({ length: count }, (_, index) =>
    message({ id: startId + index, seq: startId + index }),
  );
}

describe("messageRailAnchors", () => {
  it("少于 12 条消息不生成锚点", () => {
    const messages = [...fillers(9), userMessage(1), userMessage(2)];
    expect(messageRailAnchors(messages)).toEqual([]);
  });

  it("达到阈值且有两个用户消息时生成锚点", () => {
    const messages = [...fillers(10), userMessage(1), userMessage(2)];
    expect(messageRailAnchors(messages)).toEqual([
      { id: 1, summary: "用户消息 1" },
      { id: 2, summary: "用户消息 2" },
    ]);
  });

  it("跳过软删用户消息，锚点不足两个时不启用", () => {
    const messages = [
      ...fillers(10),
      userMessage(1),
      userMessage(2, "已删除"),
    ];
    messages[11] = { ...messages[11]!, deletedAt: 2 };

    expect(messageRailAnchors(messages)).toEqual([]);
  });

  it("摘要压缩空白、空内容回退并在 40 字符处截断", () => {
    const long = "x".repeat(MESSAGE_RAIL_SUMMARY_CHARS + 5);
    const messages = [
      ...fillers(10),
      userMessage(1, "  第一行\n\n  第二行  "),
      userMessage(2, long),
      userMessage(3, "   "),
    ];

    expect(messageRailAnchors(messages)).toEqual([
      { id: 1, summary: "第一行 第二行" },
      { id: 2, summary: `${"x".repeat(MESSAGE_RAIL_SUMMARY_CHARS)}…` },
      { id: 3, summary: "（空消息）" },
    ]);
  });

  it("锚点超过上限时保留最近 100 个", () => {
    const messages = Array.from(
      { length: MESSAGE_RAIL_MAX_ANCHORS + 1 },
      (_, index) => userMessage(index + 1),
    );

    const anchors = messageRailAnchors(messages);

    expect(anchors).toHaveLength(MESSAGE_RAIL_MAX_ANCHORS);
    expect(anchors[0]?.id).toBe(2);
    expect(anchors.at(-1)?.id).toBe(MESSAGE_RAIL_MAX_ANCHORS + 1);
  });

  it("智能体与系统消息不进入锚点", () => {
    const messages = [
      ...fillers(10),
      userMessage(1),
      userMessage(2),
      message({ id: 20, senderType: "system", senderAgentId: null }),
      message({ id: 21, status: "final" }),
    ];

    expect(messageRailAnchors(messages)).toEqual([
      { id: 1, summary: "用户消息 1" },
      { id: 2, summary: "用户消息 2" },
    ]);
  });
});
