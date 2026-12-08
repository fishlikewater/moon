// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PairingResponse } from "@moon/shared";
import { api, errorMessage } from "../api/client";
import {
  clearDeviceToken,
  deviceInfo,
  deviceToken,
  setDeviceSession,
} from "../runtime";
import PairingPage from "./PairingPage";

vi.mock("../api/client", () => ({
  api: {
    remote: {
      pair: vi.fn(),
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

vi.mock("../runtime", () => ({
  deviceToken: vi.fn(),
  deviceInfo: vi.fn(),
  setDeviceSession: vi.fn(),
  clearDeviceToken: vi.fn(),
}));

function response(): PairingResponse {
  return {
    token: "device-token",
    device: {
      id: 1,
      name: "手机",
      scope: "operable",
      createdAt: 1,
      lastSeenAt: null,
      revokedAt: null,
    },
  };
}

function renderPage() {
  return render(
    <MemoryRouter initialEntries={["/pair"]}>
      <Routes>
        <Route path="/pair" element={<PairingPage />} />
        <Route path="/" element={<div>已进入首页</div>} />
      </Routes>
    </MemoryRouter>,
  );
}

function fillForm() {
  fireEvent.change(screen.getByPlaceholderText("例如：客厅平板"), {
    target: { value: "手机" },
  });
  fireEvent.change(screen.getByPlaceholderText("6 位数字"), {
    target: { value: "123456" },
  });
}

describe("PairingPage", () => {
  beforeEach(() => {
    vi.mocked(api.remote.pair).mockReset();
    vi.mocked(deviceToken).mockReturnValue(null);
    vi.mocked(deviceInfo).mockReturnValue(null);
    vi.mocked(setDeviceSession).mockReset();
    vi.mocked(clearDeviceToken).mockReset();
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("配对成功后保存令牌与设备摘要并进入应用", async () => {
    vi.mocked(api.remote.pair).mockResolvedValue(response());

    renderPage();
    fillForm();
    fireEvent.click(screen.getByRole("button", { name: "配对" }));

    await waitFor(() =>
      expect(api.remote.pair).toHaveBeenCalledWith("123456", "手机"),
    );
    expect(setDeviceSession).toHaveBeenCalledWith(
      "device-token",
      response().device,
    );
    expect(await screen.findByText("已进入首页")).toBeTruthy();
  });

  it("配对失败展示错误且不保存令牌", async () => {
    vi.mocked(api.remote.pair).mockRejectedValue(
      new Error("配对码无效或已过期"),
    );

    renderPage();
    fillForm();
    fireEvent.click(screen.getByRole("button", { name: "配对" }));

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe("配对码无效或已过期");
    expect(setDeviceSession).not.toHaveBeenCalled();
    expect(screen.queryByText("已进入首页")).toBeNull();
    // 失败后仍停留在配对表单。
    expect(screen.getByRole("button", { name: "配对" })).toBeTruthy();
  });

  it("已配对时显示设备名与权限，退出后回到表单", async () => {
    vi.mocked(deviceToken).mockReturnValue("device-token");
    vi.mocked(deviceInfo).mockReturnValue({
      name: "客厅平板",
      scope: "read_only",
      pairedAt: 1,
    });

    renderPage();
    expect(screen.getByText("此浏览器已配对")).toBeTruthy();
    expect(screen.getByText(/客厅平板/)).toBeTruthy();
    expect(screen.getByText(/只读/)).toBeTruthy();
    expect(
      screen.getByText(/关闭浏览器后仍保持登录/),
    ).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "退出配对" }));
    expect(clearDeviceToken).toHaveBeenCalledTimes(1);
    expect(await screen.findByRole("button", { name: "配对" })).toBeTruthy();
  });

  it("摘要缺失时已配对视图仍可进入与退出", () => {
    vi.mocked(deviceToken).mockReturnValue("device-token");

    renderPage();
    expect(screen.getByText("设备令牌已保存在此浏览器。")).toBeTruthy();
    expect(screen.getByRole("button", { name: "进入 Moon" })).toBeTruthy();
  });

  it("配对码只接受六位数字", () => {
    renderPage();
    const input = screen.getByPlaceholderText("6 位数字");
    fireEvent.change(input, { target: { value: "12a34-567" } });
    expect((input as HTMLInputElement).value).toBe("123456");
    expect(
      (screen.getByRole("button", { name: "配对" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
  });
});
