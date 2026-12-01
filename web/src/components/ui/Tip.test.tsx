// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { Tip } from "./Tip";

afterEach(cleanup);

function renderTip() {
  render(
    <Tip label="提示内容">
      <button>触发</button>
    </Tip>,
  );
  const trigger = screen.getByRole("button", { name: "触发" });
  const anchor = trigger.parentElement as HTMLElement;
  return { trigger, anchor };
}

describe("Tip", () => {
  it("shows on focus and links the trigger", () => {
    const { trigger } = renderTip();
    expect(screen.queryByRole("tooltip")).toBeNull();

    fireEvent.focus(trigger);

    const tooltip = screen.getByRole("tooltip");
    expect(tooltip.textContent).toBe("提示内容");
    expect(trigger.getAttribute("aria-describedby")).toBe(tooltip.id);

    fireEvent.blur(trigger);
    expect(screen.queryByRole("tooltip")).toBeNull();
    expect(trigger.getAttribute("aria-describedby")).toBeNull();
  });

  it("shows on hover and hides on leave", () => {
    const { anchor } = renderTip();

    fireEvent.mouseEnter(anchor);
    expect(screen.getByRole("tooltip")).toBeTruthy();

    fireEvent.mouseLeave(anchor);
    expect(screen.queryByRole("tooltip")).toBeNull();
  });

  it("hides on Escape", () => {
    const { trigger } = renderTip();
    fireEvent.focus(trigger);

    fireEvent.keyDown(trigger, { key: "Escape" });

    expect(screen.queryByRole("tooltip")).toBeNull();
  });
});
