// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { InteractionRecord } from "@moon/shared";
import OrphanedInteractionCard, {
  OrphanedInteractionCardView,
} from "./OrphanedInteractionCard";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

function record(
  overrides: Partial<InteractionRecord> = {},
): InteractionRecord {
  return {
    id: 11,
    runId: 7,
    request: {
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
      ],
      expiresAt: 10_000,
    },
    status: "orphaned",
    createdAt: 1_000,
    resolvedAt: 2_000,
    ...overrides,
  };
}

describe("OrphanedInteractionCardView", () => {
  it("渲染标题、原因、详情与两个动作", () => {
    render(
      <OrphanedInteractionCardView
        records={[record()]}
        submitting={{}}
        error={null}
        onRetry={() => {}}
        onAbandon={() => {}}
      />,
    );
    expect(screen.getByText("Bash 请求授权")).toBeTruthy();
    expect(screen.getByText("运行已结束，审批未处理")).toBeTruthy();
    expect(screen.getByText(/风险等级：high/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "重新运行" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "放弃" })).toBeTruthy();
  });

  it("按状态显示不同原因", () => {
    render(
      <OrphanedInteractionCardView
        records={[record({ id: 12, status: "expired" })]}
        submitting={{}}
        error={null}
        onRetry={() => {}}
        onAbandon={() => {}}
      />,
    );
    expect(screen.getByText("审批已超时")).toBeTruthy();
  });

  it("点击动作回传对应记录", () => {
    const onRetry = vi.fn();
    const onAbandon = vi.fn();
    const item = record();
    render(
      <OrphanedInteractionCardView
        records={[item]}
        submitting={{}}
        error={null}
        onRetry={onRetry}
        onAbandon={onAbandon}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "重新运行" }));
    expect(onRetry).toHaveBeenCalledWith(item);
    fireEvent.click(screen.getByRole("button", { name: "放弃" }));
    expect(onAbandon).toHaveBeenCalledWith(item);
  });

  it("提交中禁用两个动作并显示状态", () => {
    render(
      <OrphanedInteractionCardView
        records={[record()]}
        submitting={{ 11: true }}
        error={null}
        onRetry={() => {}}
        onAbandon={() => {}}
      />,
    );
    expect(
      (screen.getByRole("button", { name: "重新运行" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(
      (screen.getByRole("button", { name: "放弃" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(screen.getByRole("status").textContent).toContain("处理中…");
  });

  it("错误提示以 alert 暴露", () => {
    render(
      <OrphanedInteractionCardView
        records={[record()]}
        submitting={{}}
        error="该审批状态已变化，请刷新后重试"
        onRetry={() => {}}
        onAbandon={() => {}}
      />,
    );
    expect(screen.getByRole("alert").textContent).toContain(
      "该审批状态已变化，请刷新后重试",
    );
  });

  it("没有记录时不渲染", () => {
    const { container } = render(
      <OrphanedInteractionCardView
        records={[]}
        submitting={{}}
        error={null}
        onRetry={() => {}}
        onAbandon={() => {}}
      />,
    );
    expect(container.innerHTML).toBe("");
  });
});

describe("OrphanedInteractionCard", () => {
  it("retry 失败显示错误并保留卡片", async () => {
    const onRetry = vi
      .fn()
      .mockRejectedValue(new Error("该审批已处理或不存在"));
    render(
      <OrphanedInteractionCard
        records={[record()]}
        onRetry={onRetry}
        onAbandon={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "重新运行" }));
    await waitFor(() => {
      expect(screen.getByRole("alert").textContent).toContain(
        "该审批已处理或不存在",
      );
    });
    expect(screen.getByText("Bash 请求授权")).toBeTruthy();
    expect(onRetry).toHaveBeenCalledWith(11);
  });

  it("retry 成功后结束提交状态", async () => {
    const onRetry = vi.fn().mockResolvedValue(undefined);
    render(
      <OrphanedInteractionCard
        records={[record()]}
        onRetry={onRetry}
        onAbandon={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "重新运行" }));
    expect(onRetry).toHaveBeenCalledWith(11);
    await waitFor(() => {
      expect(
        (screen.getByRole("button", { name: "重新运行" }) as HTMLButtonElement)
          .disabled,
      ).toBe(false);
    });
  });
});
