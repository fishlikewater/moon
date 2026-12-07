// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RemoteDevice, RemoteServerStatus } from "@moon/shared";
import { api } from "../api/client";
import { isDesktopShell } from "../desktopShell";
import RemoteAccessPanel from "./RemoteAccessPanel";

vi.mock("../api/client", () => ({
  api: {
    remote: {
      server: vi.fn(),
      listDevices: vi.fn(),
      createPairing: vi.fn(),
      revokeDevice: vi.fn(),
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

vi.mock("../desktopShell", () => ({
  isDesktopShell: vi.fn(),
}));

const runningStatus: RemoteServerStatus = {
  running: true,
  port: 8_443,
  addresses: ["https://192.168.1.5:8443", "https://localhost:8443"],
  fingerprint: "AA:BB:CC",
  notAfter: "2035-01-01",
  error: null,
};

const device: RemoteDevice = {
  id: 7,
  name: "客厅平板",
  scope: "operable",
  createdAt: 1,
  lastSeenAt: 2,
  revokedAt: null,
};

const serverMock = vi.mocked(api.remote.server);
const listDevicesMock = vi.mocked(api.remote.listDevices);
const createPairingMock = vi.mocked(api.remote.createPairing);
const revokeDeviceMock = vi.mocked(api.remote.revokeDevice);
const desktopMock = vi.mocked(isDesktopShell);

function renderPanel() {
  return render(
    <RemoteAccessPanel
      enabled
      port="8443"
      disabled={false}
      refreshKey={null}
      onEnabledChange={vi.fn()}
      onPortChange={vi.fn()}
    />,
  );
}

beforeEach(() => {
  vi.clearAllMocks();
  desktopMock.mockReturnValue(true);
  serverMock.mockResolvedValue(runningStatus);
  listDevicesMock.mockResolvedValue([]);
});

afterEach(() => {
  cleanup();
});

describe("RemoteAccessPanel", () => {
  it("展示运行状态、访问地址与证书指纹", async () => {
    renderPanel();

    expect(await screen.findByText("运行中")).toBeTruthy();
    expect(screen.getByText("https://192.168.1.5:8443")).toBeTruthy();
    expect(screen.getByText("AA:BB:CC")).toBeTruthy();
    expect(screen.getByText("2035-01-01")).toBeTruthy();
  });

  it("生成配对码后展示六位码", async () => {
    createPairingMock.mockResolvedValue({
      code: "123456",
      expiresAt: Date.now() + 300_000,
    });
    renderPanel();
    await screen.findByText("运行中");

    fireEvent.click(screen.getByRole("button", { name: "生成配对码" }));

    expect(await screen.findByText("123456")).toBeTruthy();
    expect(screen.getByText(/秒内有效，一次性使用/)).toBeTruthy();
    expect(createPairingMock).toHaveBeenCalledWith("read_only");
  });

  it("支持三档设备权限并按其生成配对码", async () => {
    createPairingMock.mockResolvedValue({
      code: "654321",
      expiresAt: Date.now() + 300_000,
    });
    renderPanel();
    await screen.findByText("运行中");

    const scope = screen.getByLabelText("新设备权限") as HTMLSelectElement;
    const options = Array.from(scope.options).map((option) => [
      option.value,
      option.textContent,
    ]);
    expect(options).toEqual([
      ["read_only", "只读"],
      ["operable", "可操作"],
      ["full", "完全访问"],
    ]);

    fireEvent.change(scope, { target: { value: "full" } });
    fireEvent.click(screen.getByRole("button", { name: "生成配对码" }));

    await waitFor(() => expect(createPairingMock).toHaveBeenCalledWith("full"));
  });

  it("配对码过期后提示重新生成", async () => {
    createPairingMock.mockResolvedValueOnce({
      code: "222222",
      expiresAt: Date.now() - 1,
    });
    renderPanel();
    await screen.findByText("运行中");

    fireEvent.click(screen.getByRole("button", { name: "生成配对码" }));

    expect(await screen.findByText("222222")).toBeTruthy();
    expect(screen.getByText("已过期，请重新生成")).toBeTruthy();
  });

  it("撤销前要求输入完整设备名", async () => {
    listDevicesMock.mockResolvedValue([device]);
    renderPanel();

    expect(await screen.findByText("客厅平板")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "撤销" }));

    expect(screen.getByRole("dialog", { name: "撤销设备" })).toBeTruthy();
    expect(
      screen.getByText(/需要重新配对才能访问，此操作无法撤销/),
    ).toBeTruthy();
    const confirm = screen.getByRole("button", {
      name: "撤销设备",
    }) as HTMLButtonElement;
    expect(confirm.disabled).toBe(true);

    fireEvent.change(screen.getByLabelText("输入设备名确认"), {
      target: { value: "客厅" },
    });
    expect(confirm.disabled).toBe(true);
  });

  it("输入正确设备名后撤销并移除设备", async () => {
    listDevicesMock.mockResolvedValue([device]);
    revokeDeviceMock.mockResolvedValue(undefined);
    renderPanel();

    expect(await screen.findByText("客厅平板")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "撤销" }));
    fireEvent.change(screen.getByLabelText("输入设备名确认"), {
      target: { value: "客厅平板" },
    });

    const confirm = screen.getByRole("button", {
      name: "撤销设备",
    }) as HTMLButtonElement;
    expect(confirm.disabled).toBe(false);
    fireEvent.click(confirm);

    await waitFor(() => expect(revokeDeviceMock).toHaveBeenCalledWith(7));
    await waitFor(() => expect(screen.queryByText("客厅平板")).toBeNull());
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("取消撤销不调用接口", async () => {
    listDevicesMock.mockResolvedValue([device]);
    renderPanel();

    expect(await screen.findByText("客厅平板")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "撤销" }));
    fireEvent.click(screen.getByRole("button", { name: "取消" }));

    expect(revokeDeviceMock).not.toHaveBeenCalled();
    expect(screen.getByText("客厅平板")).toBeTruthy();
  });

  it("非桌面壳不渲染也不请求 Host-only 接口", () => {
    desktopMock.mockReturnValue(false);
    const { container } = renderPanel();

    expect(container.innerHTML).toBe("");
    expect(serverMock).not.toHaveBeenCalled();
    expect(listDevicesMock).not.toHaveBeenCalled();
  });
});
