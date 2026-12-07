// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryRouter } from "react-router-dom";
import type { OnboardingStatus, Room } from "@moon/shared";
import { api } from "../api/client";
import {
  GETTING_STARTED_DISMISSED_KEY,
  GettingStarted,
} from "./GettingStarted";

const { navigate } = vi.hoisted(() => ({ navigate: vi.fn() }));

vi.mock("react-router-dom", async (importOriginal) => {
  const actual = await importOriginal<typeof import("react-router-dom")>();
  return { ...actual, useNavigate: () => navigate };
});

vi.mock("../api/client", () => ({
  api: {
    onboarding: {
      status: vi.fn(),
      createSampleRoom: vi.fn(),
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

function status(overrides: Partial<OnboardingStatus> = {}): OnboardingStatus {
  return {
    providers: 0,
    agents: 0,
    rooms: 0,
    userMessages: 0,
    firstRoomId: null,
    ...overrides,
  };
}

function renderPage() {
  render(
    <MemoryRouter>
      <GettingStarted />
    </MemoryRouter>,
  );
}

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  window.localStorage.clear();
});

beforeEach(() => {
  window.localStorage.clear();
});

describe("GettingStarted", () => {
  it("渲染四步并在第一步给出模型动作", async () => {
    vi.mocked(api.onboarding.status).mockResolvedValue(status());
    renderPage();

    await screen.findByText("开始使用 Moon");
    expect(screen.getAllByText("配置模型").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("创建智能体").length).toBeGreaterThanOrEqual(1);
    expect(screen.getByText("创建房间")).toBeTruthy();
    expect(screen.getByText("发出第一条消息")).toBeTruthy();
    expect(screen.getByText("0/4")).toBeTruthy();

    const modelLink = screen.getByRole("link", { name: "配置模型" });
    expect(modelLink.getAttribute("href")).toBe("/models");
    expect(
      screen.getByRole("button", { name: "创建示例房间" }),
    ).toBeTruthy();
  });

  it("按真实计数标记已完成步骤并直达第一个房间", async () => {
    vi.mocked(api.onboarding.status).mockResolvedValue(
      status({ providers: 1, agents: 2, rooms: 1, firstRoomId: 7 }),
    );
    renderPage();

    await screen.findByText("开始使用 Moon");
    expect(document.querySelectorAll(".getting-started-step.is-done")).toHaveLength(
      3,
    );
    expect(screen.getByText("3/4")).toBeTruthy();
    expect(screen.queryByRole("link", { name: "配置模型" })).toBeNull();
    expect(screen.queryByRole("button", { name: "创建示例房间" })).toBeNull();

    const messageLink = screen.getByRole("link", { name: "去发消息" });
    expect(messageLink.getAttribute("href")).toBe("/rooms/7");
  });

  it("全部完成时不渲染清单", async () => {
    vi.mocked(api.onboarding.status).mockResolvedValue(
      status({
        providers: 1,
        agents: 1,
        rooms: 1,
        userMessages: 1,
        firstRoomId: 7,
      }),
    );
    renderPage();

    await waitFor(() =>
      expect(api.onboarding.status).toHaveBeenCalledTimes(1),
    );
    expect(screen.queryByText("开始使用 Moon")).toBeNull();
  });

  it("隐藏后写入本地标记并卸载", async () => {
    vi.mocked(api.onboarding.status).mockResolvedValue(status());
    renderPage();

    await screen.findByText("开始使用 Moon");
    fireEvent.click(screen.getByRole("button", { name: "隐藏引导" }));

    expect(screen.queryByText("开始使用 Moon")).toBeNull();
    expect(window.localStorage.getItem(GETTING_STARTED_DISMISSED_KEY)).toBe("1");
  });

  it("创建示例房间后导航到新房间", async () => {
    vi.mocked(api.onboarding.status).mockResolvedValue(status());
    vi.mocked(api.onboarding.createSampleRoom).mockResolvedValue({
      id: 42,
    } as Room);
    renderPage();

    await screen.findByText("开始使用 Moon");
    fireEvent.click(screen.getByRole("button", { name: "创建示例房间" }));

    await waitFor(() =>
      expect(api.onboarding.createSampleRoom).toHaveBeenCalledTimes(1),
    );
    expect(navigate).toHaveBeenCalledWith("/rooms/42");
  });

  it("状态读取失败时静默隐藏", async () => {
    vi.mocked(api.onboarding.status).mockRejectedValue(new Error("offline"));
    renderPage();

    await waitFor(() =>
      expect(api.onboarding.status).toHaveBeenCalledTimes(1),
    );
    expect(screen.queryByText("开始使用 Moon")).toBeNull();
  });
});
