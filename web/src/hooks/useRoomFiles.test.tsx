// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RoomFiles } from "@moon/shared";
import { useRoomFiles } from "./useRoomFiles";

const mocks = vi.hoisted(() => ({
  files: vi.fn(),
}));

vi.mock("../api/client", () => ({
  api: {
    rooms: {
      files: mocks.files,
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

function snapshot(overrides: Partial<RoomFiles> = {}): RoomFiles {
  return { roomId: 1, roots: [], ...overrides };
}

beforeEach(() => {
  vi.clearAllMocks();
  mocks.files.mockResolvedValue(snapshot());
});

afterEach(() => {
  cleanup();
});

describe("useRoomFiles", () => {
  it("加载房间文件清单并清空旧错误", async () => {
    const { result } = renderHook(() =>
      useRoomFiles({ roomId: 1, refreshKey: 0 }),
    );
    await act(async () => {});
    expect(mocks.files).toHaveBeenCalledWith(1);
    expect(result.current.files).toEqual(snapshot());
    expect(result.current.filesError).toBeNull();
  });

  it("refreshKey 变化时重新拉取", async () => {
    const { rerender } = renderHook(
      (props: Parameters<typeof useRoomFiles>[0]) => useRoomFiles(props),
      { initialProps: { roomId: 1, refreshKey: 0 } },
    );
    await act(async () => {});
    expect(mocks.files).toHaveBeenCalledTimes(1);

    rerender({ roomId: 1, refreshKey: 1 });
    await act(async () => {});
    expect(mocks.files).toHaveBeenCalledTimes(2);
  });

  it("读取失败写入 filesError", async () => {
    mocks.files.mockRejectedValue(new Error("读取失败"));
    const { result } = renderHook(() =>
      useRoomFiles({ roomId: 1, refreshKey: 0 }),
    );
    await act(async () => {});
    expect(result.current.filesError).toBe("读取失败");
    expect(result.current.files).toBeNull();
  });

  it("侧栏可通过 setFilesError 回写错误", async () => {
    const { result } = renderHook(() =>
      useRoomFiles({ roomId: 1, refreshKey: 0 }),
    );
    await act(async () => {});
    act(() => {
      result.current.setFilesError("上传失败");
    });
    expect(result.current.filesError).toBe("上传失败");
  });

  it("roomId 为 null 时不请求并清空清单", async () => {
    const { result } = renderHook(() =>
      useRoomFiles({ roomId: null, refreshKey: 0 }),
    );
    await act(async () => {});
    expect(mocks.files).not.toHaveBeenCalled();
    expect(result.current.files).toBeNull();
  });
});
