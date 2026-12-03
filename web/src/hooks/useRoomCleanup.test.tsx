// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useRoomCleanup } from "./useRoomCleanup";

const mocks = vi.hoisted(() => ({
  cleanup: vi.fn(),
  cleanupPreview: vi.fn(),
}));

vi.mock("../api/client", () => ({
  api: {
    messages: {
      cleanup: mocks.cleanup,
      cleanupPreview: mocks.cleanupPreview,
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

function renderCleanup() {
  const reloadMessages = vi.fn(async () => {});
  const view = renderHook(() =>
    useRoomCleanup({
      roomId: 1,
      reloadMessages,
    }),
  );
  return { ...view, reloadMessages };
}

beforeEach(() => {
  vi.clearAllMocks();
  mocks.cleanupPreview.mockResolvedValue({
    deleting: 2,
    keeping: 1,
    eligible: 3,
    hidden: 4,
  });
  mocks.cleanup.mockResolvedValue({
    deleted: 2,
    hidden: 0,
    artifactsDeleted: 0,
    attachmentsDeleted: 0,
  });
});

afterEach(() => {
  cleanup();
});

describe("useRoomCleanup", () => {
  it("打开与修改保留数时请求服务端预览", async () => {
    const { result } = renderCleanup();
    act(() => {
      result.current.openCleanup();
    });
    await waitFor(() => {
      expect(mocks.cleanupPreview).toHaveBeenCalledWith(1, 0);
      expect(result.current.preview.deleting).toBe(2);
    });
    act(() => {
      result.current.changeKeepRecent("3");
    });
    await waitFor(() => {
      expect(mocks.cleanupPreview).toHaveBeenCalledWith(1, 3);
    });
  });

  it("非法保留数写入错误且不调用 API", async () => {
    const { result } = renderCleanup();
    act(() => {
      result.current.openCleanup();
      result.current.changeKeepRecent("abc");
    });
    await act(async () => {
      await result.current.submitCleanup();
    });
    expect(result.current.cleanupError).toBe("请输入 0 到 5000 之间的整数");
    expect(mocks.cleanup).not.toHaveBeenCalled();
    expect(result.current.cleanupOpen).toBe(true);
  });

  it("提交成功后写结果、关闭并刷新消息", async () => {
    const { result, reloadMessages } = renderCleanup();
    act(() => {
      result.current.openCleanup();
      result.current.changeKeepRecent("3");
    });
    await act(async () => {
      await result.current.submitCleanup();
    });
    expect(mocks.cleanup).toHaveBeenCalledWith(1, 3);
    expect(result.current.cleanupResult).toBe("已清理 2 条聊天记录");
    expect(result.current.cleanupOpen).toBe(false);
    expect(reloadMessages).toHaveBeenCalledTimes(1);
    expect(result.current.cleaning).toBe(false);
  });

  it("提交失败保留对话框并写入错误", async () => {
    mocks.cleanup.mockRejectedValue(new Error("清理失败"));
    const { result } = renderCleanup();
    act(() => {
      result.current.openCleanup();
      result.current.changeKeepRecent("3");
    });
    await act(async () => {
      await result.current.submitCleanup();
    });
    expect(result.current.cleanupError).toBe("清理失败");
    expect(result.current.cleanupOpen).toBe(true);
    expect(result.current.cleaning).toBe(false);
  });

  it("Escape 关闭对话框", () => {
    const { result } = renderCleanup();
    act(() => {
      result.current.openCleanup();
    });
    act(() => {
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(result.current.cleanupOpen).toBe(false);
  });

  it("清理进行中 closeCleanup 不关闭", async () => {
    let resolveCleanup!: (value: unknown) => void;
    mocks.cleanup.mockReturnValue(
      new Promise((resolve) => {
        resolveCleanup = resolve;
      }),
    );
    const { result } = renderCleanup();
    act(() => {
      result.current.openCleanup();
      result.current.changeKeepRecent("3");
    });
    act(() => {
      void result.current.submitCleanup();
    });
    expect(result.current.cleaning).toBe(true);
    act(() => {
      result.current.closeCleanup();
    });
    expect(result.current.cleanupOpen).toBe(true);
    await act(async () => {
      resolveCleanup({
        deleted: 0,
        hidden: 0,
        artifactsDeleted: 0,
        attachmentsDeleted: 0,
      });
    });
  });

  it("打开时聚焦保留数输入框", () => {
    const { result } = renderCleanup();
    const input = document.createElement("input");
    document.body.append(input);
    act(() => {
      result.current.cleanupInputRef.current = input;
      result.current.openCleanup();
    });
    expect(document.activeElement).toBe(input);
    input.remove();
  });

  it("修改保留数时清除旧错误", () => {
    const { result } = renderCleanup();
    act(() => {
      result.current.openCleanup();
    });
    act(() => {
      result.current.changeKeepRecent("9999");
    });
    expect(result.current.keepRecentInput).toBe("9999");
    expect(result.current.cleanupError).toBeNull();
  });

  it("reset 关闭并清空输入与结果", () => {
    const { result } = renderCleanup();
    act(() => {
      result.current.openCleanup();
      result.current.changeKeepRecent("4");
    });
    act(() => {
      result.current.reset();
    });
    expect(result.current.cleanupOpen).toBe(false);
    expect(result.current.keepRecentInput).toBe("0");
    expect(result.current.cleanupResult).toBeNull();
  });
});
