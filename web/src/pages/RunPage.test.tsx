// @vitest-environment jsdom
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  Agent,
  AgentRun,
  Message,
  Room,
  RoomEvent,
  RunActivity,
  RunDetailResponse,
} from "@moon/shared";

const pageEnv = vi.hoisted(() => ({
  eventHandler: null as ((event: RoomEvent) => void) | null,
}));

vi.mock("../api/client", () => ({
  api: {
    rooms: { list: vi.fn() },
    agents: { list: vi.fn() },
    runs: {
      list: vi.fn(),
      detail: vi.fn(),
      changes: vi.fn(),
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

vi.mock("../ws/useRoomEvents", () => ({
  useRoomEvents: (_roomId: number | null, handler: (event: RoomEvent) => void) => {
    pageEnv.eventHandler = handler;
    return { connected: true, resyncToken: 0 };
  },
}));

import { api } from "../api/client";
import RunPage from "./RunPage";

const room: Room = {
  id: 1,
  name: "测试房间",
  roomType: "group",
  workspaceDir: "E:/workspace/room-1",
  workspaceDirs: ["E:/workspace/room-1"],
  moderatorAgentId: null,
  memberIds: [11],
  noMentionMode: "mentioned",
  discussionMaxRounds: 3,
  permissionMode: "auto",
  createdAt: 1,
  lastActivityAt: null,
};

const agent: Agent = {
  id: 11,
  name: "管家",
  persona: "",
  harness: "fake",
  customHarnessId: null,
  workspaceDir: null,
  modelConfig: null,
  builtinRole: null,
  createdAt: 1,
};

function runningRun(overrides: Partial<AgentRun> = {}): AgentRun {
  return {
    id: 41,
    roomId: 1,
    agentId: 11,
    taskId: null,
    status: "running",
    prompt: "@管家 查看页面",
    result: null,
    error: null,
    harnessSessionId: null,
    createdAt: 900,
    finishedAt: null,
    ...overrides,
  };
}

function placeholder(createdAt: number): Message {
  return {
    id: 100,
    roomId: 1,
    seq: 3,
    senderType: "agent",
    senderAgentId: 11,
    status: "streaming",
    kind: "reply",
    runId: 41,
    content: "",
    taskId: null,
    createdAt,
    runStartedAt: 900,
  };
}

function toolActivities(): RunActivity[] {
  return [
    {
      runId: 41,
      seq: 1,
      kind: "tool",
      title: "调用 shell",
      detail: "cargo test",
      toolCallId: "t1",
      toolName: "shell",
      input: '{"command":"cargo test"}',
      at: 1_100,
    },
    {
      runId: 41,
      seq: 2,
      kind: "tool",
      title: "shell 完成",
      detail: "ok",
      toolCallId: "t1",
      ok: true,
      at: 1_200,
    },
  ];
}

function detailWith(messages: Message[], activities: RunActivity[]): RunDetailResponse {
  return { run: runningRun(), activities, messages };
}

function renderRunPage() {
  return render(
    <MemoryRouter initialEntries={["/rooms/1/runs/41"]}>
      <Routes>
        <Route path="/rooms/:id/runs/:runId" element={<RunPage />} />
      </Routes>
    </MemoryRouter>,
  );
}

function conversationOrder(): { activity: number; reply: number } {
  const conversation = document.querySelector(".run-conversation");
  if (conversation === null) {
    return { activity: -1, reply: -1 };
  }
  const items = [...conversation.children];
  return {
    activity: items.findIndex((item) => item.matches(".activity-group")),
    reply: items.findIndex((item) =>
      item.matches("article.run-turn.is-reply"),
    ),
  };
}

function clock(ms: number): string {
  return new Date(ms).toLocaleTimeString("zh-CN", { hour12: false });
}

describe("RunPage 实时消息增量", () => {
  beforeEach(() => {
    pageEnv.eventHandler = null;
    vi.mocked(api.rooms.list).mockResolvedValue([room]);
    vi.mocked(api.agents.list).mockResolvedValue([agent]);
    vi.mocked(api.runs.list).mockResolvedValue([runningRun()]);
    vi.mocked(api.runs.detail).mockResolvedValue(
      detailWith([placeholder(1_000)], toolActivities()),
    );
    vi.mocked(api.runs.changes).mockResolvedValue({
      availability: "unavailable",
      reason: null,
      before: null,
      after: null,
      files: [],
    });
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("中途打开运行页时同步详情消息的 createdAt，使最终回复排到最后工具活动之后", async () => {
    renderRunPage();

    await waitFor(() => {
      expect(pageEnv.eventHandler).not.toBeNull();
      expect(document.querySelector(".activity-group")).not.toBeNull();
    });
    expect(conversationOrder()).toMatchObject({
      activity: expect.any(Number),
      reply: expect.any(Number),
    });
    const initial = conversationOrder();
    expect(initial.activity).toBeGreaterThan(initial.reply);

    act(() => {
      pageEnv.eventHandler!({
        type: "message_delta",
        roomId: 1,
        messageId: 100,
        text: "最终结论",
        createdAt: 1_500,
      });
    });

    await waitFor(() => {
      const order = conversationOrder();
      expect(order.activity).toBeGreaterThanOrEqual(0);
      expect(order.reply).toBeGreaterThan(order.activity);
      expect(
        document.querySelector("article.run-turn.is-reply .run-turn-meta")
          ?.textContent,
      ).toBe(clock(1_500));
    });

    act(() => {
      pageEnv.eventHandler!({
        type: "message_delta",
        roomId: 1,
        messageId: 100,
        text: "（续）",
      });
    });
    await waitFor(() => {
      expect(
        document.querySelector("article.run-turn.is-reply .run-turn-meta")
          ?.textContent,
      ).toBe(clock(1_500));
      expect(conversationOrder().reply).toBeGreaterThan(
        conversationOrder().activity,
      );
    });
  });
});
