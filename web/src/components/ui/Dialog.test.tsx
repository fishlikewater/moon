// @vitest-environment jsdom
import { useState } from "react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Dialog } from "./Dialog";

afterEach(() => {
  cleanup();
  document.body.style.overflow = "";
});

function Harness({ onClose = () => {} }: { onClose?: () => void }) {
  const [open, setOpen] = useState(false);
  const close = () => {
    setOpen(false);
    onClose();
  };

  return (
    <>
      <button onClick={() => setOpen(true)}>打开</button>
      <Dialog
        open={open}
        title="测试对话框"
        onClose={close}
        footer={<button>确认</button>}
      >
        <button>内部操作</button>
      </Dialog>
    </>
  );
}

function openDialog() {
  fireEvent.click(screen.getByRole("button", { name: "打开" }));
}

describe("Dialog", () => {
  it("renders title, children and footer with modal semantics", () => {
    render(<Harness />);
    openDialog();

    const dialog = screen.getByRole("dialog");
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    expect(
      screen.getByRole("heading", { name: "测试对话框" }),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: "内部操作" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "确认" })).toBeTruthy();
    expect(document.activeElement).toBe(
      screen.getByRole("button", { name: "关闭" }),
    );
  });

  it("closes on Escape and restores focus and scroll", () => {
    render(<Harness />);
    const trigger = screen.getByRole("button", { name: "打开" });
    trigger.focus();
    fireEvent.click(trigger);

    expect(document.body.style.overflow).toBe("hidden");
    fireEvent.keyDown(window, { key: "Escape" });

    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(trigger);
    expect(document.body.style.overflow).toBe("");
  });

  it("closes when the backdrop is pressed", () => {
    const onClose = vi.fn();
    render(<Harness onClose={onClose} />);
    openDialog();

    const dialog = screen.getByRole("dialog");
    fireEvent.mouseDown(dialog.parentElement as HTMLElement);

    expect(onClose).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("keeps the base panel class when a custom panel class is provided", () => {
    render(
      <Dialog
        open
        title="抽屉"
        panelClassName="room-settings-drawer"
        onClose={() => {}}
      >
        <button>内部操作</button>
      </Dialog>,
    );

    const dialog = screen.getByRole("dialog");
    expect(dialog.classList.contains("modal-card")).toBe(true);
    expect(dialog.classList.contains("room-settings-drawer")).toBe(true);
  });

  it("traps Tab between the first and last focusable", () => {
    render(<Harness />);
    openDialog();

    const close = screen.getByRole("button", { name: "关闭" });
    const confirm = screen.getByRole("button", { name: "确认" });

    confirm.focus();
    fireEvent.keyDown(window, { key: "Tab" });
    expect(document.activeElement).toBe(close);

    close.focus();
    fireEvent.keyDown(window, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(confirm);
  });
});
