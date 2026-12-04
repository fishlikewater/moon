// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent, Room } from "@moon/shared";
import { DEFAULT_ATTACHMENT_LIMITS } from "../components/attachmentView";
import { useRoomLoader } from "./useRoomLoader";

const mocks = vi.hoisted(() => ({
  rooms: vi.fn(),
  agents: vi.fn(),
  discussions: vi.fn(),
  collaborations: vi.fn(),
  settings: vi.fn(),
}));

vi.mock("../api/client", () => ({
  api: {
    rooms: { list: mocks.rooms },
    agents: { list: mocks.agents },
    discussions: { latest: mocks.discussions },
    collaborations: { latest: mocks.collaborations },
    settings: { get: mocks.settings },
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

function agent(overrides: Partial<Agent> = {}): Agent {
  return {
    id: 2,
    name: "成员2",
    persona: "",
    harness: "zcode",
    modelConfig: null,
    builtinRole: null,
    customHarnessId: null,
    workspaceDir: null,
    createdAt: 1,
    ...overrides,
  };
}

beforeEach(() => {
  vi.clearAllMocks();
  mocks.rooms.mockResolvedValue([room()]);
  mocks.agents.mockResolvedValue([agent()]);
  mocks.discussions.mockResolvedValue(null);
  mocks.collaborations.mockResolvedValue(null);
  mocks.settings.mockResolvedValue({
    settings: { attachmentMaxFileBytes: 1024, attachmentMaxFilesPerMessage: 3 },
  });
});

afterEach(() => {
  cleanup();
});

describe("useRoomLoader", () => {
  it("加载房间、成员、附件限制与讨论/委派快照", async () => {
    const setError = vi.fn();
    const { result } = renderHook(() => useRoomLoader({ roomId: 1, setError }));
    await act(async () => {});
    expect(result.current.room?.id).toBe(1);
    expect(result.current.agents).toHaveLength(1);
    expect(result.current.attachmentLimits).toEqual({
      maxFileBytes: 1024,
      maxFiles: 3,
    });
    expect(result.current.snapshots).toEqual({
      discussion: null,
      collaboration: null,
    });
    expect(result.current.loading).toBe(false);
    expect(mocks.rooms).toHaveBeenCalledWith(undefined, "all");
  });

  it("归档房间仍可加载详情", async () => {
    mocks.rooms.mockResolvedValue([room({ archivedAt: 50 })]);
    const setError = vi.fn();
    const { result } = renderHook(() => useRoomLoader({ roomId: 1, setError }));
    await act(async () => {});
    expect(result.current.room?.id).toBe(1);
    expect(result.current.room?.archivedAt).toBe(50);
    expect(setError).toHaveBeenLastCalledWith(null);
  });

  it("房间不存在时 room 为 null", async () => {
    mocks.rooms.mockResolvedValue([room({ id: 2 })]);
    const setError = vi.fn();
    const { result } = renderHook(() => useRoomLoader({ roomId: 1, setError }));
    await act(async () => {});
    expect(result.current.room).toBeNull();
  });

  it("加载失败写入页面错误并结束 loading", async () => {
    mocks.rooms.mockRejectedValue(new Error("加载失败"));
    const setError = vi.fn();
    const { result } = renderHook(() => useRoomLoader({ roomId: 1, setError }));
    await act(async () => {});
    expect(setError).toHaveBeenCalledWith("加载失败");
    expect(result.current.loading).toBe(false);
  });

  it("roomId 为 null 时写非法地址且不请求", async () => {
    const setError = vi.fn();
    const { result } = renderHook(() =>
      useRoomLoader({ roomId: null, setError }),
    );
    await act(async () => {});
    expect(setError).toHaveBeenCalledWith("非法的房间地址");
    expect(mocks.rooms).not.toHaveBeenCalled();
    expect(result.current.loading).toBe(false);
  });

  it("设置读取失败时沿用默认附件限制", async () => {
    mocks.settings.mockRejectedValue(new Error("settings"));
    const setError = vi.fn();
    const { result } = renderHook(() => useRoomLoader({ roomId: 1, setError }));
    await act(async () => {});
    expect(result.current.attachmentLimits).toEqual(DEFAULT_ATTACHMENT_LIMITS);
  });
});
