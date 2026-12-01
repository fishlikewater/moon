// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useRoomSidebar } from "./useRoomSidebar";

beforeEach(() => {
  window.localStorage.clear();
});

afterEach(() => {
  cleanup();
});

describe("useRoomSidebar", () => {
  it("打开时聚焦关闭按钮，Esc 关闭并归还 rail 焦点", () => {
    const { result } = renderHook(() => useRoomSidebar({ roomId: 1, navigate: vi.fn() }));
    const close = document.createElement("button");
    const toggle = document.createElement("button");
    document.body.append(close, toggle);
    act(() => {
      result.current.sideCloseRef.current = close;
      result.current.sideToggleRef.current = toggle;
      result.current.setSidebarOpen(true);
    });
    expect(document.activeElement).toBe(close);

    act(() => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(result.current.sidebarOpen).toBe(false);
    expect(document.activeElement).toBe(toggle);

    close.remove();
    toggle.remove();
  });

  it("键盘右移切换标签并持久化", async () => {
    const { result } = renderHook(() => useRoomSidebar({ roomId: 1, navigate: vi.fn() }));
    const preventDefault = vi.fn();
    act(() => {
      result.current.onSideTabKeyDown({
        key: "ArrowRight",
        preventDefault,
      } as never);
    });
    expect(preventDefault).toHaveBeenCalled();
    expect(result.current.sideTab).toBe("files");
    expect(window.localStorage.getItem("moon.roomSideTab")).toBe("files");
  });

  it("非法键不切换标签", () => {
    const { result } = renderHook(() => useRoomSidebar({ roomId: 1, navigate: vi.fn() }));
    const preventDefault = vi.fn();
    act(() => {
      result.current.onSideTabKeyDown({ key: "Enter", preventDefault } as never);
    });
    expect(preventDefault).not.toHaveBeenCalled();
    expect(result.current.sideTab).toBe("overview");
  });

  it("初始标签从 localStorage 读取", () => {
    window.localStorage.setItem("moon.roomSideTab", "queue");
    const { result } = renderHook(() =>
      useRoomSidebar({ roomId: 1, navigate: vi.fn() }),
    );
    expect(result.current.sideTab).toBe("queue");
  });

  it("openRunPage 按 runId 进入列表或详情", () => {
    const navigate = vi.fn();
    const { result } = renderHook(() =>
      useRoomSidebar({ roomId: 7, navigate }),
    );
    act(() => {
      result.current.openRunPage();
    });
    expect(navigate).toHaveBeenCalledWith("/rooms/7/runs");
    act(() => {
      result.current.openRunPage(3);
    });
    expect(navigate).toHaveBeenCalledWith("/rooms/7/runs/3");
  });

  it("roomId 为 null 时 openRunPage 不导航", () => {
    const navigate = vi.fn();
    const { result } = renderHook(() =>
      useRoomSidebar({ roomId: null, navigate }),
    );
    act(() => {
      result.current.openRunPage(3);
    });
    expect(navigate).not.toHaveBeenCalled();
  });
});
