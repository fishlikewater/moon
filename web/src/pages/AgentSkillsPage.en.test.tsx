// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { Agent, AgentSkills, Room, RoomSkills } from "@moon/shared";

vi.mock("../api/client", () => ({
  api: {
    agents: {
      list: vi.fn(),
      skills: { get: vi.fn(), update: vi.fn() },
    },
    rooms: {
      list: vi.fn(),
      skills: { list: vi.fn() },
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

const agent: Agent = {
  id: 2,
  name: "小助手",
  persona: "回答并给出结论。",
  harness: "fake",
  customHarnessId: null,
  workspaceDir: null,
  modelConfig: null,
  builtinRole: null,
  skills: null,
  createdAt: 1,
};

const room: Room = {
  id: 1,
  name: "Room A",
  roomType: "group",
  workspaceDir: "C:/tmp/room-1",
  workspaceDirs: ["C:/tmp/room-1"],
  moderatorAgentId: null,
  memberIds: [2],
  noMentionMode: "mentioned",
  discussionMaxRounds: 5,
  permissionMode: "auto",
  createdAt: 1,
  lastActivityAt: null,
};

const roomSkills: RoomSkills = {
  roomId: 1,
  workspaceDir: "C:/tmp/room-1",
  available: true,
  exists: true,
  skills: [
    {
      name: "alpha",
      description: "First skill",
      path: "C:/tmp/room-1/.agents/skills/alpha/SKILL.md",
      chars: 120,
    },
  ],
  total: 1,
  truncated: false,
  indexChars: 80,
  limit: 20,
  maxSkillBytes: 65536,
};

const agentSkills: AgentSkills = {
  agentId: 2,
  roomId: 1,
  binding: null,
  skills: roomSkills,
};

beforeAll(async () => {
  window.localStorage.setItem("moon.locale", "en");
  vi.resetModules();
  const { api } = await import("../api/client");
  vi.mocked(api.agents.list).mockResolvedValue([agent]);
  vi.mocked(api.rooms.list).mockResolvedValue([room]);
  vi.mocked(api.agents.skills.get).mockResolvedValue(agentSkills);
  vi.mocked(api.agents.skills.update).mockResolvedValue(agent);
  vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills);
});

afterAll(() => {
  cleanup();
  window.localStorage.clear();
});

afterEach(() => {
  cleanup();
});

describe("AgentSkillsPage 英文模式", () => {
  it("标题、返回、三态选项与保存按钮使用英文", async () => {
    const { default: AgentSkillsPage } = await import("./AgentSkillsPage");
    render(
      <MemoryRouter initialEntries={["/agents/2/skills"]}>
        <Routes>
          <Route path="/agents/:id/skills" element={<AgentSkillsPage />} />
        </Routes>
      </MemoryRouter>,
    );

    await screen.findByRole("heading", { name: "Skill bindings" });
    screen.getByRole("link", { name: "← Back to agents" });
    await screen.findByRole("option", { name: "Use all room skills" });
    screen.getByRole("option", { name: "Use only selected skills" });
    screen.getByRole("option", { name: "Inject no skills" });
    screen.getByRole("button", { name: "Save bindings" });
    expect(screen.queryByText("技能绑定")).toBeNull();
  }, 20_000);
});
