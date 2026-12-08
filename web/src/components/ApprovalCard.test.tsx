// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { InteractionRequest } from "@moon/shared";
import type { PendingInteraction } from "../hooks/useRoomChat";
import { deviceScope } from "../runtime";
import ApprovalCard, { ApprovalCardView } from "./ApprovalCard";

vi.mock("../runtime", () => ({
  deviceScope: vi.fn(() => null),
}));

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.mocked(deviceScope).mockReturnValue(null);
});

function request(
  overrides: Partial<InteractionRequest> = {},
): InteractionRequest {
  return {
    id: "perm-1",
    kind: "permission",
    title: "Bash 请求授权",
    detail: "风险等级：high\n原因：需要执行命令",
    options: [
      {
        id: "allow_once",
        label: "允许一次",
        description: null,
        kind: "allow_once",
      },
      { id: "deny", label: "拒绝", description: null, kind: "deny" },
    ],
    expiresAt: 10_000,
    ...overrides,
  };
}

function pending(
  overrides: Partial<InteractionRequest> = {},
  runId = 7,
): PendingInteraction {
  return { runId, request: request(overrides) };
}

describe("ApprovalCardView", () => {
  it("渲染标题、详情、选项与剩余时间", () => {
    render(
      <ApprovalCardView
        pending={[pending()]}
        now={8_000}
        submitting={{}}
        submitted={{}}
        onSelect={() => {}}
        error={null}
      />,
    );
    expect(screen.getByText("Bash 请求授权")).toBeTruthy();
    expect(screen.getByText(/风险等级：high/)).toBeTruthy();
    expect(screen.getByText("剩余 2 秒")).toBeTruthy();
    expect(screen.getByRole("button", { name: "允许一次" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "拒绝" })).toBeTruthy();
  });

  it("点击选项回传交互 id 与选项 id", () => {
    const onSelect = vi.fn();
    render(
      <ApprovalCardView
        pending={[pending()]}
        now={8_000}
        submitting={{}}
        submitted={{}}
        onSelect={onSelect}
        error={null}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "允许一次" }));
    expect(onSelect).toHaveBeenCalledWith("perm-1", "allow_once", "允许一次");
  });

  it("过期后禁用选项且不自动提交", () => {
    const onSelect = vi.fn();
    render(
      <ApprovalCardView
        pending={[pending()]}
        now={10_001}
        submitting={{}}
        submitted={{}}
        onSelect={onSelect}
        error={null}
      />,
    );
    expect(screen.getByText("已超时，将按拒绝处理")).toBeTruthy();
    const allow = screen.getByRole("button", {
      name: "允许一次",
    }) as HTMLButtonElement;
    expect(allow.disabled).toBe(true);
    fireEvent.click(allow);
    expect(onSelect).not.toHaveBeenCalled();
  });

  it("提交中禁用全部选项并显示状态", () => {
    render(
      <ApprovalCardView
        pending={[pending()]}
        now={8_000}
        submitting={{ "perm-1": true }}
        submitted={{}}
        onSelect={() => {}}
        error={null}
      />,
    );
    const buttons = screen.getAllByRole("button") as HTMLButtonElement[];
    expect(buttons.every((button) => button.disabled)).toBe(true);
    expect(screen.getByRole("status").textContent).toContain("提交中");
  });

  it("已提交时禁用选项并显示所选结果", () => {
    render(
      <ApprovalCardView
        pending={[pending()]}
        now={8_000}
        submitting={{}}
        submitted={{ "perm-1": "允许一次" }}
        onSelect={() => {}}
        error={null}
      />,
    );
    const status = screen.getByRole("status").textContent ?? "";
    expect(status).toContain("已提交：允许一次");
    expect(
      (screen.getByRole("button", { name: "允许一次" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
  });

  it("错误提示以 alert 暴露", () => {
    render(
      <ApprovalCardView
        pending={[pending()]}
        now={8_000}
        submitting={{}}
        submitted={{}}
        onSelect={() => {}}
        error="审批提交失败"
      />,
    );
    expect(screen.getByRole("alert").textContent).toContain("审批提交失败");
  });

  it("没有待审批时不渲染", () => {
    const { container } = render(
      <ApprovalCardView
        pending={[]}
        now={8_000}
        submitting={{}}
        submitted={{}}
        onSelect={() => {}}
        error={null}
      />,
    );
    expect(container.innerHTML).toBe("");
  });

  it("只读设备禁用全部选项并提示", () => {
    render(
      <ApprovalCardView
        pending={[pending()]}
        now={8_000}
        submitting={{}}
        submitted={{}}
        readOnly
        onSelect={() => {}}
        error={null}
      />,
    );

    expect(
      (screen.getByRole("button", { name: "允许一次" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(
      (screen.getByRole("button", { name: "拒绝" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(screen.getByRole("status").textContent).toBe("只读设备无法操作");
  });
});

describe("ApprovalCard", () => {
  it("提交失败显示错误并保留卡片", async () => {
    const onSelect = vi
      .fn()
      .mockRejectedValue(new Error("网络中断，请重试"));
    render(
      <ApprovalCard
        pending={[pending({ expiresAt: Date.now() + 60_000 })]}
        onSelect={onSelect}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "允许一次" }));
    await waitFor(() => {
      expect(screen.getByRole("alert").textContent).toContain(
        "网络中断，请重试",
      );
    });
    expect(
      (screen.getByRole("button", { name: "允许一次" }) as HTMLButtonElement)
        .disabled,
    ).toBe(false);
  });

  it("提交成功后结束提交状态", async () => {
    const onSelect = vi.fn().mockResolvedValue(undefined);
    render(
      <ApprovalCard
        pending={[pending({ expiresAt: Date.now() + 60_000 })]}
        onSelect={onSelect}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "拒绝" }));
    expect(onSelect).toHaveBeenCalledWith("perm-1", "deny");
    await waitFor(() => {
      expect(screen.getByRole("status").textContent).toContain(
        "已提交：拒绝",
      );
    });
    expect(
      (screen.getByRole("button", { name: "拒绝" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
  });

  it("只读设备容器的选项不可提交", () => {
    vi.mocked(deviceScope).mockReturnValue("read_only");
    render(
      <ApprovalCard
        pending={[pending({ expiresAt: Date.now() + 60_000 })]}
        onSelect={vi.fn()}
      />,
    );

    expect(
      (screen.getByRole("button", { name: "允许一次" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(screen.getByRole("status").textContent).toBe("只读设备无法操作");
  });
});
