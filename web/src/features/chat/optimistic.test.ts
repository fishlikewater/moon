import { describe, expect, it } from "vitest";
import type { Message } from "@moon/shared";
import {
  appendOptimistic,
  markOptimisticFailed,
  optimisticBaseline,
  reconcileOptimistic,
  removeOptimistic,
  visibleOptimisticMessages,
  type PendingSend,
} from "./optimistic";

function message(overrides: Partial<Message> = {}): Message {
  return {
    id: -1,
    roomId: 20,
    seq: 3,
    senderType: "user",
    senderAgentId: null,
    status: "streaming",
    kind: "reply",
    runId: null,
    content: "乐观消息",
    taskId: null,
    createdAt: 10,
    ...overrides,
  };
}

function pending(overrides: Partial<PendingSend> = {}): PendingSend {
  return {
    message: message(),
    signature: "sig-a",
    baselineId: 10,
    rawContent: "乐观消息",
    attachmentCount: 0,
    ...overrides,
  };
}

describe("optimistic", () => {
  it("同一签名的失败行在重试时被替换，其他失败行保留", () => {
    const first = pending({ message: message({ id: -1, status: "failed" }) });
    const other = pending({
      message: message({ id: -2, status: "failed" }),
      signature: "sig-b",
      rawContent: "另一条",
    });
    const retry = pending({ message: message({ id: -3 }) });

    const next = appendOptimistic([first, other], retry);

    expect(next.map((item) => item.message.id)).toEqual([-2, -3]);
    expect(next[1]?.message.status).toBe("streaming");
  });

  it("失败标记与成功移除只作用于目标本地行", () => {
    const one = pending({ message: message({ id: -1 }) });
    const two = pending({ message: message({ id: -2 }), signature: "sig-b" });

    const failed = markOptimisticFailed([one, two], -1);
    expect(failed[0]?.message.status).toBe("failed");
    expect(failed[1]?.message.status).toBe("streaming");

    const remaining = removeOptimistic(failed, -1);
    expect(remaining.map((item) => item.message.id)).toEqual([-2]);
  });

  it("服务端回显只认 baseline 之后且正文/附件数量一致的用户消息", () => {
    const current = pending({
      message: message({ id: -1 }),
      baselineId: 10,
      rawContent: "重试内容",
      attachmentCount: 0,
    });
    const olderSameText = message({
      id: 5,
      status: "final",
      content: "重试内容",
      createdAt: 5,
    });
    const newlyPersisted = message({
      id: 11,
      status: "final",
      content: "重试内容",
      createdAt: 11,
    });

    expect(
      reconcileOptimistic([current], [olderSameText]),
    ).toHaveLength(1);
    expect(
      reconcileOptimistic([current], [olderSameText, newlyPersisted]),
    ).toHaveLength(0);

    const withAttachment = pending({
      message: message({ id: -2 }),
      baselineId: 10,
      rawContent: "附件",
      attachmentCount: 1,
    });
    const withoutAttachment = message({
      id: 12,
      status: "final",
      content: "附件",
      createdAt: 12,
    });
    expect(
      reconcileOptimistic([withAttachment], [withoutAttachment]),
    ).toHaveLength(1);
  });

  it("baseline 取持久消息最大 id，时间线只投影消息本体", () => {
    const one = pending({ message: message({ id: -1 }) });
    const two = pending({ message: message({ id: -2 }), signature: "sig-b" });

    expect(
      optimisticBaseline([
        message({ id: 4 }),
        message({ id: 9 }),
        message({ id: -1 }),
      ]),
    ).toBe(9);
    expect(visibleOptimisticMessages([one, two]).map((item) => item.id)).toEqual(
      [-1, -2],
    );
  });
});
