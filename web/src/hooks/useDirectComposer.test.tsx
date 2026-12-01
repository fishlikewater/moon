// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import type { FormEvent } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Message } from "@moon/shared";
import { useDirectComposer } from "./useDirectComposer";

const env = vi.hoisted(() => ({
  upload: vi.fn(),
  remove: vi.fn(),
  send: vi.fn(),
  cancel: vi.fn(),
}));

vi.mock("../api/client", () => ({
  api: {
    attachments: { upload: env.upload, remove: env.remove },
    messages: { send: env.send },
    runs: { cancel: env.cancel },
  },
  errorMessage: (error: unknown) =>
    error instanceof Error ? error.message : "未知错误",
}));

const messages: Message[] = [
  {
    id: 1,
    roomId: 20,
    seq: 1,
    senderType: "user",
    senderAgentId: null,
    status: "final",
    kind: "reply",
    runId: null,
    content: "更早的提示",
    taskId: null,
    createdAt: 1,
  },
];

const serverMessage: Message = {
  id: 30,
  roomId: 20,
  seq: 2,
  senderType: "user",
  senderAgentId: null,
  status: "final",
  kind: "reply",
  runId: null,
  content: "你好",
  taskId: null,
  createdAt: 2,
};

function submitEvent(): FormEvent<HTMLFormElement> {
  return { preventDefault() {} } as FormEvent<HTMLFormElement>;
}

function textFile(name: string): File {
  return new File(["x"], name, { type: "text/plain" });
}

const createObjectURL = vi.fn(() => "blob:direct-preview");
const revokeObjectURL = vi.fn();

beforeEach(() => {
  window.localStorage.clear();
  Object.defineProperty(URL, "createObjectURL", {
    configurable: true,
    writable: true,
    value: createObjectURL,
  });
  Object.defineProperty(URL, "revokeObjectURL", {
    configurable: true,
    writable: true,
    value: revokeObjectURL,
  });
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  window.localStorage.clear();
});

describe("useDirectComposer", () => {
  it("发送成功后移除乐观行、合并服务端消息并清空草稿", async () => {
    env.send.mockResolvedValue({
      userMessage: serverMessage,
      idempotentReplay: false,
    });
    const mergeMessage = vi.fn();
    const { result } = renderHook(() =>
      useDirectComposer({
        roomId: 20,
        messages,
        mergeMessage,
        activeRunId: null,
      }),
    );

    act(() => result.current.setDraft("你好"));
    await act(async () => {
      await result.current.send(submitEvent());
    });

    expect(env.send).toHaveBeenCalledWith(20, "你好", [], null, expect.any(String));
    expect(mergeMessage).toHaveBeenCalledWith(serverMessage);
    expect(result.current.displayMessages.map((message) => message.id)).toEqual(
      [1],
    );
    expect(result.current.draft).toBe("");
    expect(result.current.sending).toBe(false);
    expect(result.current.composerError).toBeNull();
  });

  it("发送失败保留失败行、恢复草稿并提示错误", async () => {
    env.send.mockRejectedValue(new Error("网络断了"));
    const mergeMessage = vi.fn();
    const { result } = renderHook(() =>
      useDirectComposer({
        roomId: 20,
        messages,
        mergeMessage,
        activeRunId: null,
      }),
    );

    act(() => result.current.setDraft("你好"));
    await act(async () => {
      await result.current.send(submitEvent());
    });

    expect(mergeMessage).not.toHaveBeenCalled();
    expect(result.current.draft).toBe("你好");
    expect(result.current.composerError).toBe("网络断了");
    expect(result.current.optimisticMessages).toHaveLength(1);
    expect(result.current.optimisticMessages[0]?.message.status).toBe("failed");
    expect(
      result.current.displayMessages.some(
        (message) => message.id < 0 && message.content === "你好",
      ),
    ).toBe(true);
  });

  it("发送中再次提交被忽略", async () => {
    let resolveSend!: (value: unknown) => void;
    env.send.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveSend = resolve;
        }),
    );
    const { result } = renderHook(() =>
      useDirectComposer({
        roomId: 20,
        messages,
        mergeMessage: vi.fn(),
        activeRunId: null,
      }),
    );

    act(() => result.current.setDraft("你好"));
    act(() => {
      void result.current.send(submitEvent());
    });
    expect(result.current.sending).toBe(true);
    act(() => {
      void result.current.send(submitEvent());
    });
    await act(async () => {
      resolveSend({ userMessage: serverMessage, idempotentReplay: false });
    });

    expect(env.send).toHaveBeenCalledTimes(1);
  });

  it("附件超过数量上限时只接收上限内文件并提示", () => {
    const { result } = renderHook(() =>
      useDirectComposer({
        roomId: 20,
        messages,
        mergeMessage: vi.fn(),
        activeRunId: null,
      }),
    );

    act(() =>
      result.current.addAttachments(
        Array.from({ length: 11 }, (_, index) => textFile(`f${index}.txt`)),
      ),
    );

    expect(result.current.pendingAttachments).toHaveLength(10);
    expect(result.current.composerError).toBe("单条消息最多 10 个附件");
  });

  it("空文件被拒绝且不进入待发送列表", () => {
    const { result } = renderHook(() =>
      useDirectComposer({
        roomId: 20,
        messages,
        mergeMessage: vi.fn(),
        activeRunId: null,
      }),
    );

    act(() =>
      result.current.addAttachments([new File([], "空.txt", { type: "text/plain" })]),
    );

    expect(result.current.pendingAttachments).toHaveLength(0);
    expect(result.current.composerError).toBe("「空.txt」是空文件");
  });

  it("移除与卸载待发送图片时释放预览 URL", () => {
    const { result, unmount } = renderHook(() =>
      useDirectComposer({
        roomId: 20,
        messages,
        mergeMessage: vi.fn(),
        activeRunId: null,
      }),
    );
    const image = new File(["x"], "图.png", { type: "image/png" });

    act(() => result.current.addAttachments([image]));
    const key = result.current.pendingAttachments[0]?.key;
    expect(createObjectURL).toHaveBeenCalledTimes(1);

    act(() => {
      if (key !== undefined) {
        result.current.removePendingAttachment(key);
      }
    });
    expect(revokeObjectURL).toHaveBeenCalledWith("blob:direct-preview");

    act(() => result.current.addAttachments([image]));
    unmount();
    expect(revokeObjectURL).toHaveBeenCalledTimes(2);
  });

  it("停止运行取消指定运行，失败时提示原因", async () => {
    env.cancel.mockResolvedValueOnce({ id: 7 });
    const { result } = renderHook(() =>
      useDirectComposer({
        roomId: 20,
        messages,
        mergeMessage: vi.fn(),
        activeRunId: 7,
      }),
    );

    await act(async () => {
      await result.current.stopRun();
    });
    expect(env.cancel).toHaveBeenCalledWith(20, 7);
    expect(result.current.stopping).toBe(false);
    expect(result.current.composerError).toBeNull();

    env.cancel.mockRejectedValueOnce(new Error("取消失败"));
    await act(async () => {
      await result.current.stopRun();
    });
    expect(result.current.composerError).toBe("取消失败");
    expect(result.current.stopping).toBe(false);
  });
});
