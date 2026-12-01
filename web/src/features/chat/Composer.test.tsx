// @vitest-environment jsdom
import { createRef } from "react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RoomSuggestion } from "@moon/shared";
import { Composer, type ComposerProps } from "./Composer";

function baseProps(overrides: Partial<ComposerProps> = {}): ComposerProps {
  return {
    agentName: "小助手",
    draft: "直聊内容",
    onChange: () => {},
    onKeyDown: () => {},
    onPaste: () => {},
    onSubmit: vi.fn(),
    onDrop: () => {},
    pendingAttachments: [],
    onPickFiles: () => {},
    onRemoveAttachment: () => {},
    suggestion: null,
    onUseSuggestion: () => {},
    onDismissSuggestion: () => {},
    sending: false,
    uploading: false,
    canSend: true,
    textareaRef: createRef<HTMLTextAreaElement>(),
    ...overrides,
  };
}

function renderComposer(overrides: Partial<ComposerProps> = {}): {
  onSubmit: ReturnType<typeof vi.fn>;
  props: ComposerProps;
} {
  const props = baseProps(overrides);
  render(<Composer {...props} />);
  return { onSubmit: props.onSubmit as ReturnType<typeof vi.fn>, props };
}

beforeEach(() => {
  vi.spyOn(HTMLFormElement.prototype, "requestSubmit").mockImplementation(
    function (this: HTMLFormElement) {
      this.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    },
  );
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("Composer", () => {
  it("Enter 提交表单，Shift+Enter 与输入法组合不提交", () => {
    const { onSubmit } = renderComposer();
    const textarea = screen.getByRole("textbox");

    fireEvent.keyDown(textarea, { key: "Enter" });
    expect(onSubmit).toHaveBeenCalledTimes(1);

    fireEvent.keyDown(textarea, { key: "Enter", shiftKey: true });
    expect(onSubmit).toHaveBeenCalledTimes(1);

    const composing = new KeyboardEvent("keydown", {
      key: "Enter",
      bubbles: true,
      cancelable: true,
    });
    Object.defineProperty(composing, "isComposing", { value: true });
    textarea.dispatchEvent(composing);
    expect(onSubmit).toHaveBeenCalledTimes(1);
  });

  it("页面历史键 preventDefault 后不再触发发送", () => {
    const onSubmit = vi.fn();
    renderComposer({
      onSubmit,
      onKeyDown: (event) => event.preventDefault(),
    });

    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
    expect(onSubmit).not.toHaveBeenCalled();
  });

  it("附件可移除，建议条可填入或关闭", () => {
    const onRemoveAttachment = vi.fn();
    const onUseSuggestion = vi.fn();
    const onDismissSuggestion = vi.fn();
    const suggestion: RoomSuggestion = {
      roomId: 20,
      runId: 41,
      text: "整理今天的要点",
      createdAt: 1,
    };
    renderComposer({
      pendingAttachments: [
        {
          key: "a",
          file: new File(["x"], "报告.txt", { type: "text/plain" }),
          previewUrl: null,
        },
      ],
      suggestion,
      onRemoveAttachment,
      onUseSuggestion,
      onDismissSuggestion,
    });

    fireEvent.click(screen.getByRole("button", { name: "移除附件 报告.txt" }));
    expect(onRemoveAttachment).toHaveBeenCalledWith("a");

    fireEvent.click(screen.getByText("整理今天的要点"));
    expect(onUseSuggestion).toHaveBeenCalledWith("整理今天的要点");

    fireEvent.click(screen.getByRole("button", { name: "关闭建议" }));
    expect(onDismissSuggestion).toHaveBeenCalledTimes(1);
  });

  it("发送中或不可发送时禁用输入与提交", () => {
    renderComposer({ sending: true, uploading: true, canSend: false });

    expect(
      (screen.getByRole("textbox") as HTMLTextAreaElement).disabled,
    ).toBe(true);
    expect(
      (screen.getByRole("button", { name: "上传中" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(
      (screen.getByRole("button", { name: "添加附件" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
  });
});
