// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Button } from "./Button";

afterEach(cleanup);

describe("Button", () => {
  it("defaults to type=button and composes variant/size classes", () => {
    render(
      <Button variant="primary" size="sm" className="extra">
        保存
      </Button>,
    );

    const button = screen.getByRole("button", {
      name: "保存",
    }) as HTMLButtonElement;
    expect(button.type).toBe("button");
    expect(button.className).toBe("btn btn-primary btn-sm extra");
  });

  it("keeps an explicit submit type", () => {
    render(<Button type="submit">提交</Button>);

    expect(
      (screen.getByRole("button", { name: "提交" }) as HTMLButtonElement).type,
    ).toBe("submit");
  });

  it("does not fire onClick when disabled", () => {
    const onClick = vi.fn();
    render(
      <Button disabled onClick={onClick}>
        保存
      </Button>,
    );

    fireEvent.click(screen.getByRole("button", { name: "保存" }));
    expect(onClick).not.toHaveBeenCalled();
  });
});
