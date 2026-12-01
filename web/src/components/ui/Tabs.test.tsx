// @vitest-environment jsdom
import { useState } from "react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { Tabs } from "./Tabs";

afterEach(cleanup);

function Harness() {
  const [active, setActive] = useState("one");
  return (
    <Tabs
      items={[
        { id: "one", label: "一" },
        { id: "two", label: "二", count: 3 },
      ]}
      activeId={active}
      onChange={setActive}
      ariaLabel="视图"
    >
      内容 {active}
    </Tabs>
  );
}

describe("Tabs", () => {
  it("marks the active tab and links the panel", () => {
    render(<Harness />);

    const one = screen.getByRole("tab", { name: "一" });
    const two = screen.getByRole("tab", { name: /二/ });
    expect(one.getAttribute("aria-selected")).toBe("true");
    expect(one.tabIndex).toBe(0);
    expect(two.getAttribute("aria-selected")).toBe("false");
    expect(two.tabIndex).toBe(-1);
    expect(one.getAttribute("aria-controls")).toBe("one-panel");
    expect(two.getAttribute("aria-controls")).toBeNull();
    expect(screen.getByRole("tabpanel").textContent).toContain("内容 one");
    expect(screen.getByRole("tabpanel").getAttribute("aria-labelledby")).toBe(
      "one",
    );
    expect(screen.getByText("3").className).toBe("tab-count");
  });

  it("switches tabs on click", () => {
    render(<Harness />);

    fireEvent.click(screen.getByRole("tab", { name: /二/ }));

    expect(
      screen.getByRole("tab", { name: /二/ }).getAttribute("aria-selected"),
    ).toBe("true");
    expect(screen.getByRole("tabpanel").textContent).toContain("内容 two");
    expect(
      screen.getByRole("tabpanel").getAttribute("aria-labelledby"),
    ).toBe("two");
  });

  it("supports arrow, Home and End keys", () => {
    render(<Harness />);
    const tablist = screen.getByRole("tablist");

    screen.getByRole("tab", { name: "一" }).focus();
    fireEvent.keyDown(tablist, { key: "ArrowRight" });
    expect(
      document.activeElement,
    ).toBe(screen.getByRole("tab", { name: /二/ }));
    expect(
      screen.getByRole("tab", { name: /二/ }).getAttribute("aria-selected"),
    ).toBe("true");

    fireEvent.keyDown(tablist, { key: "ArrowLeft" });
    expect(document.activeElement).toBe(
      screen.getByRole("tab", { name: "一" }),
    );
    expect(
      screen.getByRole("tab", { name: "一" }).getAttribute("aria-selected"),
    ).toBe("true");

    fireEvent.keyDown(tablist, { key: "Home" });
    expect(document.activeElement).toBe(
      screen.getByRole("tab", { name: "一" }),
    );
    expect(
      screen.getByRole("tab", { name: "一" }).getAttribute("aria-selected"),
    ).toBe("true");

    fireEvent.keyDown(tablist, { key: "End" });
    expect(
      document.activeElement,
    ).toBe(screen.getByRole("tab", { name: /二/ }));
  });
});
