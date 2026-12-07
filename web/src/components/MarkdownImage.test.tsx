// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { MarkdownImage } from "./MarkdownImage";

afterEach(() => {
  cleanup();
});

function setClientHeight(image: HTMLElement, height: number): void {
  Object.defineProperty(image, "clientHeight", {
    value: height,
    configurable: true,
  });
}

describe("MarkdownImage", () => {
  it("固定 lazy 与 no-referrer 隐私属性", () => {
    render(<MarkdownImage src="https://example.com/a.png" alt="图" />);

    const image = screen.getByRole("img", { name: "图" });
    expect(image.getAttribute("loading")).toBe("lazy");
    expect(image.getAttribute("referrerpolicy")).toBe("no-referrer");
  });

  it("大图加载后折叠，可展开并收起", () => {
    const { container } = render(
      <MarkdownImage src="https://example.com/a.png" alt="大图" />,
    );
    const image = screen.getByRole("img", { name: "大图" });
    setClientHeight(image, 800);
    fireEvent.load(image);

    expect(
      container.querySelector(".markdown-image-viewport.is-collapsed"),
    ).not.toBeNull();

    const expand = screen.getByRole("button", { name: "展开大图" });
    expect(expand.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(expand);

    expect(
      container.querySelector(".markdown-image-viewport.is-collapsed"),
    ).toBeNull();
    const collapse = screen.getByRole("button", { name: "收起大图" });
    expect(collapse.getAttribute("aria-expanded")).toBe("true");

    fireEvent.click(collapse);
    expect(
      container.querySelector(".markdown-image-viewport.is-collapsed"),
    ).not.toBeNull();
    expect(screen.getByRole("button", { name: "展开大图" })).not.toBeNull();
  });

  it("小图不显示折叠按钮", () => {
    render(<MarkdownImage src="https://example.com/small.png" alt="小图" />);
    const image = screen.getByRole("img", { name: "小图" });
    setClientHeight(image, 200);
    fireEvent.load(image);

    expect(screen.queryByRole("button")).toBeNull();
  });
});
