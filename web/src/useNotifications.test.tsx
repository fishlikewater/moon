// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { MemoryRouter, useLocation } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AppSettings, NotificationItem } from "@moon/shared";
import { useNotifications } from "./useNotifications";

const mocks = vi.hoisted(() => ({
  list: vi.fn(),
  settingsGet: vi.fn(),
  showDesktop: vi.fn(),
}));

vi.mock("./api/client", () => ({
  api: {
    notifications: { list: mocks.list },
    settings: { get: mocks.settingsGet },
  },
}));

vi.mock("./notifications/desktop", () => ({
  showDesktopNotification: mocks.showDesktop,
}));

const settings: AppSettings = {
  defaultRoomPermissionMode: "auto",
  defaultRoomDiscussionRounds: 5,
  contextCompressionEnabled: true,
  contextBudgetChars: 24_000,
  attachmentMaxFileBytes: 26_214_400,
  attachmentMaxFilesPerMessage: 10,
  runTimeoutSecs: 1_800,
  zcodeBinPath: "",
  codexBinPath: "",
  remoteAccessEnabled: false,
  remoteAccessPort: 8_443,
  suggestNextPromptEnabled: false,
  suggestNextPromptProviderId: 0,
  suggestNextPromptModelId: "",
  notifyRunFinished: true,
  notifyRunFailed: true,
  notifyNeedsYou: true,
  notifyDesktopEnabled: true,
  autoResumeTasks: true,
};

function item(overrides: Partial<NotificationItem> = {}): NotificationItem {
  return {
    key: "run:1:succeeded",
    kind: "run_finished",
    roomId: 1,
    roomName: "房间 A",
    agentId: 1,
    agentName: "成员",
    createdAt: 100,
    ...overrides,
  };
}

async function flush(): Promise<void> {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(0);
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(1_000_000);
  vi.clearAllMocks();
  mocks.settingsGet.mockResolvedValue({ settings });
  mocks.list.mockResolvedValue({ items: [], latestAt: Date.now() });
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("useNotifications", () => {
  it("按类型开关过滤 toast 与桌面通知", async () => {
    mocks.settingsGet.mockResolvedValue({
      settings: { ...settings, notifyRunFinished: false },
    });
    mocks.list.mockResolvedValue({
      items: [
        item({ key: "run:1:succeeded", kind: "run_finished", roomId: 1 }),
        item({
          key: "run:2:failed",
          kind: "run_failed",
          roomId: 2,
          roomName: "房间 B",
        }),
      ],
      latestAt: 2_000,
    });

    const { result } = renderHook(() => useNotifications(), {
      wrapper: MemoryRouter,
    });
    await flush();

    expect(result.current.toasts.map((toast) => toast.key)).toEqual([
      "run:2:failed",
    ]);
    expect(mocks.showDesktop).toHaveBeenCalledTimes(1);
    expect(mocks.showDesktop).toHaveBeenCalledWith("运行失败", "房间 B");
  });

  it("同一 key 只提示一次并推进 since 水位", async () => {
    const repeated = item({ key: "run:1:succeeded" });
    mocks.list.mockResolvedValue({ items: [repeated], latestAt: 1_001_000 });

    const { result } = renderHook(() => useNotifications(), {
      wrapper: MemoryRouter,
    });
    await flush();
    expect(result.current.toasts).toHaveLength(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(15_000);
    });
    expect(mocks.list).toHaveBeenCalledTimes(2);
    expect(mocks.list.mock.calls[1]![0]).toBe(1_001_000);
    expect(result.current.toasts).toHaveLength(1);
  });

  it("关闭类型开关时不提示但水位继续推进", async () => {
    mocks.settingsGet.mockResolvedValue({
      settings: {
        ...settings,
        notifyRunFinished: false,
        notifyRunFailed: false,
        notifyNeedsYou: false,
      },
    });
    mocks.list.mockResolvedValue({
      items: [
        item({ key: "run:1:succeeded", kind: "run_finished" }),
        item({ key: "run:2:failed", kind: "run_failed" }),
        item({ key: "interaction:1", kind: "needs_you" }),
      ],
      latestAt: 1_003_000,
    });

    const { result } = renderHook(() => useNotifications(), {
      wrapper: MemoryRouter,
    });
    await flush();

    expect(result.current.toasts).toHaveLength(0);
    expect(mocks.showDesktop).not.toHaveBeenCalled();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(15_000);
    });
    expect(mocks.list.mock.calls[1]![0]).toBe(1_003_000);
  });

  it("轮询失败静默且下一次沿用旧水位", async () => {
    mocks.list
      .mockRejectedValueOnce(new Error("boom"))
      .mockResolvedValue({ items: [], latestAt: 4_000 });
    const { result } = renderHook(() => useNotifications(), {
      wrapper: MemoryRouter,
    });
    await flush();
    expect(result.current.toasts).toHaveLength(0);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(15_000);
    });
    expect(mocks.list).toHaveBeenCalledTimes(2);
    expect(mocks.list.mock.calls[1]![0]).toBe(mocks.list.mock.calls[0]![0]);
  });

  it("桌面通知关闭时仍展示 toast 但不发系统通知", async () => {
    mocks.settingsGet.mockResolvedValue({
      settings: { ...settings, notifyDesktopEnabled: false },
    });
    mocks.list.mockResolvedValue({ items: [item()], latestAt: 1_001_000 });

    const { result } = renderHook(() => useNotifications(), {
      wrapper: MemoryRouter,
    });
    await flush();

    expect(result.current.toasts).toHaveLength(1);
    expect(mocks.showDesktop).not.toHaveBeenCalled();
  });

  it("单轮超过 3 条时只保留最新 3 条", async () => {
    mocks.list.mockResolvedValue({
      items: [1, 2, 3, 4].map((index) =>
        item({
          key: `run:${index}:succeeded`,
          roomId: index,
          createdAt: 100 + index,
        }),
      ),
      latestAt: 1_001_000,
    });

    const { result } = renderHook(() => useNotifications(), {
      wrapper: MemoryRouter,
    });
    await flush();

    expect(result.current.toasts.map((toast) => toast.roomId)).toEqual([
      2, 3, 4,
    ]);
  });

  it("设置变更事件后重读开关并影响后续轮询", async () => {
    mocks.settingsGet
      .mockResolvedValueOnce({ settings })
      .mockResolvedValue({
        settings: { ...settings, notifyRunFailed: false },
      });
    mocks.list.mockResolvedValue({ items: [], latestAt: 1_000_500 });

    const { result } = renderHook(() => useNotifications(), {
      wrapper: MemoryRouter,
    });
    await flush();

    await act(async () => {
      window.dispatchEvent(new Event("moon:settings-changed"));
    });
    await flush();
    expect(mocks.settingsGet).toHaveBeenCalledTimes(2);

    mocks.list.mockResolvedValue({
      items: [item({ key: "run:9:failed", kind: "run_failed" })],
      latestAt: 1_001_000,
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(15_000);
    });
    expect(result.current.toasts).toHaveLength(0);
    expect(mocks.showDesktop).not.toHaveBeenCalled();
  });

  it("点击 toast 跳转房间并移出队列", async () => {
    mocks.list.mockResolvedValue({ items: [item()], latestAt: 1_000 });

    function Harness() {
      const { toasts, openToast } = useNotifications();
      const location = useLocation();
      return (
        <div>
          <span data-testid="path">{location.pathname}</span>
          {toasts.map((toast) => (
            <button
              key={toast.key}
              type="button"
              onClick={() => openToast(toast)}
            >
              {toast.key}
            </button>
          ))}
        </div>
      );
    }

    render(
      <MemoryRouter>
        <Harness />
      </MemoryRouter>,
    );
    await flush();
    fireEvent.click(screen.getByText("run:1:succeeded"));

    expect(screen.getByTestId("path").textContent).toBe("/rooms/1");
    expect(screen.queryByText("run:1:succeeded")).toBeNull();
  });
});
