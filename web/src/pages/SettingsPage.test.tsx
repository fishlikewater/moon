// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ApiProvider, AppSettings, RemoteServerStatus } from "@moon/shared";
import { api } from "../api/client";
import { SETTINGS_FIELDS } from "../settingsCatalog";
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
  autoResumeTasks: true,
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
    moder: { path: "moder-core.exe", source: "fallback", exists: false, searched: [] },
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

  it("端口输入停止后自动保存开关与端口", async () => {
    renderPage();

    const portInput = await screen.findByLabelText(/监听端口/);
    fireEvent.change(portInput, { target: { value: "9443" } });

    await waitFor(
      () => expect(settingsUpdate).toHaveBeenCalledTimes(1),
      { timeout: 2_000 },
    );
    const patch = settingsUpdate.mock.calls[0][0];
    expect(patch.remoteAccessEnabled).toBe(true);
    expect(patch.remoteAccessPort).toBe(9_443);
  });
});

describe("SettingsPage 通知", () => {
  it("修改开关后自动保存并广播设置变更事件", async () => {
    const listener = vi.fn();
    window.addEventListener("moon:settings-changed", listener);
    renderPage();

    fireEvent.click(await screen.findByLabelText("运行失败"));
    await waitFor(() => expect(settingsUpdate).toHaveBeenCalledTimes(1));
    expect(listener).toHaveBeenCalledTimes(1);
    window.removeEventListener("moon:settings-changed", listener);
  });

  it("渲染通知分区且四个开关默认开启", async () => {
    renderPage();

    const heading = await screen.findByRole("heading", { name: "通知" });
    expect(heading.textContent).toBe("通知");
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

  it("关闭运行失败后自动保存整个设置对象", async () => {
    renderPage();

    fireEvent.click(await screen.findByLabelText("运行失败"));

    await waitFor(() => expect(settingsUpdate).toHaveBeenCalledTimes(1));
    expect(settingsUpdate.mock.calls[0][0].notifyRunFailed).toBe(false);
    expect(settingsUpdate.mock.calls[0][0].notifyDesktopEnabled).toBe(true);
  });
});

describe("SettingsPage Harness binaries", () => {
  it("显示 Moder Core 打包运行时的检测状态", async () => {
    renderPage();

    expect(await screen.findByText("Moder Core")).toBeTruthy();
    expect(screen.getByText("moder-core.exe")).toBeTruthy();
  });
});

describe("SettingsPage 编排", () => {
  it("自动续跑默认开启，关闭后自动保存", async () => {
    renderPage();

    await screen.findByRole("heading", { name: "编排" });
    const checkbox = screen.getByLabelText(
      "自动续跑被中断的任务",
    ) as HTMLInputElement;
    expect(checkbox.checked).toBe(true);

    fireEvent.click(checkbox);
    await waitFor(() => expect(settingsUpdate).toHaveBeenCalledTimes(1));
    expect(settingsUpdate.mock.calls[0][0].autoResumeTasks).toBe(false);
  });
});

describe("SettingsPage 容量单位与预设", () => {
  it("回显无损 K/M，输入上下文与附件后自动保存换算后的整数", async () => {
    renderPage();

    const budget = (await screen.findByLabelText(
      "上下文字符预算",
    )) as HTMLInputElement;
    const budgetPreset = screen.getByLabelText(
      "上下文预算预设",
    ) as HTMLSelectElement;
    const attachment = screen.getByLabelText(
      "单个附件上限",
    ) as HTMLInputElement;
    expect(budget.value).toBe("24K");
    expect(budgetPreset.value).toBe("24000");
    expect(attachment.value).toBe("25M");
    expect(screen.getByText(/当前约 6K tokens/)).toBeTruthy();
    expect(screen.getByText(/当前 25 MB（26,214,400 字节）/)).toBeTruthy();

    fireEvent.change(budget, { target: { value: "128K" } });
    expect(budgetPreset.value).toBe("128000");
    fireEvent.change(attachment, { target: { value: "10M" } });
    expect(screen.getByText(/当前 10 MB（10,485,760 字节）/)).toBeTruthy();

    await waitFor(
      () => expect(settingsUpdate).toHaveBeenCalledTimes(1),
      { timeout: 2_000 },
    );
    const patch = settingsUpdate.mock.calls[0][0];
    expect(patch.contextBudgetChars).toBe(128_000);
    expect(patch.attachmentMaxFileBytes).toBe(10_485_760);
  });

  it("选择常用上下文预设后回填单位写法并自动保存", async () => {
    renderPage();

    const budget = (await screen.findByLabelText(
      "上下文字符预算",
    )) as HTMLInputElement;
    const budgetPreset = screen.getByLabelText(
      "上下文预算预设",
    ) as HTMLSelectElement;
    fireEvent.change(budgetPreset, { target: { value: "64000" } });
    expect(budget.value).toBe("64K");

    await waitFor(
      () => expect(settingsUpdate).toHaveBeenCalledTimes(1),
      { timeout: 2_000 },
    );
    expect(settingsUpdate.mock.calls[0][0].contextBudgetChars).toBe(64_000);
  });
});

describe("SettingsPage 建议下一提示", () => {
  it("开启但未选供应商与模型时提示并阻止保存", async () => {
    renderPage();

    fireEvent.click(await screen.findByLabelText("启用建议下一提示"));

    expect(
      await screen.findByText(
        "开启建议下一提示时必须选择供应商",
        {},
        { timeout: 2_000 },
      ),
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
    fireEvent.change(screen.getByRole("combobox", { name: /^模型/ }), {
      target: { value: "cheap-model" },
    });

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
    fireEvent.click(screen.getByLabelText("运行失败"));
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

describe("SettingsPage 分区导航与搜索", () => {
  const scrollIntoView = vi.fn();

  beforeEach(() => {
    scrollIntoView.mockClear();
    Element.prototype.scrollIntoView = scrollIntoView;
  });

  it("渲染八个分区并标记当前分区", async () => {
    renderPage();

    const nav = await screen.findByRole("navigation", { name: "设置分区" });
    expect(
      within(nav)
        .getAllByRole("button")
        .map((button) => button.textContent),
    ).toEqual(["通用", "外观", "模型", "智能体", "编排", "通知", "数据", "快捷键", "关于"]);

    fireEvent.click(within(nav).getByRole("button", { name: "通知" }));

    expect(
      within(nav).getByRole("button", { name: "通知" }).getAttribute("aria-current"),
    ).toBe("true");
    expect(
      within(nav).getByRole("button", { name: "通用" }).getAttribute("aria-current"),
    ).toBeNull();
    expect(scrollIntoView).toHaveBeenCalled();
  });

  it("关于分区提供诊断页入口", async () => {
    renderPage();

    const link = await screen.findByRole("link", { name: "打开诊断页" });
    expect(link.getAttribute("href")).toBe("/diagnostics");
    const reload = screen.getByRole("button", { name: "重新加载" });
    expect(reload.parentElement).toBe(link.parentElement);
    expect(reload.parentElement?.classList.contains("form-actions")).toBe(true);
  });

  it("搜索字段并点击结果后高亮目标", async () => {
    renderPage();

    const search = (await screen.findByRole("searchbox", {
      name: "搜索设置",
    })) as HTMLInputElement;
    fireEvent.change(search, { target: { value: "theme" } });

    fireEvent.click(
      await screen.findByRole("button", { name: /^主题/ }),
    );

    const target = document.querySelector('[data-settings-field="theme"]');
    expect(target?.classList.contains("is-highlight")).toBe(true);
    expect(scrollIntoView).toHaveBeenCalled();
    expect(search.value).toBe("");
    expect(
      screen.queryByRole("region", { name: "设置搜索结果" }),
    ).toBeNull();
  });

  it("无匹配时显示提示", async () => {
    renderPage();

    const search = await screen.findByRole("searchbox", { name: "搜索设置" });
    fireEvent.change(search, { target: { value: "不存在的设置项" } });

    const region = await screen.findByRole("region", {
      name: "设置搜索结果",
    });
    expect(region.textContent).toContain("没有找到匹配的设置");
    expect(within(region).queryAllByRole("button")).toHaveLength(0);
  });

  it("输入为空时不显示结果面板", async () => {
    renderPage();

    await screen.findByRole("searchbox", { name: "搜索设置" });
    expect(
      screen.queryByRole("region", { name: "设置搜索结果" }),
    ).toBeNull();
  });

  it("点击快捷键搜索结果会高亮对应条目", async () => {
    renderPage();

    const search = await screen.findByRole("searchbox", { name: "搜索设置" });
    fireEvent.change(search, { target: { value: "命令面板" } });
    fireEvent.click(await screen.findByRole("button", { name: /^命令面板/ }));

    const target = document.querySelector(
      '[data-settings-field="commandPalette"]',
    );
    expect(target?.classList.contains("is-highlight")).toBe(true);
    expect(scrollIntoView).toHaveBeenCalled();
  });

  it("点击分区搜索结果会高亮该分区", async () => {
    renderPage();

    const search = await screen.findByRole("searchbox", { name: "搜索设置" });
    fireEvent.change(search, { target: { value: "通知" } });
    const region = await screen.findByRole("region", {
      name: "设置搜索结果",
    });
    fireEvent.click(within(region).getByRole("button", { name: /^通知/ }));

    const section = document.getElementById("settings-section-notifications");
    expect(section?.classList.contains("is-highlight")).toBe(true);
    expect(scrollIntoView).toHaveBeenCalled();
  });

  it("目录中每个字段级条目都有 DOM 定位目标", async () => {
    renderPage();

    await screen.findByRole("searchbox", { name: "搜索设置" });
    const missing = SETTINGS_FIELDS.filter((field) => field.domId === undefined)
      .map((field) => field.id)
      .filter(
        (id) =>
          document.querySelector(`[data-settings-field="${id}"]`) === null,
      );
    expect(missing).toEqual([]);
  });
});

describe("SettingsPage 自动保存状态", () => {
  it("数字字段校验失败时不发起保存", async () => {
    renderPage();

    const rounds = await screen.findByLabelText(/默认讨论轮数/);
    fireEvent.change(rounds, { target: { value: "0" } });

    expect(
      await screen.findByText(
        "讨论轮数必须在 1 到 50 之间",
        {},
        { timeout: 2_000 },
      ),
    ).toBeTruthy();
    expect(settingsUpdate).not.toHaveBeenCalled();
  });

  it("保存成功后分区内短暂显示已保存", async () => {
    renderPage();

    fireEvent.click(await screen.findByLabelText("运行失败"));
    await waitFor(() => expect(settingsUpdate).toHaveBeenCalledTimes(1));

    expect(await screen.findByText("已保存")).toBeTruthy();
    await waitFor(() => expect(screen.queryByText("已保存")).toBeNull(), {
      timeout: 2_500,
    });
  });

  it("保存失败显示错误横幅并保留修改", async () => {
    settingsUpdate.mockRejectedValue(new Error("保存失败"));
    renderPage();

    fireEvent.click(await screen.findByLabelText("运行失败"));

    expect(await screen.findByText("保存失败")).toBeTruthy();
    expect(
      (screen.getByLabelText("运行失败") as HTMLInputElement).checked,
    ).toBe(false);
  });

  it("保存中再次修改会在结束后保存最新值", async () => {
    const releaseRef: { current: ((value: AppSettings) => void) | null } = {
      current: null,
    };
    settingsUpdate.mockImplementation(
      (patch) =>
        new Promise<AppSettings>((resolve) => {
          releaseRef.current = () => resolve({ ...settings, ...patch });
        }),
    );
    renderPage();

    fireEvent.click(await screen.findByLabelText("运行失败"));
    await waitFor(() => expect(settingsUpdate).toHaveBeenCalledTimes(1));
    expect(await screen.findByText("保存中…")).toBeTruthy();

    fireEvent.click(screen.getByLabelText("需要你"));
    // 让第二次修改的 0ms 定时器先登记 pending，再释放第一次保存。
    await new Promise((resolve) => window.setTimeout(resolve, 30));
    releaseRef.current?.({ ...settings, notifyRunFailed: false });

    await waitFor(
      () => expect(settingsUpdate).toHaveBeenCalledTimes(2),
      { timeout: 2_000 },
    );
    releaseRef.current?.({ ...settings, notifyRunFailed: false, notifyNeedsYou: false });

    const lastPatch = settingsUpdate.mock.calls[1][0];
    expect(lastPatch.notifyRunFailed).toBe(false);
    expect(lastPatch.notifyNeedsYou).toBe(false);
  });
});
