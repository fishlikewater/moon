import { describe, expect, it, vi } from "vitest";
import type { Message } from "@moon/shared";
import {
  SendKeyTracker,
  sendSignature,
  uploadAndSendMessage,
} from "./sendMessage";

const MESSAGE: Message = {
  id: 1,
  roomId: 7,
  seq: 1,
  senderType: "user",
  senderAgentId: null,
  status: "final",
  kind: "reply",
  runId: null,
  content: "你好",
  taskId: null,
  createdAt: 1,
};

function file(name: string, size = 10): { name: string; size: number; type: string } {
  return { name, size, type: "text/plain" };
}

describe("uploadAndSendMessage", () => {
  it("先按顺序上传全部附件，再携带回复目标与幂等键发送消息", async () => {
    const upload = vi.fn(async (_roomId: number, item: { name: string }) => ({
      id: item.name === "a.txt" ? 11 : 12,
    }));
    const send = vi.fn(async () => ({ userMessage: MESSAGE }));
    const remove = vi.fn(async () => {});

    const result = await uploadAndSendMessage(
      { upload, send, remove },
      7,
      "你好",
      [file("a.txt"), file("b.txt")],
      { replyToId: 5, idempotencyKey: "key-1" },
    );

    expect(result).toBe(MESSAGE);
    expect(upload.mock.calls.map(([, item]) => item.name)).toEqual([
      "a.txt",
      "b.txt",
    ]);
    expect(send).toHaveBeenCalledWith(7, "你好", [11, 12], 5, "key-1");
    expect(remove).not.toHaveBeenCalled();
  });

  it("发送失败时清理已上传附件并抛原错误", async () => {
    const upload = vi.fn(async () => ({ id: 11 }));
    const failure = new Error("send failed");
    const send = vi.fn(async () => {
      throw failure;
    });
    const remove = vi.fn(async () => {});

    await expect(
      uploadAndSendMessage({ upload, send, remove }, 7, "你好", [
        file("a.txt"),
      ]),
    ).rejects.toBe(failure);

    expect(remove).toHaveBeenCalledTimes(1);
    expect(remove).toHaveBeenCalledWith(11);
  });

  it("上传中途失败时只清理已成功的附件且不发送", async () => {
    const upload = vi.fn(async (_roomId: number, item: { name: string }) => {
      if (item.name === "b.txt") {
        throw new Error("upload failed");
      }
      return { id: 11 };
    });
    const send = vi.fn(async () => ({ userMessage: MESSAGE }));
    const remove = vi.fn(async () => {});

    await expect(
      uploadAndSendMessage({ upload, send, remove }, 7, "你好", [
        file("a.txt"),
        file("b.txt"),
      ]),
    ).rejects.toThrow("upload failed");

    expect(send).not.toHaveBeenCalled();
    expect(remove).toHaveBeenCalledTimes(1);
    expect(remove).toHaveBeenCalledWith(11);
  });

  it("幂等重放时清理本次重传但未绑定的附件", async () => {
    const upload = vi.fn(async () => ({ id: 21 }));
    const send = vi.fn(async () => ({
      userMessage: MESSAGE,
      idempotentReplay: true,
    }));
    const remove = vi.fn(async () => {});

    const result = await uploadAndSendMessage(
      { upload, send, remove },
      7,
      "你好",
      [file("a.txt")],
      { idempotencyKey: "key-1" },
    );

    expect(result).toBe(MESSAGE);
    expect(remove).toHaveBeenCalledTimes(1);
    expect(remove).toHaveBeenCalledWith(21);
  });
});

describe("SendKeyTracker", () => {
  it("同一签名复用同一个键，签名变化或成功后换新键", () => {
    const tracker = new SendKeyTracker();
    let next = 0;
    const generate = () => `key-${++next}`;

    const first = tracker.keyFor("sig-a", generate);
    expect(tracker.keyFor("sig-a", generate)).toBe(first);
    expect(first).toBe("key-1");

    const changed = tracker.keyFor("sig-b", generate);
    expect(changed).toBe("key-2");
    expect(changed).not.toBe(first);

    tracker.clear();
    expect(tracker.keyFor("sig-b", generate)).toBe("key-3");
  });

  it("签名包含内容、附件清单与回复目标，不含附件 id", () => {
    expect(sendSignature("你好", [file("a.txt", 10)], null)).toBe(
      sendSignature("你好", [file("a.txt", 10)], null),
    );
    expect(sendSignature("你好", [file("a.txt", 10)], null)).not.toBe(
      sendSignature("你好", [file("a.txt", 11)], null),
    );
    expect(sendSignature("你好", [file("a.txt", 10)], null)).not.toBe(
      sendSignature("你好", [file("a.txt", 10)], 3),
    );
    expect(sendSignature("你好", [], null)).not.toBe(
      sendSignature("你好", [file("a.txt", 10)], null),
    );
  });
});
