// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Message } from "@moon/shared";
import { useRoomMessageInteractions } from "./useRoomMessageInteractions";

const mocks = vi.hoisted(() => ({
  createDirectChat: vi.fn(),
  toggleReaction: vi.fn(),
}));

vi.mock("../api/client", () => ({
  api: {
    agents: {
      directChat: { create: mocks.createDirectChat },
    },
    messages: {
      toggleReaction: mocks.toggleReaction,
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
    senderType: "agent",
    senderAgentId: 2,
    status: "final",
    kind: "reply",
    runId: null,
    content: "回复内容",
    taskId: null,
    createdAt: 1,
    ...overrides,
  };
}

function renderInteractions(overrides: Record<string, unknown> = {}) {
  const messagesRef = { current: [message()] };
  const setMessages = vi.fn();
  const navigate = vi.fn();
  const view = renderHook(() =>
    useRoomMessageInteractions({
      roomId: 1,
      messagesRef,
      setMessages,
      navigate: navigate as never,
      ...overrides,
    }),
  );
  return { ...view, messagesRef, setMessages, navigate };
}

beforeEach(() => {
  vi.clearAllMocks();
  const writeText = vi.fn(async () => {});
  vi.stubGlobal("navigator", { ...globalThis.navigator, clipboard: { writeText } });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("useRoomMessageInteractions", () => {
  it("复制成功标记消息，1.5 秒后清空", async () => {
    vi.useFakeTimers();
    const { result } = renderInteractions();
    await act(async () => {
      await result.current.copyMessage(message({ id: 3 }));
    });
    expect(result.current.copiedMessageId).toBe(3);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(1500);
    });
    expect(result.current.copiedMessageId).toBeNull();
  });

  it("复制链接失败时写入提示", async () => {
    (
      globalThis.navigator.clipboard.writeText as unknown as ReturnType<
        typeof vi.fn
      >
    ).mockRejectedValue(new Error("denied"));
    const { result } = renderInteractions();
    await act(async () => {
      await result.current.copyMessageLink(message({ id: 3 }));
    });
    expect(result.current.messageNotice).toBe("复制链接失败，请检查剪贴板权限");
    expect(result.current.copiedLinkMessageId).toBeNull();
  });

  it("表情切换失败回滚到旧反应", async () => {
    mocks.toggleReaction.mockRejectedValue(new Error("失败"));
    const { result, setMessages } = renderInteractions();
    await act(async () => {
      await result.current.toggleReaction(1, "👍");
    });
    expect(mocks.toggleReaction).toHaveBeenCalledWith(1, 1, "👍");
    expect(setMessages).toHaveBeenCalledTimes(2);
    const rollback = setMessages.mock.calls[1][0];
    expect(
      rollback([message({ reactions: [{ emoji: "👍", count: 1, reactedByMe: true }] })]),
    ).toEqual([message({ reactions: [] })]);
    expect(result.current.messageNotice).toBe("失败");
    expect(result.current.reactionBusyId).toBeNull();
  });

  it("跳转找不到消息时写入提示", () => {
    const { result } = renderInteractions();
    act(() => {
      result.current.jumpToMessage(99);
    });
    expect(result.current.messageNotice).toBe("原消息不在当前筛选结果中");
    expect(result.current.flashMessageId).toBeNull();
  });

  it("边聊创建直聊并带上引用原文跳转", async () => {
    mocks.createDirectChat.mockResolvedValue({ id: 7 });
    const { result, navigate } = renderInteractions();
    await act(async () => {
      await result.current.startSideChat(message({ id: 4, content: "引用" }));
    });
    expect(mocks.createDirectChat).toHaveBeenCalledWith(2);
    expect(navigate).toHaveBeenCalledWith("/chat/room/7", {
      state: {
        sideChat: { roomId: 7, messageId: 4, excerpt: "引用" },
      },
    });
  });

  it("边聊失败时写入提示", async () => {
    mocks.createDirectChat.mockRejectedValue(new Error("创建失败"));
    const { result, navigate } = renderInteractions();
    await act(async () => {
      await result.current.startSideChat(message());
    });
    expect(navigate).not.toHaveBeenCalled();
    expect(result.current.messageNotice).toBe("创建失败");
  });
});
