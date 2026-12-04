// @vitest-environment jsdom
import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent, Room } from "@moon/shared";
import { useDirectRoomLoader } from "./useDirectRoomLoader";

const env = vi.hoisted(() => ({
  listRooms: vi.fn(),
  listAgents: vi.fn(),
  setChrome: vi.fn(),
}));

vi.mock("../api/client", () => ({
  api: {
    rooms: { list: env.listRooms },
    agents: { list: env.listAgents },
  },
  errorMessage: (error: unknown) =>
    error instanceof Error ? error.message : "未知错误",
}));

vi.mock("../components/layout/roomChrome", () => ({
  useRoomChrome: () => ({ setChrome: env.setChrome }),
}));

const room: Room = {
  id: 20,
  name: "与 小助手 对话",
  roomType: "direct",
  workspaceDir: "C:/Users/test/.moon/direct-1",
  workspaceDirs: ["C:/Users/test/.moon/direct-1"],
  moderatorAgentId: null,
  memberIds: [1],
  noMentionMode: "mentioned",
  discussionMaxRounds: 1,
  permissionMode: "auto",
  createdAt: 1,
  lastActivityAt: null,
};

const agent: Agent = {
  id: 1,
  name: "小助手",
  persona: "负责回答问题。",
  harness: "fake",
  customHarnessId: null,
  workspaceDir: null,
  modelConfig: null,
  builtinRole: null,
  createdAt: 1,
};

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

beforeEach(() => {
  env.listRooms.mockResolvedValue([room]);
  env.listAgents.mockResolvedValue([agent]);
});

describe("useDirectRoomLoader", () => {
  it("非法房间号直接报错且不发请求", async () => {
    const { result } = renderHook(() => useDirectRoomLoader(null));

    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(result.current.error).toBe("非法的直聊地址");
    expect(result.current.room).toBeNull();
    expect(result.current.agent).toBeNull();
    expect(env.listRooms).not.toHaveBeenCalled();
  });

  it("直聊列表里找不到房间时报已删除", async () => {
    env.listRooms.mockResolvedValue([{ ...room, id: 99 }]);
    const { result } = renderHook(() => useDirectRoomLoader(20));

    await waitFor(() =>
      expect(result.current.error).toBe("直聊不存在或已被删除"),
    );
    expect(result.current.agent).toBeNull();
  });

  it("归档直聊仍可加载", async () => {
    env.listRooms.mockResolvedValue([{ ...room, archivedAt: 70 }]);
    const { result } = renderHook(() => useDirectRoomLoader(20));

    await waitFor(() => expect(result.current.room?.id).toBe(20));
    expect(result.current.room?.archivedAt).toBe(70);
    expect(result.current.error).toBeNull();
  });

  it("房间成员不在智能体列表时报成员不存在", async () => {
    env.listAgents.mockResolvedValue([{ ...agent, id: 2 }]);
    const { result } = renderHook(() => useDirectRoomLoader(20));

    await waitFor(() => expect(result.current.error).toBe("直聊成员不存在"));
    expect(result.current.room).toBeNull();
  });

  it("加载成功回填房间与成员，并只在卸载时清空顶栏", async () => {
    const { result, unmount } = renderHook(() => useDirectRoomLoader(20));

    await waitFor(() => expect(result.current.agent?.id).toBe(1));
    expect(result.current.room?.id).toBe(20);
    expect(result.current.loading).toBe(false);
    expect(result.current.error).toBeNull();
    expect(env.listRooms).toHaveBeenCalledWith("direct", "all");
    expect(env.setChrome).toHaveBeenCalledWith({
      title: "与 小助手 对话",
      backTo: "/agents",
      backLabel: "返回智能体",
    });

    unmount();
    expect(env.setChrome).toHaveBeenLastCalledWith(null);
  });

  it("加载失败展示错误文案且不再展示旧房间", async () => {
    env.listRooms.mockRejectedValue(new Error("网络不可用"));
    const { result } = renderHook(() => useDirectRoomLoader(20));

    await waitFor(() => expect(result.current.error).toBe("网络不可用"));
    expect(result.current.loading).toBe(false);
    expect(result.current.room).toBeNull();
    expect(result.current.agent).toBeNull();
  });
});
