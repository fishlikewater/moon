// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { AppSettings } from "@moon/shared";

vi.mock("../api/client", () => ({
  api: {
    settings: { get: vi.fn(), update: vi.fn() },
    harnesses: { binaries: vi.fn() },
    apiProviders: { list: vi.fn() },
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

beforeAll(async () => {
  window.localStorage.setItem("moon.locale", "en");
  vi.resetModules();
  const { api } = await import("../api/client");
  vi.mocked(api.settings.get).mockResolvedValue({ settings });
  vi.mocked(api.harnesses.binaries).mockResolvedValue({
    zcode: { path: "", source: "fallback", exists: false, searched: [] },
    codex: { path: "", source: "fallback", exists: false, searched: [] },
    moder: { path: "", source: "fallback", exists: false, searched: [] },
  });
  vi.mocked(api.apiProviders.list).mockResolvedValue([]);
});

afterAll(() => {
  cleanup();
  window.localStorage.clear();
});

describe("SettingsPage 英文模式", () => {
  it("标题、外观与语言选项使用英文", async () => {
    const { default: SettingsPage } = await import("./SettingsPage");
    render(
      <MemoryRouter>
        <SettingsPage />
      </MemoryRouter>,
    );

    await screen.findByRole("heading", { name: "Settings" });
    screen.getByRole("heading", { name: "Appearance" });
    screen.getByRole("group", { name: "Interface language" });
    screen.getByRole("button", { name: "Chinese" });
    screen.getByRole("button", { name: "English" });
    screen.getByText(
      "The interface language is stored in this browser; the page reloads after switching.",
    );
    screen.getByRole("button", { name: "Reload" });
    expect(screen.queryByRole("button", { name: "Save settings" })).toBeNull();
    expect(screen.queryByText("设置")).toBeNull();
  }, 20_000);
});
