// @vitest-environment jsdom
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { THEME_CHANGE_EVENT } from "../useTheme";
import { MermaidDiagram } from "./MermaidDiagram";

const mermaidMock = vi.hoisted(() => ({
  initialize: vi.fn(),
  render: vi.fn(),
}));

vi.mock("mermaid", () => ({
  default: {
    initialize: mermaidMock.initialize,
    render: mermaidMock.render,
  },
}));

beforeEach(() => {
  mermaidMock.initialize.mockReset();
  mermaidMock.render.mockReset();
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  delete document.documentElement.dataset.theme;
});

describe("MermaidDiagram", () => {
  it("先显示载入胶囊，再渲染 SVG", async () => {
    let resolveRender: ((value: { svg: string }) => void) | null = null;
    mermaidMock.render.mockReturnValue(
      new Promise((resolve) => {
        resolveRender = resolve;
      }),
    );

    render(<MermaidDiagram code={"graph TD\nA-->B"} />);

    expect(screen.getByRole("status").textContent).toContain("正在渲染图表");
    await act(async () => {
      resolveRender?.({ svg: '<svg data-testid="diagram"></svg>' });
    });

    const block = document.querySelector(".markdown-mermaid");
    expect(block?.querySelector("svg")).not.toBeNull();
    expect(mermaidMock.initialize).toHaveBeenCalledWith({
      startOnLoad: false,
      securityLevel: "strict",
      theme: "default",
    });
  });

  it.each(["dark", "midnight"])("%s 主题使用 dark 图表", async (appearance) => {
    document.documentElement.dataset.theme = appearance;
    mermaidMock.render.mockResolvedValue({ svg: "<svg></svg>" });

    render(<MermaidDiagram code={"graph TD\nA-->B"} />);
    await waitFor(() => {
      expect(document.querySelector(".markdown-mermaid")).not.toBeNull();
    });

    expect(mermaidMock.initialize).toHaveBeenCalledWith(
      expect.objectContaining({ theme: "dark" }),
    );
  });

  it("渲染失败时显示提示与可复制源码", async () => {
    mermaidMock.render.mockRejectedValue(new Error("bad diagram"));

    render(<MermaidDiagram code={"graph TD\nA-->"} />);

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("图表渲染失败");
    expect(document.querySelector(".markdown-code-block")).not.toBeNull();
    expect(screen.getByRole("button", { name: "复制" })).not.toBeNull();
  });

  it("主题变化事件触发重新渲染", async () => {
    mermaidMock.render.mockResolvedValue({ svg: "<svg></svg>" });

    render(<MermaidDiagram code={"graph TD\nA-->B"} />);
    await waitFor(() => {
      expect(document.querySelector(".markdown-mermaid")).not.toBeNull();
    });

    document.documentElement.dataset.theme = "dark";
    act(() => {
      window.dispatchEvent(new Event(THEME_CHANGE_EVENT));
    });

    await waitFor(() => {
      expect(document.querySelector(".markdown-mermaid")).not.toBeNull();
    });
    expect(mermaidMock.render).toHaveBeenCalledTimes(2);
    expect(mermaidMock.initialize).toHaveBeenLastCalledWith(
      expect.objectContaining({ theme: "dark" }),
    );
  });
});
