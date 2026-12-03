import type { Message } from "@moon/shared";
import { describe, expect, it } from "vitest";
import { isPureChatMessage, parseKeepRecent } from "./roomCleanup";

function makeMessage(overrides: Partial<Message> = {}): Message {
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
    createdAt: 1_700_000_000_000,
    ...overrides,
  };
}

describe("isPureChatMessage", () => {
  it("只把无任务、无讨论、无委派、无线程关联的消息视为纯聊天", () => {
    expect(isPureChatMessage(makeMessage())).toBe(true);
    expect(isPureChatMessage(makeMessage({ taskId: 3 }))).toBe(false);
    expect(isPureChatMessage(makeMessage({ threadRootId: 2 }))).toBe(false);
    expect(isPureChatMessage(makeMessage({ threadReplyCount: 2 }))).toBe(false);
    expect(
      isPureChatMessage(
        makeMessage({
          discussion: {
            discussionId: 1,
            round: 1,
            stance: null,
            replyToMessageId: null,
            stopVote: null,
            stopReason: null,
          },
        }),
      ),
    ).toBe(false);
    expect(
      isPureChatMessage(
        makeMessage({
          collaboration: { batchId: 1, round: 1, role: "assignment" },
        }),
      ),
    ).toBe(false);
  });
});

describe("parseKeepRecent", () => {
  it("空串按 0 处理", () => {
    expect(parseKeepRecent("")).toBe(0);
    expect(parseKeepRecent("  ")).toBe(0);
  });

  it("接受 0 到 5000 的整数", () => {
    expect(parseKeepRecent("0")).toBe(0);
    expect(parseKeepRecent("12")).toBe(12);
    expect(parseKeepRecent("5000")).toBe(5000);
  });

  it("拒绝负数、小数、非数字与越界值", () => {
    expect(parseKeepRecent("-1")).toBeNull();
    expect(parseKeepRecent("1.5")).toBeNull();
    expect(parseKeepRecent("abc")).toBeNull();
    expect(parseKeepRecent("5001")).toBeNull();
  });
});
