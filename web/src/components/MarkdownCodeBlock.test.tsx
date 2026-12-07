// @vitest-environment jsdom
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MarkdownCodeBlock } from "./MarkdownCodeBlock";

const writeText = vi.fn();

beforeEach(() => {
  writeText.mockReset();
  Object.defineProperty(navigator, "clipboard", {
    value: { writeText },
    configurable: true,
  });
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  Reflect.deleteProperty(navigator, "clipboard");
});

describe("MarkdownCodeBlock", () => {
  it("显示归一语言标签与高亮 token", () => {
    const { container } = render(
      <MarkdownCodeBlock code="const value: number = 1;" language="ts" />,
    );

    expect(container.querySelector(".markdown-code-language")?.textContent).toBe(
      "typescript",
    );
    expect(container.querySelector(".hljs-keyword")).not.toBeNull();
    expect(container.querySelector("code")?.className).toBe(
      "hljs language-typescript",
    );
  });

  it("复制原文并显示已复制，1.5 秒后复位", async () => {
    vi.useFakeTimers();
    writeText.mockResolvedValue(undefined);

    render(<MarkdownCodeBlock code="const a = 1;" language="ts" />);
    fireEvent.click(screen.getByRole("button", { name: "复制" }));

    await act(async () => {
      await Promise.resolve();
    });

    expect(writeText).toHaveBeenCalledWith("const a = 1;");
    expect(screen.getByRole("button").textContent).toBe("已复制");

    act(() => {
      vi.advanceTimersByTime(1500);
    });
    expect(screen.getByRole("button").textContent).toBe("复制");
  });

  it("复制失败显示复制失败", async () => {
    writeText.mockRejectedValue(new Error("denied"));

    render(<MarkdownCodeBlock code="x = 1" language="" />);
    fireEvent.click(screen.getByRole("button", { name: "复制" }));

    await screen.findByText("复制失败");
  });

  it("未知语言只显示转义文本", () => {
    const { container } = render(
      <MarkdownCodeBlock
        code={"<script>alert(1)</script>"}
        language="foo"
      />,
    );

    expect(container.querySelector(".markdown-code-language")?.textContent).toBe(
      "代码",
    );
    const code = container.querySelector("code");
    expect(code?.textContent).toBe("<script>alert(1)</script>");
    expect(code?.querySelector("script")).toBeNull();
  });
});
