// @vitest-environment jsdom
import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Agent, Room } from "@moon/shared";
import { useRoomMembers } from "./useRoomMembers";

function room(overrides: Partial<Room> = {}): Room {
  return {
    id: 1,
    name: "房间",
    roomType: "group",
    workspaceDir: "E:/workspace",
    workspaceDirs: ["E:/workspace"],
    moderatorAgentId: 2,
    memberIds: [2, 3],
    noMentionMode: "mentioned",
    discussionMaxRounds: 5,
    permissionMode: "auto",
    createdAt: 1,
    lastActivityAt: null,
    ...overrides,
  };
}

function agent(overrides: Partial<Agent> = {}): Agent {
  return {
    id: 2,
    name: "成员2",
    persona: "",
    harness: "zcode",
    modelConfig: null,
    builtinRole: null,
    customHarnessId: null,
    workspaceDir: null,
    createdAt: 1,
    ...overrides,
  };
}

afterEach(() => {
  cleanup();
});

describe("useRoomMembers", () => {
  it("主持人排首位并生成 mention 名称", () => {
    const { result } = renderHook(() =>
      useRoomMembers({
        room: room(),
        agents: [
          agent({ id: 3, name: "成员3" }),
          agent({ id: 2, name: "主持人", builtinRole: "moderator" }),
        ],
        agentNameById: new Map([
          [2, "主持人"],
          [3, "成员3"],
        ]),
      }),
    );
    expect(result.current.members.map((member) => member.id)).toEqual([2, 3]);
    expect(result.current.mentionNames).toEqual(["主持人", "成员3"]);
    expect(result.current.builtinModerator?.id).toBe(2);
    expect(result.current.contextAgentId).toBe(2);
  });

  it("成员名回退到 agentNameById 或编号", () => {
    const { result } = renderHook(() =>
      useRoomMembers({
        room: room({ memberIds: [3, 4] }),
        agents: [],
        agentNameById: new Map([[3, "缓存名"]]),
      }),
    );
    expect(result.current.members.map((member) => member.name)).toEqual([
      "缓存名",
      "#4",
    ]);
  });

  it("没有主持人时上下文 agent 取首位成员", () => {
    const { result } = renderHook(() =>
      useRoomMembers({
        room: room({ moderatorAgentId: null }),
        agents: [agent({ id: 3 })],
        agentNameById: new Map(),
      }),
    );
    expect(result.current.builtinModerator).toBeNull();
    expect(result.current.contextAgentId).toBe(2);
  });

  it("空成员列表时上下文 agent 为 null", () => {
    const { result } = renderHook(() =>
      useRoomMembers({
        room: room({ memberIds: [] }),
        agents: [],
        agentNameById: new Map(),
      }),
    );
    expect(result.current.members).toEqual([]);
    expect(result.current.contextAgentId).toBeNull();
  });
});
