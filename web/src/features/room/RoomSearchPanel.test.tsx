// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SearchResponse } from "@moon/shared";
import { RoomSearchPanel } from "./RoomSearchPanel";

const env = vi.hoisted(() => ({ search: vi.fn() }));

vi.mock("../../api/client", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../api/client")>();
  return {
    ...actual,
    api: {
      ...actual.api,
      search: { query: env.search },
    },
  };
});

function response(messageIds: number[]): SearchResponse {
  return {
    query: "部署",
    messages: messageIds.map((messageId, index) => ({
      messageId,
      roomId: 3,
      roomName: "发布房",
      roomType: "group" as const,
      senderType: "agent" as const,
      senderName: "小月",
      snippet: `先\u0001部署\u0002第 ${index + 1} 条`,
      createdAt: 100 + index,
    })),
    tasks: [],
    sessions: [],
  };
}

afterEach(() => {
  cleanup();
  env.search.mockReset();
});

describe("RoomSearchPanel", () => {
  it("输入后检索本房间消息并渲染高亮片段", async () => {
    env.search.mockResolvedValue(response([7]));
    render(<RoomSearchPanel roomId={3} onJump={vi.fn()} onClose={vi.fn()} />);

    fireEvent.change(
      screen.getByRole("searchbox", { name: "搜索房间消息" }),
      { target: { value: "部署" } },
    );

    await waitFor(() =>
      expect(env.search).toHaveBeenCalledWith(
        "部署",
        expect.objectContaining({ kind: "messages", roomId: 3, limit: 20 }),
      ),
    );
    await waitFor(() => expect(document.querySelector("mark")).not.toBeNull());
    expect(document.querySelector("mark")?.textContent).toBe("部署");
    expect(screen.getByText(/小月/)).toBeTruthy();
  });

  it("上下键选择并在 Enter 时跳转，Esc 关闭", async () => {
    env.search.mockResolvedValue(response([7, 8]));
    const onJump = vi.fn();
    const onClose = vi.fn();
    render(
      <RoomSearchPanel roomId={3} onJump={onJump} onClose={onClose} />,
    );
    const input = screen.getByRole("searchbox", { name: "搜索房间消息" });

    fireEvent.change(input, { target: { value: "部署" } });
    await waitFor(() => expect(screen.getAllByRole("option")).toHaveLength(2));

    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onJump).toHaveBeenCalledWith(8);

    fireEvent.keyDown(input, { key: "Escape" });
    expect(onClose).toHaveBeenCalled();
  });

  it("失败时提示且不显示结果", async () => {
    env.search.mockRejectedValue(new Error("network"));
    render(<RoomSearchPanel roomId={3} onJump={vi.fn()} onClose={vi.fn()} />);

    fireEvent.change(
      screen.getByRole("searchbox", { name: "搜索房间消息" }),
      { target: { value: "部署" } },
    );

    await waitFor(() =>
      expect(screen.getByText("搜索暂不可用")).toBeTruthy(),
    );
    expect(screen.queryAllByRole("option")).toHaveLength(0);
  });
});
