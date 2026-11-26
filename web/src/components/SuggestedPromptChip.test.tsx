// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { RoomSuggestion } from "@moon/shared";
import { SuggestedPromptChip } from "./SuggestedPromptChip";

afterEach(() => {
  cleanup();
});

function suggestion(text = "补充一条回归测试"): RoomSuggestion {
  return { roomId: 3, runId: 9, text, createdAt: 1_000 };
}

describe("SuggestedPromptChip", () => {
  it("点击建议文本把内容交给调用方填入", () => {
    const onUse = vi.fn();
    render(
      <SuggestedPromptChip
        suggestion={suggestion()}
        onUse={onUse}
        onDismiss={() => {}}
      />,
    );

    expect(screen.getByText("建议")).toBeTruthy();
    fireEvent.click(screen.getByText("补充一条回归测试"));
    expect(onUse).toHaveBeenCalledWith("补充一条回归测试");
  });

  it("关闭按钮触发 onDismiss", () => {
    const onDismiss = vi.fn();
    render(
      <SuggestedPromptChip
        suggestion={suggestion()}
        onUse={() => {}}
        onDismiss={onDismiss}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "关闭建议" }));
    expect(onDismiss).toHaveBeenCalledTimes(1);
  });

  it("禁用时两个按钮都不可点", () => {
    const onUse = vi.fn();
    const onDismiss = vi.fn();
    render(
      <SuggestedPromptChip
        suggestion={suggestion()}
        disabled
        onUse={onUse}
        onDismiss={onDismiss}
      />,
    );

    fireEvent.click(screen.getByText("补充一条回归测试"));
    fireEvent.click(screen.getByRole("button", { name: "关闭建议" }));
    expect(onUse).not.toHaveBeenCalled();
    expect(onDismiss).not.toHaveBeenCalled();
  });
});
