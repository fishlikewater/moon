import type { Message } from "@moon/shared";
import { describe, expect, it } from "vitest";
import {
  buildThreadReplyCounts,
  mainlineMessages,
  threadMessages,
  threadRootIdOf,
} from "./threadView";

function message(overrides: Partial<Message> = {}): Message {
  return {
    id: 1,
    roomId: 1,
    seq: 1,
    senderType: "user",
    senderAgentId: null,
    status: "final",
    kind: "reply",
    runId: null,
    content: "消息",
    taskId: null,
    createdAt: 1,
    ...overrides,
  };
}

describe("threadView", () => {
  it("主线只保留无 threadRootId 的消息", () => {
    const messages = [
      message({ id: 1, seq: 1 }),
      message({ id: 2, seq: 2, threadRootId: 1 }),
      message({ id: 3, seq: 3 }),
    ];
    expect(mainlineMessages(messages).map((item) => item.id)).toEqual([1, 3]);
  });

  it("线程回复按 seq、id 排序", () => {
    const messages = [
      message({ id: 4, seq: 3, threadRootId: 1 }),
      message({ id: 2, seq: 2, threadRootId: 1 }),
      message({ id: 3, seq: 3, threadRootId: 1 }),
      message({ id: 5, seq: 4, threadRootId: 2 }),
    ];
    expect(threadMessages(messages, 1).map((item) => item.id)).toEqual([
      2, 3, 4,
    ]);
  });

  it("回复数取服务端计数与本地已加载回复数的较大值", () => {
    const root = message({ id: 1, threadReplyCount: 5 });
    const replies = [
      message({ id: 2, seq: 2, threadRootId: 1 }),
      message({ id: 3, seq: 3, threadRootId: 1 }),
    ];
    expect(buildThreadReplyCounts([root, ...replies]).get(1)).toBe(5);
    const fresh = message({ id: 1, threadReplyCount: 0 });
    expect(buildThreadReplyCounts([fresh, ...replies]).get(1)).toBe(2);
  });

  it("根消息自身与线程回复解析到同一根 id", () => {
    expect(threadRootIdOf(message({ id: 7 }))).toBe(7);
    expect(threadRootIdOf(message({ id: 8, threadRootId: 7 }))).toBe(7);
  });
});
