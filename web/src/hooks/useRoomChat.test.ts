// @vitest-environment jsdom
import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { InteractionRequest, Message } from "@moon/shared";

vi.mock("../api/client", () => ({
  api: {
    messages: { list: vi.fn() },
    runs: { list: vi.fn(), interactions: vi.fn() },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

vi.mock("../ws/useRoomEvents", () => ({
  useRoomEvents: () => ({ connected: true, resyncToken: 0 }),
}));

import { api } from "../api/client";
import { useRoomChat } from "./useRoomChat";

const listRuns = vi.mocked(api.runs.list);
const listInteractions = vi.mocked(api.runs.interactions);
const listMessages = vi.mocked(api.messages.list);

function request(id: string): InteractionRequest {
  return {
    id,
    kind: "permission",
    title: "Bash 请求授权",
    detail: null,
    options: [
      {
        id: "allow_once",
        label: "允许一次",
        description: null,
        kind: "allow_once",
      },
    ],
    expiresAt: Date.now() + 60_000,
  };
}

beforeEach(() => {
  listRuns.mockReset();
  listInteractions.mockReset();
  listMessages.mockReset();
  listMessages.mockResolvedValue([] as Message[]);
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("useRoomChat 待审批恢复", () => {
  it("页面加载时只查询运行中运行的待审批并登记", async () => {
    listRuns.mockResolvedValue([
      { id: 7, status: "running" },
      { id: 8, status: "succeeded" },
    ] as Awaited<ReturnType<typeof api.runs.list>>);
    listInteractions.mockResolvedValue([request("perm-9")]);

    const { result } = renderHook(() => useRoomChat(3));

    await waitFor(() => {
      expect(result.current.pendingInteractions).toHaveLength(1);
    });
    expect(result.current.pendingInteractions[0].runId).toBe(7);
    expect(result.current.pendingInteractions[0].request.id).toBe("perm-9");
    expect(listInteractions).toHaveBeenCalledTimes(1);
    expect(listInteractions).toHaveBeenCalledWith(3, 7);
  });

  it("没有待审批时保持空列表", async () => {
    listRuns.mockResolvedValue([
      { id: 9, status: "running" },
    ] as Awaited<ReturnType<typeof api.runs.list>>);
    listInteractions.mockResolvedValue([]);

    const { result } = renderHook(() => useRoomChat(4));

    await waitFor(() => {
      expect(listInteractions).toHaveBeenCalledWith(4, 9);
    });
    expect(result.current.pendingInteractions).toEqual([]);
  });
});