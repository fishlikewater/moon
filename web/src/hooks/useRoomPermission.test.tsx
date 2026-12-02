// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Room } from "@moon/shared";
import { useRoomPermission } from "./useRoomPermission";

const mocks = vi.hoisted(() => ({
  update: vi.fn(),
}));

vi.mock("../api/client", () => ({
  api: {
    rooms: {
      update: mocks.update,
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

function room(overrides: Partial<Room> = {}): Room {
  return {
    id: 1,
    name: "房间",
    roomType: "group",
    workspaceDir: "E:/workspace",
    workspaceDirs: ["E:/workspace"],
    moderatorAgentId: 2,
    memberIds: [2],
    noMentionMode: "mentioned",
    discussionMaxRounds: 5,
    permissionMode: "auto",
    createdAt: 1,
    lastActivityAt: null,
    ...overrides,
  };
}

function renderPermission(current: Room | null = room()) {
  const setRoom = vi.fn();
  const setError = vi.fn();
  const view = renderHook(() =>
    useRoomPermission({ room: current, setRoom, setError }),
  );
  return { ...view, setRoom, setError };
}

beforeEach(() => {
  vi.clearAllMocks();
});

afterEach(() => {
  cleanup();
});

describe("useRoomPermission", () => {
  it("同值不请求", async () => {
    const { result } = renderPermission();
    await act(async () => {
      await result.current.changePermissionMode("auto");
    });
    expect(mocks.update).not.toHaveBeenCalled();
  });

  it("保存成功后回填服务端房间", async () => {
    mocks.update.mockResolvedValue(room({ permissionMode: "full" }));
    const { result, setRoom, setError } = renderPermission();
    await act(async () => {
      await result.current.changePermissionMode("full");
    });
    expect(mocks.update).toHaveBeenCalledWith(1, { permissionMode: "full" });
    expect(setRoom).toHaveBeenCalledWith(room({ permissionMode: "full" }));
    expect(setError).toHaveBeenCalledWith(null);
    expect(result.current.permissionSaving).toBe(false);
  });

  it("保存失败写入错误并结束 busy", async () => {
    mocks.update.mockRejectedValue(new Error("保存失败"));
    const { result, setRoom, setError } = renderPermission();
    await act(async () => {
      await result.current.changePermissionMode("full");
    });
    expect(setRoom).not.toHaveBeenCalled();
    expect(setError).toHaveBeenCalledWith("保存失败");
    expect(result.current.permissionSaving).toBe(false);
  });

  it("房间为 null 时不请求", async () => {
    const { result } = renderPermission(null);
    await act(async () => {
      await result.current.changePermissionMode("full");
    });
    expect(mocks.update).not.toHaveBeenCalled();
  });
});
