// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AppSettings, RemoteServerStatus } from "@moon/shared";
import { api } from "../api/client";
import SettingsPage from "./SettingsPage";

vi.mock("../api/client", () => ({
  api: {
    settings: { get: vi.fn(), update: vi.fn() },
    harnesses: { binaries: vi.fn() },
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

vi.mock("../components/UpdatePanel", () => ({
  default: () => null,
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
  remoteAccessEnabled: true,
  remoteAccessPort: 8_443,
};

const status: RemoteServerStatus = {
  running: true,
  port: 8_443,
  addresses: ["https://192.168.1.5:8443"],
  fingerprint: "AA:BB",
  notAfter: "2035-01-01",
  error: null,
};

const settingsGet = vi.mocked(api.settings.get);
const settingsUpdate = vi.mocked(api.settings.update);
const remoteServer = vi.mocked(api.remote.server);
const listDevices = vi.mocked(api.remote.listDevices);

beforeEach(() => {
  vi.clearAllMocks();
  window.__MOON_API_BASE__ = "http://127.0.0.1:39001";
  settingsGet.mockResolvedValue({ settings });
  settingsUpdate.mockImplementation(async (patch) => ({ ...settings, ...patch }));
  vi.mocked(api.harnesses.binaries).mockResolvedValue({
    zcode: { path: "", source: "fallback", exists: false, searched: [] },
    codex: { path: "", source: "fallback", exists: false, searched: [] },
  });
  remoteServer.mockResolvedValue(status);
  listDevices.mockResolvedValue([]);
});

afterEach(() => {
  cleanup();
  delete window.__MOON_API_BASE__;
});

describe("SettingsPage 远程访问", () => {
  it("渲染远程访问卡片与运行状态", async () => {
    render(
      <MemoryRouter>
        <SettingsPage />
      </MemoryRouter>,
    );

    expect(await screen.findByText("远程访问")).toBeTruthy();
    expect(await screen.findByText("运行中")).toBeTruthy();
    expect(screen.getByText("https://192.168.1.5:8443")).toBeTruthy();
  });

  it("保存时把开关与端口一起提交", async () => {
    render(
      <MemoryRouter>
        <SettingsPage />
      </MemoryRouter>,
    );

    const portInput = await screen.findByLabelText(/监听端口/);
    fireEvent.change(portInput, { target: { value: "9443" } });
    fireEvent.click(screen.getByRole("button", { name: "保存设置" }));

    await waitFor(() => expect(settingsUpdate).toHaveBeenCalledTimes(1));
    const patch = settingsUpdate.mock.calls[0][0];
    expect(patch.remoteAccessEnabled).toBe(true);
    expect(patch.remoteAccessPort).toBe(9_443);
  });
});
