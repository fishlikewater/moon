// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  isDesktopShell: vi.fn(),
  isPermissionGranted: vi.fn(),
  requestPermission: vi.fn(),
  sendNotification: vi.fn(),
}));

vi.mock("../desktopShell", () => ({
  isDesktopShell: mocks.isDesktopShell,
}));

vi.mock("@tauri-apps/plugin-notification", () => ({
  isPermissionGranted: mocks.isPermissionGranted,
  requestPermission: mocks.requestPermission,
  sendNotification: mocks.sendNotification,
}));

import { showDesktopNotification } from "./desktop";

class FakeNotification {
  static permission: NotificationPermission = "default";
  static requestPermission = vi.fn(async () => "granted" as NotificationPermission);
  static instances: FakeNotification[] = [];

  constructor(
    public title: string,
    public options?: NotificationOptions,
  ) {
    FakeNotification.instances.push(this);
  }
}

beforeEach(() => {
  vi.clearAllMocks();
  mocks.isDesktopShell.mockReturnValue(true);
  mocks.isPermissionGranted.mockResolvedValue(true);
  mocks.requestPermission.mockResolvedValue("granted");
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("showDesktopNotification", () => {
  it("桌面端权限已授予时调用 Tauri 通知", async () => {
    await showDesktopNotification("运行失败", "房间 A");
    expect(mocks.sendNotification).toHaveBeenCalledWith({
      title: "运行失败",
      body: "房间 A",
    });
    expect(mocks.requestPermission).not.toHaveBeenCalled();
  });

  it("桌面端权限未授予时先申请再发送", async () => {
    mocks.isPermissionGranted.mockResolvedValue(false);
    await showDesktopNotification("需要你", "房间 B");
    expect(mocks.requestPermission).toHaveBeenCalledTimes(1);
    expect(mocks.sendNotification).toHaveBeenCalledWith({
      title: "需要你",
      body: "房间 B",
    });
  });

  it("桌面端权限被拒绝时不发送且不抛错", async () => {
    mocks.isPermissionGranted.mockResolvedValue(false);
    mocks.requestPermission.mockResolvedValue("denied");
    await showDesktopNotification("运行失败", "房间 A");
    expect(mocks.sendNotification).not.toHaveBeenCalled();
  });

  it("非桌面环境使用 Web Notification", async () => {
    mocks.isDesktopShell.mockReturnValue(false);
    FakeNotification.permission = "granted";
    FakeNotification.instances = [];
    vi.stubGlobal("Notification", FakeNotification);

    await showDesktopNotification("运行成功结束", "房间 C");
    expect(FakeNotification.instances).toHaveLength(1);
    expect(FakeNotification.instances[0].title).toBe("运行成功结束");
    expect(mocks.sendNotification).not.toHaveBeenCalled();
  });

  it("通知插件抛错时静默", async () => {
    mocks.sendNotification.mockImplementation(() => {
      throw new Error("plugin unavailable");
    });
    await expect(
      showDesktopNotification("运行失败", "房间 A"),
    ).resolves.toBeUndefined();
  });
});
