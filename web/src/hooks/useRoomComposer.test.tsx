// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Message } from "@moon/shared";
import { useRoomComposer } from "./useRoomComposer";

const mocks = vi.hoisted(() => ({
  patchQueueJob: vi.fn(async () => ({})),
  uploadAndSendMessage: vi.fn(),
}));

vi.mock("../api/client", () => ({
  api: {
    rooms: { patchQueueJob: mocks.patchQueueJob },
    attachments: { upload: vi.fn(), remove: vi.fn() },
    messages: { send: vi.fn() },
  },
  errorMessage: (cause: unknown) => String(cause),
}));

vi.mock("../api/sendMessage", () => ({
  SendKeyTracker: class {
    keyFor() {
      return "idempotency-key";
    }
    clear() {}
  },
  sendSignature: () => "signature",
  uploadAndSendMessage: mocks.uploadAndSendMessage,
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
    content: "历史消息",
    taskId: null,
    createdAt: 1,
    ...overrides,
  };
}

function file(name: string, type = "text/plain", size = 1024): File {
  const result = new File(["x"], name, { type, lastModified: 1 });
  Object.defineProperty(result, "size", { value: size });
  return result;
}

function baseOptions(
  overrides: Partial<Parameters<typeof useRoomComposer>[0]> = {},
) {
  return {
    roomId: 1,
    members: [
      { id: 2, name: "成员2", builtinRole: null },
      { id: 3, name: "主持人", builtinRole: "moderator" as const },
    ],
    discussionRunning: false,
    editingQueueJobId: null as number | null,
    setEditingQueueJobId: vi.fn(),
    queueEditSaving: false,
    setQueueEditSaving: vi.fn(),
    attachmentLimits: { maxFileBytes: 10_000, maxFiles: 2 },
    dismissSuggestion: vi.fn(),
    messages: [] as Message[],
    mergeMessage: vi.fn(),
    reloadMessages: vi.fn(async () => {}),
    refreshQueue: vi.fn(),
    onNotice: vi.fn(),
    resetToken: 0,
    ...overrides,
  } satisfies Parameters<typeof useRoomComposer>[0];
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("useRoomComposer", () => {
  it("输入 @ 时给出成员补全并在选择后插入草稿", () => {
    const { result } = renderHook(() => useRoomComposer(baseOptions()));
    act(() => {
      result.current.handleComposerChange({
        target: { value: "@成", selectionStart: 2 },
      } as never);
    });
    expect(result.current.completionOpen).toBe(true);
    expect(result.current.completionKind).toBe("mention");
    expect(result.current.completionOptions.map((option) => option.label)).toEqual([
      "@成员2",
    ]);
    act(() => {
      result.current.applyCompletion(result.current.completionOptions[0]!);
    });
    expect(result.current.draft).toBe("@成员2 ");
  });

  it("输入 @ 时先给出 @所有人 与 @所有伙伴 再列成员", () => {
    const { result } = renderHook(() => useRoomComposer(baseOptions()));
    act(() => {
      result.current.handleComposerChange({
        target: { value: "@", selectionStart: 1 },
      } as never);
    });
    expect(
      result.current.completionOptions.map((option) => option.label),
    ).toEqual(["@所有人", "@所有伙伴", "@成员2", "@主持人"]);

    act(() => {
      result.current.applyCompletion(result.current.completionOptions[0]!);
    });
    expect(result.current.draft).toBe("@所有人 ");
  });

  it("特殊提及候选按 query 过滤并说明成员范围", () => {
    const { result } = renderHook(() => useRoomComposer(baseOptions()));
    act(() => {
      result.current.handleComposerChange({
        target: { value: "@所有伙", selectionStart: 4 },
      } as never);
    });
    expect(
      result.current.completionOptions.map((option) => option.label),
    ).toEqual(["@所有伙伴"]);
    expect(result.current.completionOptions[0]!.description).toBe(
      "房间内全部普通成员（不含主持人）",
    );
  });

  it("暂停成员在 @ 候选中置灰且不可应用", () => {
    const { result } = renderHook(() =>
      useRoomComposer(
        baseOptions({
          members: [
            { id: 2, name: "成员2", builtinRole: null },
            { id: 4, name: "休息成员", builtinRole: null, status: "paused" },
          ],
        }),
      ),
    );
    act(() => {
      result.current.handleComposerChange({
        target: { value: "@休", selectionStart: 2 },
      } as never);
    });

    const option = result.current.completionOptions[0]!;
    expect(option.disabled).toBe(true);
    expect(option.description).toBe("已暂停，恢复后可 @");

    act(() => {
      result.current.applyCompletion(option);
    });
    expect(result.current.draft).toBe("@休");
  });

  it("附件超过上限时保留可接受文件并给出错误", () => {
    vi.stubGlobal("URL", {
      ...URL,
      createObjectURL: vi.fn(() => "blob:preview"),
      revokeObjectURL: vi.fn(),
    });
    const { result } = renderHook(() =>
      useRoomComposer(baseOptions({ attachmentLimits: { maxFileBytes: 10_000, maxFiles: 1 } })),
    );
    act(() => {
      result.current.addAttachments([file("a.txt"), file("b.txt")]);
    });
    expect(result.current.pendingAttachments).toHaveLength(1);
    expect(result.current.composerError).toContain("最多");
  });

  it("移除图片附件时释放预览 URL", () => {
    const revoke = vi.fn();
    vi.stubGlobal("URL", {
      ...URL,
      createObjectURL: vi.fn(() => "blob:preview"),
      revokeObjectURL: revoke,
    });
    const { result } = renderHook(() => useRoomComposer(baseOptions()));
    act(() => {
      result.current.addAttachments([file("a.png", "image/png")]);
    });
    expect(result.current.pendingAttachments).toHaveLength(1);
    act(() => {
      result.current.removePendingAttachment(result.current.pendingAttachments[0]!.key);
    });
    expect(result.current.pendingAttachments).toHaveLength(0);
    expect(revoke).toHaveBeenCalledWith("blob:preview");
  });

  it("空输入按 ArrowUp 从历史回填最近提示", () => {
    const messages = [
      message({ id: 1, seq: 1, content: "早先的提示" }),
      message({ id: 2, seq: 2, content: "最近的提示" }),
    ];
    const { result } = renderHook(() => useRoomComposer(baseOptions({ messages })));
    const event = {
      key: "ArrowUp",
      shiftKey: false,
      nativeEvent: { isComposing: false },
      preventDefault: vi.fn(),
      currentTarget: { form: null },
    };
    act(() => {
      result.current.handleComposerKeyDown(event as never);
    });
    expect(result.current.draft).toBe("最近的提示");
  });

  it("编辑排队消息时保存并清空编辑态", async () => {
    const options = baseOptions({
      editingQueueJobId: 3,
      queueEditSaving: false,
    });
    const { result } = renderHook(() => useRoomComposer(options));
    act(() => {
      result.current.handleComposerChange({
        target: { value: "改后的内容", selectionStart: 5 },
      } as never);
    });
    await act(async () => {
      await result.current.send({
        preventDefault: vi.fn(),
      } as never);
    });
    expect(mocks.patchQueueJob).toHaveBeenCalledWith(1, 3, "改后的内容");
    expect(options.setEditingQueueJobId).toHaveBeenCalledWith(null);
    expect(options.refreshQueue).toHaveBeenCalled();
    expect(options.reloadMessages).toHaveBeenCalled();
  });

  it("房间重载 token 变化时清空回复目标", () => {
    const options = baseOptions();
    const { result, rerender } = renderHook(
      (props: Parameters<typeof useRoomComposer>[0]) => useRoomComposer(props),
      { initialProps: options },
    );
    act(() => {
      result.current.startReply(message({ id: 5 }));
    });
    expect(result.current.replyTo?.id).toBe(5);
    rerender({ ...options, resetToken: 1 });
    expect(result.current.replyTo).toBeNull();
  });

  it("普通发送上传文件并合并用户消息", async () => {
    const userMessage = message({ id: 99, senderType: "user", content: "hi" });
    mocks.uploadAndSendMessage.mockResolvedValue(userMessage);
    const options = baseOptions();
    const { result } = renderHook(() => useRoomComposer(options));
    act(() => {
      result.current.handleComposerChange({
        target: { value: "hi", selectionStart: 2 },
      } as never);
    });
    await act(async () => {
      await result.current.send({
        preventDefault: vi.fn(),
      } as never);
    });
    expect(mocks.uploadAndSendMessage).toHaveBeenCalledWith(
      expect.objectContaining({ send: expect.any(Function) }),
      1,
      "hi",
      [],
      { replyToId: null, idempotencyKey: "idempotency-key" },
    );
    expect(options.mergeMessage).toHaveBeenCalledWith(userMessage);
    expect(options.refreshQueue).toHaveBeenCalled();
    expect(result.current.draft).toBe("");
  });
});
