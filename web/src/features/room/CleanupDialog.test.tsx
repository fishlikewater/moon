// @vitest-environment jsdom
import { createRef, type ComponentProps } from "react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CleanupDialog } from "./CleanupDialog";

function renderDialog(overrides: Partial<ComponentProps<typeof CleanupDialog>> = {}) {
  const props = {
    keepRecentInput: "10",
    cleaning: false,
    preview: { deleting: 4, keeping: 6, eligible: 10, hidden: 0 },
    previewLoading: false,
    error: null,
    inputRef: createRef<HTMLInputElement>(),
    onKeepRecentChange: vi.fn(),
    onClose: vi.fn(),
    onSubmit: vi.fn(),
    ...overrides,
  };
  render(<CleanupDialog {...props} />);
  return props;
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("CleanupDialog", () => {
  it("输入保留条数时把新值交给页面", () => {
    const props = renderDialog();
    fireEvent.change(screen.getByRole("spinbutton"), {
      target: { value: "25" },
    });
    expect(props.onKeepRecentChange).toHaveBeenCalledWith("25");
  });

  it("预览同时展示删除、保留与隐藏数量", () => {
    renderDialog({
      preview: { deleting: 4, keeping: 6, eligible: 10, hidden: 3 },
    });
    const preview = screen.getByText(/预计清理/);
    expect(preview.textContent).toMatch(
      /预计清理\s*4\s*条，保留\s*6\s*条（共\s*10\s*条纯聊天消息）；另将隐藏\s*3\s*条/,
    );
  });

  it("没有可清理或可隐藏消息时禁止确认", () => {
    renderDialog({
      preview: { deleting: 0, keeping: 10, eligible: 10, hidden: 0 },
    });
    expect(
      (screen.getByRole("button", { name: "确认清理" }) as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("清理中禁用输入与全部按钮，并展示服务端错误", () => {
    renderDialog({ cleaning: true, error: "清理失败" });
    expect((screen.getByRole("spinbutton") as HTMLInputElement).disabled).toBe(true);
    expect((screen.getByRole("button", { name: "关闭" }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole("button", { name: "取消" }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole("button", { name: "清理中…" }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByRole("alert").textContent).toBe("清理失败");
  });

  it("关闭、取消与确认分别触发页面回调", () => {
    const props = renderDialog();
    fireEvent.click(screen.getByRole("button", { name: "关闭" }));
    fireEvent.click(screen.getByRole("button", { name: "取消" }));
    fireEvent.click(screen.getByRole("button", { name: "确认清理" }));
    expect(props.onClose).toHaveBeenCalledTimes(2);
    expect(props.onSubmit).toHaveBeenCalledTimes(1);
  });
});
