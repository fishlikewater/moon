// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";

beforeAll(() => {
  window.localStorage.setItem("moon.locale", "en");
  vi.resetModules();
});

afterAll(() => {
  cleanup();
  window.localStorage.clear();
});

describe("AppSidebar 英文模式", () => {
  it("导航标签使用英文文案", async () => {
    const { AppSidebar } = await import("./AppSidebar");
    render(
      <MemoryRouter>
        <AppSidebar
          brand={<span>Moon</span>}
          summary={{
            agentCount: 0,
            roomCount: 0,
            recentRooms: [],
            roomOverviews: {},
            inboxNeedsYou: null,
          }}
          directChats={[]}
        />
      </MemoryRouter>,
    );

    expect(screen.queryByRole("link", { name: "Models" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Models & connections" }));
    fireEvent.click(screen.getByRole("button", { name: "Automation & history" }));
    await screen.findByRole("link", { name: "Models" });
    screen.getByRole("link", { name: "Harness" });
    screen.getByRole("link", { name: /^Agents/ });
    screen.getByRole("link", { name: /^Rooms/ });
    screen.getByRole("link", { name: /^Tasks/ });
    screen.getByRole("link", { name: "Workflows" });
    screen.getByRole("link", { name: "Sessions" });
    screen.getByRole("link", { name: "Usage" });
    screen.getByRole("link", { name: "Settings" });
    expect(screen.queryByRole("link", { name: /智能体/ })).toBeNull();
  }, 20_000);
});
