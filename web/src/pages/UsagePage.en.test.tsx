// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { UsageSummary } from "@moon/shared";
import { api } from "../api/client";

vi.mock("../api/client", () => ({
  api: {
    usage: {
      summary: vi.fn(),
      prices: {
        list: vi.fn(),
        save: vi.fn(),
        remove: vi.fn(),
      },
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

const emptySummary: UsageSummary = {
  from: 0,
  to: 1,
  totals: {
    runs: 0,
    runsWithUsage: 0,
    tokens: 0,
    costMicros: 0,
    unpricedRuns: 0,
  },
  byModel: [],
  byAgent: [],
  byRoom: [],
  byDay: [],
};

beforeAll(() => {
  window.localStorage.setItem("moon.locale", "en");
  vi.resetModules();
  vi.mocked(api.usage.summary).mockResolvedValue(emptySummary);
  vi.mocked(api.usage.prices.list).mockResolvedValue([]);
});

afterAll(() => {
  cleanup();
  window.localStorage.clear();
});

afterEach(() => {
  cleanup();
});

describe("UsagePage 英文模式", () => {
  it("标题、范围与空态使用英文", async () => {
    const { default: UsagePage } = await import("./UsagePage");
    render(
      <MemoryRouter>
        <UsagePage />
      </MemoryRouter>,
    );

    await screen.findByText("Usage");
    screen.getByRole("button", { name: "7 days" });
    screen.getByRole("button", { name: "30 days" });
    screen.getByRole("button", { name: "All" });
    screen.getByText("Total tokens");
    screen.getByText("Model prices");
    screen.getByText("No model prices configured yet.");
    await screen.findByText("No usage records in the selected time range");
  }, 20_000);

  it("后端错误消息保持原文", async () => {
    vi.mocked(api.usage.summary).mockRejectedValue(new Error("设置"));
    const { default: UsagePage } = await import("./UsagePage");
    render(
      <MemoryRouter>
        <UsagePage />
      </MemoryRouter>,
    );

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("设置");
    expect(alert.textContent).not.toContain("Settings");
  });
});
