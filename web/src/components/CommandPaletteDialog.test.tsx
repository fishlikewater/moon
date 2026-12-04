// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SearchResponse } from "@moon/shared";
import { CommandPalette } from "./CommandPaletteDialog";

const env = vi.hoisted(() => ({
  navigate: vi.fn(),
  search: vi.fn(),
}));

vi.mock("react-router-dom", async (importOriginal) => {
  const actual = await importOriginal<typeof import("react-router-dom")>();
  return { ...actual, useNavigate: () => env.navigate };
});

vi.mock("../api/client", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../api/client")>();
  return {
    ...actual,
    api: {
      ...actual.api,
      rooms: { ...actual.api.rooms, list: async () => [] },
      agents: { ...actual.api.agents, list: async () => [] },
      tasks: { ...actual.api.tasks, list: async () => [] },
      search: { query: env.search },
    },
  };
});

const RESPONSE: SearchResponse = {
  query: "部署",
  messages: [
    {
      messageId: 7,
      roomId: 3,
      roomName: "发布房",
      roomType: "group",
      senderType: "agent",
      senderName: "小月",
      snippet: "先\u0001部署\u0002再验证",
      createdAt: Date.UTC(2026, 11, 4, 10, 30),
    },
  ],
  tasks: [],
  sessions: [],
};

afterEach(() => {
  cleanup();
  env.search.mockReset();
  env.navigate.mockReset();
});

describe("CommandPalette 搜索", () => {
  it("输入后展示服务端搜索片段并在 Enter 时跳转", async () => {
    env.search.mockResolvedValue(RESPONSE);
    render(<CommandPalette open onClose={vi.fn()} />);

    fireEvent.change(screen.getByRole("combobox"), {
      target: { value: "部署" },
    });

    await waitFor(() =>
      expect(env.search).toHaveBeenCalledWith(
        "部署",
        expect.objectContaining({ kind: "all", limit: 8 }),
      ),
    );
    await waitFor(() => expect(document.querySelector("mark")).not.toBeNull());
    expect(document.querySelector("mark")?.textContent).toBe("部署");
    expect(screen.getByText(/发布房/)).toBeTruthy();

    fireEvent.keyDown(screen.getByRole("combobox"), { key: "Enter" });
    expect(env.navigate).toHaveBeenCalledWith("/rooms/3?messageId=7");
  });

  it("搜索失败时保留静态项并提示", async () => {
    env.search.mockRejectedValue(new Error("network"));
    render(<CommandPalette open onClose={vi.fn()} />);

    fireEvent.change(screen.getByRole("combobox"), {
      target: { value: "设置" },
    });

    await waitFor(() =>
      expect(screen.getByText("搜索暂不可用")).toBeTruthy(),
    );
    expect(screen.getByText("打开设置")).toBeTruthy();
  });

  it("空查询不请求搜索", async () => {
    env.search.mockResolvedValue(RESPONSE);
    render(<CommandPalette open onClose={vi.fn()} />);
    await waitFor(() => expect(screen.getByText("新建房间")).toBeTruthy());
    expect(env.search).not.toHaveBeenCalled();
  });
});
