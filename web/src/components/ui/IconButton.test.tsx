// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { IconButton } from "./IconButton";

afterEach(cleanup);

describe("IconButton", () => {
  it("uses label as accessible name and title", () => {
    render(<IconButton label="关闭">×</IconButton>);

    const button = screen.getByRole("button", {
      name: "关闭",
    }) as HTMLButtonElement;
    expect(button.getAttribute("aria-label")).toBe("关闭");
    expect(button.getAttribute("title")).toBe("关闭");
    expect(button.className).toBe("btn btn-ghost btn-icon");
  });

  it("fires onClick", () => {
    const onClick = vi.fn();
    render(
      <IconButton label="删除" onClick={onClick}>
        ×
      </IconButton>,
    );

    fireEvent.click(screen.getByRole("button", { name: "删除" }));
    expect(onClick).toHaveBeenCalledTimes(1);
  });
});
