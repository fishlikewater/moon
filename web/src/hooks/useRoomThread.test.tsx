// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Message } from "@moon/shared";
import { useRoomThread } from "./useRoomThread";

const mocks = vi.hoisted(() => ({
  thread: vi.fn(),
  send: vi.fn(),
}));

vi.mock("../api/client", () => ({
  api: {
    messages: {
      thread: mocks.thread,
      send: mocks.send,
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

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

const ROOT = message({ id: 1, content: "根消息", threadReplyCount: 1 });
const REPLY = message({ id: 2, seq: 2, threadRootId: 1, content: "回复" });

function renderThread({
  messages = [REPLY],
  roomId = 1 as number | null,
  onError,
}: {
  messages?: Message[];
  roomId?: number | null;
  onError?: (message: string) => void;
} = {}) {
  const mergeMessage = vi.fn();
  const view = renderHook(
    (props: { refreshKey: number }) =>
      useRoomThread({
        roomId,
        messages,
        mergeMessage,
        refreshKey: props.refreshKey,
        onError,
      }),
    { initialProps: { refreshKey: 0 } },
  );
  return { ...view, mergeMessage };
}

beforeEach(() => {
  vi.clearAllMocks();
  mocks.thread.mockResolvedValue({ root: ROOT, replies: [REPLY] });
  mocks.send.mockResolvedValue({
    userMessage: message({ id: 3, seq: 3, threadRootId: 1, content: "新回复" }),
  });
});

afterEach(() => {
  cleanup();
});

describe("useRoomThread", () => {
  it("打开话题按根加载并合并根与回复", async () => {
    const { result, mergeMessage } = renderThread();
    act(() => {
      result.current.open(1);
    });
    expect(result.current.loading).toBe(true);
    await waitFor(() => {
      expect(result.current.loading).toBe(false);
      expect(result.current.root?.id).toBe(1);
      expect(result.current.replies.map((item) => item.id)).toEqual([2]);
    });
    expect(mocks.thread).toHaveBeenCalledWith(1, 1);
    expect(mergeMessage).toHaveBeenCalledWith(ROOT);
    expect(mergeMessage).toHaveBeenCalledWith(REPLY);
  });

  it("主线消息自带根时无需回退到请求结果", async () => {
    const { result, mergeMessage } = renderThread({
      messages: [ROOT, REPLY],
    });
    act(() => {
      result.current.open(1);
    });
    await waitFor(() => {
      expect(result.current.root).toBe(ROOT);
      expect(result.current.replies).toHaveLength(1);
    });
    expect(mergeMessage).toHaveBeenCalledWith(ROOT);
  });

  it("refreshKey 变化时重拉当前话题", async () => {
    const { result, rerender } = renderThread();
    act(() => {
      result.current.open(1);
    });
    await waitFor(() => {
      expect(mocks.thread).toHaveBeenCalledTimes(1);
    });
    rerender({ refreshKey: 1 });
    await waitFor(() => {
      expect(mocks.thread).toHaveBeenCalledTimes(2);
    });
  });

  it("发送时带上根 id、合并用户消息并清空草稿", async () => {
    const { result, mergeMessage } = renderThread();
    act(() => {
      result.current.open(1);
    });
    await waitFor(() => {
      expect(result.current.root).not.toBeNull();
    });
    act(() => {
      result.current.setDraft("  @小助手 继续  ");
    });
    let sent = false;
    await act(async () => {
      sent = await result.current.send();
    });
    expect(sent).toBe(true);
    expect(mocks.send).toHaveBeenCalledWith(
      1,
      "@小助手 继续",
      [],
      null,
      null,
      1,
    );
    expect(mergeMessage).toHaveBeenCalledWith(
      expect.objectContaining({ id: 3, threadRootId: 1 }),
    );
    expect(result.current.draft).toBe("");
    expect(result.current.sending).toBe(false);
  });

  it("空草稿或未打开话题时不发送", async () => {
    const { result } = renderThread();
    await act(async () => {
      expect(await result.current.send()).toBe(false);
    });
    act(() => {
      result.current.open(1);
    });
    await act(async () => {
      expect(await result.current.send()).toBe(false);
    });
    expect(mocks.send).not.toHaveBeenCalled();
  });

  it("加载失败写入错误且不合并消息", async () => {
    mocks.thread.mockRejectedValue(new Error("话题不存在"));
    const { result, mergeMessage } = renderThread();
    act(() => {
      result.current.open(1);
    });
    await waitFor(() => {
      expect(result.current.error).toBe("话题不存在");
      expect(result.current.loading).toBe(false);
    });
    expect(mergeMessage).not.toHaveBeenCalled();
  });

  it("发送失败保留草稿并上报错误", async () => {
    mocks.send.mockRejectedValue(new Error("发送失败"));
    const onError = vi.fn();
    const { result } = renderThread({ onError });
    act(() => {
      result.current.open(1);
    });
    await waitFor(() => {
      expect(result.current.root).not.toBeNull();
    });
    act(() => {
      result.current.setDraft("继续");
    });
    await act(async () => {
      expect(await result.current.send()).toBe(false);
    });
    expect(result.current.error).toBe("发送失败");
    expect(result.current.draft).toBe("继续");
    expect(result.current.sending).toBe(false);
    expect(onError).toHaveBeenCalledWith("发送失败");
  });

  it("close 清空话题、草稿与错误", async () => {
    mocks.send.mockRejectedValue(new Error("发送失败"));
    const { result } = renderThread();
    act(() => {
      result.current.open(1);
    });
    await waitFor(() => {
      expect(result.current.root).not.toBeNull();
    });
    act(() => {
      result.current.setDraft("草稿");
    });
    act(() => {
      result.current.close();
    });
    expect(result.current.rootId).toBeNull();
    expect(result.current.root).toBeNull();
    expect(result.current.draft).toBe("");
    expect(result.current.error).toBeNull();
  });
});
