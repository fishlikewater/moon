// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ApiProvider, AppSettings, RemoteServerStatus } from "@moon/shared";
import { api } from "../api/client";
import SettingsPage from "./SettingsPage";

vi.mock("../api/client", () => ({
  api: {
    settings: { get: vi.fn(), update: vi.fn() },
    harnesses: { binaries: vi.fn() },
    apiProviders: { list: vi.fn() },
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

const { setLocaleMock } = vi.hoisted(() => ({ setLocaleMock: vi.fn() }));

vi.mock("../i18n", () => ({
  locale: () => "zh",
  setLocale: setLocaleMock,
  t: (key: string, ...values: Array<string | number>) =>
    key.replace(/\{(\d+)\}/g, (match, index: string) =>
      values[Number(index)] === undefined ? match : String(values[Number(index)]),
    ),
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
  suggestNextPromptEnabled: false,
  suggestNextPromptProviderId: 0,
  suggestNextPromptModelId: "",
  notifyRunFinished: true,
  notifyRunFailed: true,
  notifyNeedsYou: true,
  notifyDesktopEnabled: true,
};

const provider: ApiProvider = {
  id: 7,
  name: "本地建议供应商",
  protocol: "openai",
  baseUrl: "http://127.0.0.1:9/v1",
  apiKey: "",
  enabled: true,
  models: [
    {
      id: "cheap-model",
      name: "Cheap",
      contextWindow: null,
      reasoningLevels: [],
      inputTypes: [],
    },
  ],
  agentCount: 0,
  createdAt: 1,
  updatedAt: 1,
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
const listProviders = vi.mocked(api.apiProviders.list);
const remoteServer = vi.mocked(api.remote.server);
const listDevices = vi.mocked(api.remote.listDevices);

beforeEach(() => {
  vi.clearAllMocks();
  window.__MOON_API_BASE__ = "http://127.0.0.1:39001";
  settingsGet.mockResolvedValue({ settings });
  settingsUpdate.mockImplementation(async (patch) => ({ ...settings, ...patch }));
  listProviders.mockResolvedValue([provider]);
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

function renderPage() {
  render(
    <MemoryRouter>
      <SettingsPage />
    </MemoryRouter>,
  );
}

describe("SettingsPage 远程访问", () => {
  it("渲染远程访问卡片与运行状态", async () => {
    renderPage();

    expect(await screen.findByText("远程访问")).toBeTruthy();
    expect(await screen.findByText("运行中")).toBeTruthy();
    expect(screen.getByText("https://192.168.1.5:8443")).toBeTruthy();
  });

  it("保存时把开关与端口一起提交", async () => {
    renderPage();

    const portInput = await screen.findByLabelText(/监听端口/);
    fireEvent.change(portInput, { target: { value: "9443" } });
    fireEvent.click(screen.getByRole("button", { name: "保存设置" }));

    await waitFor(() => expect(settingsUpdate).toHaveBeenCalledTimes(1));
    const patch = settingsUpdate.mock.calls[0][0];
    expect(patch.remoteAccessEnabled).toBe(true);
    expect(patch.remoteAccessPort).toBe(9_443);
  });
});

describe("SettingsPage 通知", () => {
  it("保存成功后广播设置变更事件", async () => {
    const listener = vi.fn();
    window.addEventListener("moon:settings-changed", listener);
    renderPage();

    fireEvent.click(await screen.findByRole("button", { name: "保存设置" }));
    await waitFor(() => expect(settingsUpdate).toHaveBeenCalledTimes(1));
    expect(listener).toHaveBeenCalledTimes(1);
    window.removeEventListener("moon:settings-changed", listener);
  });

  it("渲染通知分区且四个开关默认开启", async () => {
    renderPage();

    expect(await screen.findByText("通知")).toBeTruthy();
    for (const name of [
      "运行成功结束",
      "运行失败",
      "需要你",
      "桌面系统通知",
    ]) {
      const checkbox = screen.getByLabelText(name) as HTMLInputElement;
      expect(checkbox.checked).toBe(true);
    }
  });

  it("关闭运行失败后随设置对象保存", async () => {
    renderPage();

    fireEvent.click(await screen.findByLabelText("运行失败"));
    fireEvent.click(screen.getByRole("button", { name: "保存设置" }));

    await waitFor(() => expect(settingsUpdate).toHaveBeenCalledTimes(1));
    expect(settingsUpdate.mock.calls[0][0].notifyRunFailed).toBe(false);
    expect(settingsUpdate.mock.calls[0][0].notifyDesktopEnabled).toBe(true);
  });
});

describe("SettingsPage 建议下一提示", () => {
  it("开启但未选供应商与模型时提示并阻止保存", async () => {
    renderPage();

    fireEvent.click(await screen.findByLabelText("启用建议下一提示"));
    fireEvent.click(screen.getByRole("button", { name: "保存设置" }));

    expect(
      await screen.findByText("开启建议下一提示时必须选择供应商"),
    ).toBeTruthy();
    expect(screen.getByText("开启建议下一提示时必须选择模型")).toBeTruthy();
    expect(settingsUpdate).not.toHaveBeenCalled();
  });

  it("选择供应商与模型后随整个设置对象保存", async () => {
    renderPage();

    fireEvent.click(await screen.findByLabelText("启用建议下一提示"));
    fireEvent.change(screen.getByLabelText(/^供应商/), {
      target: { value: "7" },
    });
    fireEvent.change(screen.getByLabelText(/^模型/), {
      target: { value: "cheap-model" },
    });
    fireEvent.click(screen.getByRole("button", { name: "保存设置" }));

    await waitFor(() => expect(settingsUpdate).toHaveBeenCalledTimes(1));
    const patch = settingsUpdate.mock.calls[0][0];
    expect(patch.suggestNextPromptEnabled).toBe(true);
    expect(patch.suggestNextPromptProviderId).toBe(7);
    expect(patch.suggestNextPromptModelId).toBe("cheap-model");
  });

  it("供应商被删除时提示需重新选择且不阻止保存", async () => {
    settingsGet.mockResolvedValue({
      settings: {
        ...settings,
        suggestNextPromptEnabled: true,
        suggestNextPromptProviderId: 9,
        suggestNextPromptModelId: "gone-model",
      },
    });
    renderPage();

    expect(
      await screen.findByText("供应商 #9 已删除，请重新选择"),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "保存设置" }));
    await waitFor(() => expect(settingsUpdate).toHaveBeenCalledTimes(1));
  });

  it("供应商列表未加载完成时不误报已删除", async () => {
    settingsGet.mockResolvedValue({
      settings: {
        ...settings,
        suggestNextPromptEnabled: true,
        suggestNextPromptProviderId: 9,
        suggestNextPromptModelId: "gone-model",
      },
    });
    listProviders.mockReturnValue(new Promise(() => {}));

    renderPage();

    await screen.findByLabelText("启用建议下一提示");
    expect(screen.queryByText(/已删除/)).toBeNull();
  });

  it("供应商列表加载失败时不误报已删除", async () => {
    settingsGet.mockResolvedValue({
      settings: {
        ...settings,
        suggestNextPromptEnabled: true,
        suggestNextPromptProviderId: 9,
        suggestNextPromptModelId: "gone-model",
      },
    });
    listProviders.mockRejectedValue(new Error("供应商列表加载失败"));

    renderPage();

    expect(await screen.findByText("供应商列表加载失败")).toBeTruthy();
    expect(screen.queryByText(/已删除/)).toBeNull();
  });
});

describe("SettingsPage 界面语言", () => {
  it("切换语言写入偏好", async () => {
    renderPage();

    fireEvent.click(await screen.findByRole("button", { name: "English" }));
    expect(setLocaleMock).toHaveBeenCalledWith("en");

    fireEvent.click(screen.getByRole("button", { name: "中文" }));
    expect(setLocaleMock).toHaveBeenLastCalledWith("zh");
  });

  it("当前语言按钮为按下态", async () => {
    renderPage();

    const chinese = await screen.findByRole("button", { name: "中文" });
    expect(chinese.getAttribute("aria-pressed")).toBe("true");
    expect(
      screen.getByRole("button", { name: "English" }).getAttribute("aria-pressed"),
    ).toBe("false");
  });
});

describe("SettingsPage 内容宽度", () => {
  beforeEach(() => {
    window.localStorage.removeItem("moon-content-width");
    document.documentElement.style.removeProperty("--content-width-max");
  });

  function contentWidthMax(): string {
    return document.documentElement.style.getPropertyValue("--content-width-max");
  }

  it("默认标准列，切到宽屏显示滑杆并持久化", async () => {
    renderPage();

    const standard = await screen.findByRole("button", { name: "标准" });
    expect(standard.getAttribute("aria-pressed")).toBe("true");
    expect(screen.queryByLabelText("内容宽度比例")).toBeNull();
    expect(contentWidthMax()).toBe("960px");

    fireEvent.click(screen.getByRole("button", { name: "宽屏" }));
    const slider = screen.getByLabelText("内容宽度比例") as HTMLInputElement;
    expect(slider.value).toBe("70");
    expect(contentWidthMax()).toBe("clamp(960px, 70%, 1680px)");

    fireEvent.change(slider, { target: { value: "80" } });
    expect(contentWidthMax()).toBe("clamp(960px, 80%, 1680px)");
    expect(
      JSON.parse(window.localStorage.getItem("moon-content-width") ?? "null"),
    ).toEqual({ mode: "wide", ratio: 0.8 });
  });

  it("恢复标准列清除宽屏比例", async () => {
    window.localStorage.setItem(
      "moon-content-width",
      JSON.stringify({ mode: "wide", ratio: 0.8 }),
    );
    renderPage();

    const slider = (await screen.findByLabelText(
      "内容宽度比例",
    )) as HTMLInputElement;
    expect(slider.value).toBe("80");

    fireEvent.click(screen.getByRole("button", { name: "恢复标准列" }));
    expect(
      screen.getByRole("button", { name: "标准" }).getAttribute("aria-pressed"),
    ).toBe("true");
    expect(screen.queryByLabelText("内容宽度比例")).toBeNull();
    expect(contentWidthMax()).toBe("960px");
    expect(
      JSON.parse(window.localStorage.getItem("moon-content-width") ?? "null"),
    ).toEqual({ mode: "standard", ratio: 0.7 });
  });
});
