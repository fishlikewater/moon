// @vitest-environment jsdom
import { act, cleanup, fireEvent, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Room } from "@moon/shared";
import type { NavigateFunction } from "react-router-dom";
import {
  useDirectSessionActions,
  type UseDirectSessionActionsOptions,
} from "./useDirectSessionActions";

const env = vi.hoisted(() => ({
  removeRoom: vi.fn(),
  updateRoom: vi.fn(),
  cleanup: vi.fn(),
}));

vi.mock("../api/client", () => ({
  api: {
    rooms: { remove: env.removeRoom, update: env.updateRoom },
    messages: { cleanup: env.cleanup },
  },
  errorMessage: (error: unknown) =>
    error instanceof Error ? error.message : "未知错误",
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

const navigate = vi.fn() as unknown as NavigateFunction;

function setup(overrides: Partial<UseDirectSessionActionsOptions> = {}) {
  const setRoom = vi.fn();
  const setError = vi.fn();
  const clearDraft = vi.fn();
  const reloadMessages = vi.fn(async () => {});
  const options: UseDirectSessionActionsOptions = {
    roomId: 20,
    room,
    setRoom,
    setError,
    clearDraft,
    navigate,
    reloadMessages,
    runningCount: 0,
    ...overrides,
  };
  const hook = renderHook(() => useDirectSessionActions(options));
  return {
    ...hook,
    setRoom,
    setError,
    clearDraft,
    reloadMessages,
    navigate,
  };
}

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  vi.useRealTimers();
});

describe("useDirectSessionActions", () => {
  it("清屏成功展示统计提示、关闭确认框并重载消息", async () => {
    env.cleanup.mockResolvedValue({ deleted: 3, hidden: 2 });
    const { result, reloadMessages } = setup();
    act(() => result.current.setClearOpen(true));

    await act(async () => {
      await result.current.submitClear();
    });

    expect(env.cleanup).toHaveBeenCalledWith(20, 0);
    expect(result.current.clearNotice).toBe("已清屏：删除 3 条，隐藏 2 条");
    expect(result.current.clearOpen).toBe(false);
    expect(result.current.clearing).toBe(false);
    expect(reloadMessages).toHaveBeenCalledTimes(1);
  });

  it("清屏提示 4 秒后自动消失", async () => {
    vi.useFakeTimers();
    env.cleanup.mockResolvedValue({ deleted: 1, hidden: 0 });
    const { result } = setup();

    await act(async () => {
      await result.current.submitClear();
    });
    expect(result.current.clearNotice).not.toBeNull();

    act(() => {
      vi.advanceTimersByTime(4000);
    });
    expect(result.current.clearNotice).toBeNull();
  });

  it("清屏失败保留确认框并展示错误", async () => {
    env.cleanup.mockRejectedValue(new Error("清理失败"));
    const { result, reloadMessages } = setup();
    act(() => result.current.setClearOpen(true));

    await act(async () => {
      await result.current.submitClear();
    });

    expect(result.current.clearError).toBe("清理失败");
    expect(result.current.clearOpen).toBe(true);
    expect(result.current.clearNotice).toBeNull();
    expect(reloadMessages).not.toHaveBeenCalled();
  });

  it("运行中拒绝删除对话", async () => {
    const { result } = setup({ runningCount: 2 });
    act(() => result.current.setDeleteOpen(true));

    await act(async () => {
      await result.current.confirmDelete();
    });

    expect(env.removeRoom).not.toHaveBeenCalled();
    expect(result.current.deleteOpen).toBe(true);
    expect(result.current.deleting).toBe(false);
  });

  it("删除成功后清空草稿并返回智能体列表", async () => {
    env.removeRoom.mockResolvedValue(undefined);
    const { result, clearDraft, navigate: nav } = setup();

    await act(async () => {
      await result.current.confirmDelete();
    });

    expect(env.removeRoom).toHaveBeenCalledWith(20);
    expect(clearDraft).toHaveBeenCalledTimes(1);
    expect(nav).toHaveBeenCalledWith("/agents");
    expect(result.current.deleteError).toBeNull();
  });

  it("删除失败保留对话框并展示原因", async () => {
    env.removeRoom.mockRejectedValue(new Error("删除失败"));
    const { result, clearDraft } = setup();
    act(() => result.current.setDeleteOpen(true));

    await act(async () => {
      await result.current.confirmDelete();
    });

    expect(result.current.deleteError).toBe("删除失败");
    expect(result.current.deleteOpen).toBe(true);
    expect(clearDraft).not.toHaveBeenCalled();
  });

  it("权限切换成功回填新房间，同模式不发请求", async () => {
    const updated = { ...room, permissionMode: "plan" as const };
    env.updateRoom.mockResolvedValue(updated);
    const { result, setRoom } = setup();

    await act(async () => {
      await result.current.changePermissionMode("plan");
    });
    expect(env.updateRoom).toHaveBeenCalledWith(20, {
      permissionMode: "plan",
    });
    expect(setRoom).toHaveBeenCalledWith(updated);

    setRoom.mockClear();
    await act(async () => {
      await result.current.changePermissionMode("auto");
    });
    expect(env.updateRoom).toHaveBeenCalledTimes(1);
    expect(setRoom).not.toHaveBeenCalled();
  });

  it("权限切换失败上报错误并复位保存态", async () => {
    env.updateRoom.mockRejectedValue(new Error("权限保存失败"));
    const { result, setRoom, setError } = setup();

    await act(async () => {
      await result.current.changePermissionMode("full");
    });

    expect(setError).toHaveBeenCalledWith("权限保存失败");
    expect(setRoom).not.toHaveBeenCalled();
    expect(result.current.permissionSaving).toBe(false);
  });

  it("侧栏 Esc 关闭", () => {
    const { result } = setup();
    act(() => result.current.setDirectSideOpen(true));
    expect(result.current.directSideOpen).toBe(true);

    act(() => {
      fireEvent.keyDown(window, { key: "Escape" });
    });
    expect(result.current.directSideOpen).toBe(false);
  });
});
