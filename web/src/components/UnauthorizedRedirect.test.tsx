// @vitest-environment jsdom
import { act, cleanup, render, screen } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, describe, expect, it } from "vitest";
import { UNAUTHORIZED_EVENT } from "../api/client";
import UnauthorizedRedirect from "./UnauthorizedRedirect";

function renderShell() {
  return render(
    <MemoryRouter initialEntries={["/agents"]}>
      <UnauthorizedRedirect />
      <Routes>
        <Route path="/agents" element={<div>智能体页</div>} />
        <Route path="/pair" element={<div>配对页</div>} />
      </Routes>
    </MemoryRouter>,
  );
}

afterEach(() => {
  cleanup();
  delete window.__MOON_API_BASE__;
});

describe("UnauthorizedRedirect", () => {
  it("401 事件把浏览器带到配对页", () => {
    renderShell();
    expect(screen.getByText("智能体页")).toBeTruthy();

    act(() => {
      window.dispatchEvent(new CustomEvent(UNAUTHORIZED_EVENT));
    });

    expect(screen.getByText("配对页")).toBeTruthy();
  });

  it("桌面壳内不监听 401 事件", () => {
    window.__MOON_API_BASE__ = "http://127.0.0.1:39001";
    renderShell();

    act(() => {
      window.dispatchEvent(new CustomEvent(UNAUTHORIZED_EVENT));
    });

    expect(screen.getByText("智能体页")).toBeTruthy();
  });
});
