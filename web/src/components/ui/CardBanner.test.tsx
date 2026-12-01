// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Banner } from "./Banner";
import { Card } from "./Card";

afterEach(cleanup);

describe("Card", () => {
  it("renders title, actions and children", () => {
    render(
      <Card title="卡片标题" actions={<button>操作</button>}>
        内容
      </Card>,
    );

    const title = screen.getByRole("heading", { name: "卡片标题" });
    expect(title).toBeTruthy();
    expect(title.closest(".card")).toBeTruthy();
    expect(screen.getByRole("button", { name: "操作" })).toBeTruthy();
    expect(screen.getByText("内容")).toBeTruthy();
  });
});

describe("Banner", () => {
  it.each(["info", "success", "warning", "error"] as const)(
    "renders %s tone",
    (tone) => {
      render(<Banner tone={tone}>提示</Banner>);

      const banner = screen.getByText("提示").closest(".banner");
      expect(banner).not.toBeNull();
      expect(banner?.className).toContain(`banner-${tone}`);
      expect(banner?.getAttribute("role")).toBe(
        tone === "error" ? "alert" : "status",
      );
    },
  );

  it("calls onDismiss from the close button", () => {
    const onDismiss = vi.fn();
    render(<Banner onDismiss={onDismiss}>提示</Banner>);

    fireEvent.click(screen.getByRole("button", { name: "关闭" }));
    expect(onDismiss).toHaveBeenCalledTimes(1);
  });

  it("renders an action", () => {
    render(<Banner action={<button>重试</button>}>提示</Banner>);

    expect(screen.getByRole("button", { name: "重试" })).toBeTruthy();
  });
});
