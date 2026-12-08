// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const windowMock = vi.hoisted(() => {
  const resizeCallbacks: Array<() => void> = [];
  return {
    minimize: vi.fn(),
    close: vi.fn(),
    setFullscreen: vi.fn(),
    isFullscreen: vi.fn(() => Promise.resolve(false)),
    onResized: vi.fn((callback: () => void) => {
      resizeCallbacks.push(callback);
      return Promise.resolve(() => {});
    }),
    resizeCallbacks,
  };
});

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => windowMock,
}));

import { MacWindowControls } from "./MacWindowControls";

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  windowMock.resizeCallbacks.length = 0;
  windowMock.isFullscreen.mockResolvedValue(false);
});

describe("MacWindowControls", () => {
  it("macOS 下渲染红黄绿三按钮并绑定窗口行为", async () => {
    const { container, getByLabelText } = render(
      <MacWindowControls enabled />,
    );
    await waitFor(() => expect(windowMock.onResized).toHaveBeenCalled());

    const dots = container.querySelectorAll(".window-control-dot");
    expect(dots).toHaveLength(3);
    expect(dots[0].classList.contains("close")).toBe(true);
    expect(dots[1].classList.contains("minimize")).toBe(true);
    expect(dots[2].classList.contains("fullscreen")).toBe(true);

    fireEvent.click(getByLabelText("关闭"));
    expect(windowMock.close).toHaveBeenCalledTimes(1);

    fireEvent.click(getByLabelText("最小化"));
    expect(windowMock.minimize).toHaveBeenCalledTimes(1);

    fireEvent.click(getByLabelText("进入全屏"));
    expect(windowMock.setFullscreen).toHaveBeenCalledWith(true);
  });

  it("onResized 后按 isFullscreen 同步按钮标签", async () => {
    const { getByLabelText } = render(<MacWindowControls enabled />);
    await waitFor(() => expect(windowMock.onResized).toHaveBeenCalled());
    expect(getByLabelText("进入全屏")).not.toBeNull();

    windowMock.isFullscreen.mockResolvedValue(true);
    await act(async () => {
      windowMock.resizeCallbacks.forEach((callback) => callback());
    });

    await waitFor(() => expect(getByLabelText("退出全屏")).not.toBeNull());
  });

  it("enabled 为 false 时不渲染控件也不订阅窗口事件", () => {
    const { container } = render(<MacWindowControls enabled={false} />);
    expect(container.firstChild).toBeNull();
    expect(windowMock.onResized).not.toHaveBeenCalled();
  });
});
