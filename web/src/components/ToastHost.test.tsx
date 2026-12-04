// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ToastHost, type ToastItem } from "./ToastHost";

function toast(overrides: Partial<ToastItem> = {}): ToastItem {
  return {
    key: "run:1:succeeded",
    kind: "run_finished",
    title: "运行成功结束",
    roomId: 1,
    roomName: "房间 A",
    ...overrides,
  };
}

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("ToastHost", () => {
  it("空列表不渲染容器", () => {
    const { container } = render(
      <ToastHost toasts={[]} onDismiss={vi.fn()} onOpen={vi.fn()} />,
    );
    expect(container.querySelector(".toast-host")).toBeNull();
  });

  it("渲染标题与房间名，4 秒后自动消失", () => {
    const onDismiss = vi.fn();
    render(
      <ToastHost
        toasts={[toast()]}
        onDismiss={onDismiss}
        onOpen={vi.fn()}
      />,
    );

    expect(screen.getByText("运行成功结束")).toBeTruthy();
    expect(screen.getByText("房间 A")).toBeTruthy();
    expect(onDismiss).not.toHaveBeenCalled();

    act(() => {
      vi.advanceTimersByTime(4_000);
    });
    expect(onDismiss).toHaveBeenCalledWith("run:1:succeeded");
  });

  it("点击主体回传打开动作，点击关闭回传关闭动作", () => {
    const onDismiss = vi.fn();
    const onOpen = vi.fn();
    render(
      <ToastHost
        toasts={[toast()]}
        onDismiss={onDismiss}
        onOpen={onOpen}
      />,
    );

    fireEvent.click(screen.getByText("运行成功结束"));
    expect(onOpen).toHaveBeenCalledWith(expect.objectContaining({ roomId: 1 }));

    fireEvent.click(screen.getByRole("button", { name: "关闭通知" }));
    expect(onDismiss).toHaveBeenCalledWith("run:1:succeeded");
  });
});
