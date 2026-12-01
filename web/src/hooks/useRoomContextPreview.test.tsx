// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ContextPreview } from "@moon/shared";
import { useRoomContextPreview } from "./useRoomContextPreview";

const mocks = vi.hoisted(() => ({
  contextPreview: vi.fn(),
}));

vi.mock("../api/client", () => ({
  api: {
    rooms: {
      contextPreview: mocks.contextPreview,
    },
  },
}));

const preview: ContextPreview = {
  enabled: true,
  budgetChars: 1000,
  rawChars: 120,
  effectiveChars: 120,
  estimatedTokens: 30,
  includedMessages: 3,
  compressedMessages: 0,
  omittedMessages: 0,
  sessionReused: false,
};

beforeEach(() => {
  vi.clearAllMocks();
});

afterEach(() => {
  cleanup();
});

describe("useRoomContextPreview", () => {
  it("加载成功写入预览并结束 loading", async () => {
    mocks.contextPreview.mockResolvedValue(preview);
    const { result } = renderHook(() =>
      useRoomContextPreview({ roomId: 1, agentId: 2, refreshKey: 0 }),
    );
    await act(async () => {});
    expect(mocks.contextPreview).toHaveBeenCalledWith(1, 2);
    expect(result.current.contextPreview).toEqual(preview);
    expect(result.current.contextLoading).toBe(false);
  });

  it("加载失败静默清空预览", async () => {
    mocks.contextPreview.mockRejectedValue(new Error("boom"));
    const { result } = renderHook(() =>
      useRoomContextPreview({ roomId: 1, agentId: 2, refreshKey: 0 }),
    );
    await act(async () => {});
    expect(result.current.contextPreview).toBeNull();
    expect(result.current.contextLoading).toBe(false);
  });

  it("agent 为 null 时不请求并清空", async () => {
    const { result } = renderHook(() =>
      useRoomContextPreview({ roomId: 1, agentId: null, refreshKey: 0 }),
    );
    await act(async () => {});
    expect(mocks.contextPreview).not.toHaveBeenCalled();
    expect(result.current.contextPreview).toBeNull();
  });

  it("refreshKey 变化时重新拉取", async () => {
    mocks.contextPreview.mockResolvedValue(preview);
    const { rerender } = renderHook(
      (props: Parameters<typeof useRoomContextPreview>[0]) =>
        useRoomContextPreview(props),
      { initialProps: { roomId: 1, agentId: 2, refreshKey: 0 } },
    );
    await act(async () => {});
    expect(mocks.contextPreview).toHaveBeenCalledTimes(1);

    rerender({ roomId: 1, agentId: 2, refreshKey: 1 });
    await act(async () => {});
    expect(mocks.contextPreview).toHaveBeenCalledTimes(2);
  });
});
