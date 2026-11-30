// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CustomHarness } from "@moon/shared";

vi.mock("../api/client", () => ({
  api: {
    customHarnesses: {
      login: vi.fn(),
      authenticate: vi.fn(),
    },
  },
  errorMessage: (error: unknown) =>
    error instanceof Error ? error.message : String(error),
}));

import { api } from "../api/client";
import { AcpAuthGuide } from "./AcpAuthGuide";

const loginMock = vi.mocked(api.customHarnesses.login);
const authenticateMock = vi.mocked(api.customHarnesses.authenticate);

const harness: Pick<CustomHarness, "id" | "name" | "authMethods"> = {
  id: 7,
  name: "Qoder CLI",
  authMethods: [
    {
      id: "qodercli-login",
      name: "Use qodercli login",
      kind: "agent",
      description: "Sign in from qodercli first.",
      args: [],
      env: {},
      loginCommand: "npx.cmd -y @qoder-ai/qodercli@1.1.98 login",
    },
    {
      id: "custom-login",
      name: "Custom login",
      kind: "agent",
      description: null,
      args: [],
      env: {},
      loginCommand: null,
    },
  ],
};

const writeText = vi.fn();

beforeEach(() => {
  writeText.mockReset();
  writeText.mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", {
    value: { writeText },
    configurable: true,
  });
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("AcpAuthGuide", () => {
  it("展示认证方式与描述，复制按钮写入完整登录命令", async () => {
    render(
      <AcpAuthGuide
        harness={harness}
        onRetryProbe={() => {}}
        onAuthenticated={() => {}}
      />,
    );

    expect(screen.getByText("Use qodercli login")).toBeTruthy();
    expect(screen.getByText("Sign in from qodercli first.")).toBeTruthy();
    expect(
      screen.getByText("npx.cmd -y @qoder-ai/qodercli@1.1.98 login"),
    ).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "复制登录命令" }));
    await waitFor(() => {
      expect(writeText).toHaveBeenCalledWith(
        "npx.cmd -y @qoder-ai/qodercli@1.1.98 login",
      );
    });
    expect(screen.getByRole("button", { name: "已复制" })).toBeTruthy();
  });

  it("打开终端调用 login 并提示完成后重测", async () => {
    loginMock.mockResolvedValue({ pid: 123, command: "npx.cmd login" });
    render(
      <AcpAuthGuide
        harness={harness}
        onRetryProbe={() => {}}
        onAuthenticated={() => {}}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "打开终端登录" }));
    await waitFor(() => {
      expect(loginMock).toHaveBeenCalledWith(7, "qodercli-login");
    });
    expect(await screen.findByText(/已打开终端窗口/)).toBeTruthy();
  });

  it("登录中禁用按钮并显示进行中", async () => {
    let resolveLogin!: (value: { pid: number; command: string }) => void;
    loginMock.mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveLogin = resolve;
        }),
    );
    render(
      <AcpAuthGuide
        harness={harness}
        onRetryProbe={() => {}}
        onAuthenticated={() => {}}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "打开终端登录" }));
    const pending = screen.getByRole("button", { name: "正在打开…" });
    expect((pending as HTMLButtonElement).disabled).toBe(true);
    expect(
      (screen.getAllByRole("button", { name: "尝试自动登录" })[0] as HTMLButtonElement)
        .disabled,
    ).toBe(true);

    resolveLogin?.({ pid: 1, command: "cmd" });
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "打开终端登录" })).toBeTruthy();
    });
  });

  it("自动登录成功后调用刷新回调", async () => {
    authenticateMock.mockResolvedValue({
      models: [],
      modes: [],
      configOptions: [],
      currentModelId: null,
      currentModeId: null,
      loadSession: false,
      nativeSystemPrompt: false,
      authMethods: [],
      probedAt: 1,
    });
    const onAuthenticated = vi.fn();
    render(
      <AcpAuthGuide
        harness={harness}
        onRetryProbe={() => {}}
        onAuthenticated={onAuthenticated}
      />,
    );

    fireEvent.click(screen.getAllByRole("button", { name: "尝试自动登录" })[0]);
    await waitFor(() => {
      expect(authenticateMock).toHaveBeenCalledWith(7, "qodercli-login");
      expect(onAuthenticated).toHaveBeenCalledTimes(1);
    });
  });

  it("自动登录失败显示错误且保留终端登录入口", async () => {
    authenticateMock.mockRejectedValue(
      new Error("客户端登录未在 1 秒内完成，请改为终端登录"),
    );
    render(
      <AcpAuthGuide
        harness={harness}
        onRetryProbe={() => {}}
        onAuthenticated={() => {}}
      />,
    );

    fireEvent.click(screen.getAllByRole("button", { name: "尝试自动登录" })[0]);
    await waitFor(() => {
      expect(screen.getByRole("alert").textContent).toContain("改为终端登录");
    });
    expect(
      (screen.getByRole("button", { name: "打开终端登录" }) as HTMLButtonElement)
        .disabled,
    ).toBe(false);
  });

  it("没有可派生命令的方式不渲染终端按钮；重测回调可触发", () => {
    const onRetryProbe = vi.fn();
    render(
      <AcpAuthGuide
        harness={harness}
        onRetryProbe={onRetryProbe}
        onAuthenticated={() => {}}
      />,
    );

    expect(screen.getAllByRole("button", { name: "打开终端登录" })).toHaveLength(
      1,
    );
    fireEvent.click(screen.getByRole("button", { name: "我已登录，重新检测" }));
    expect(onRetryProbe).toHaveBeenCalledTimes(1);
  });
});
