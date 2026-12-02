// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import type {
  Agent,
  AgentSkills,
  Room,
  RoomSkills,
  SkillContent,
  SkillSummary,
} from "@moon/shared";
import { api } from "../api/client";
import AgentSkillsPage from "./AgentSkillsPage";

vi.mock("../api/client", () => ({
  api: {
    agents: {
      list: vi.fn(),
      skills: { get: vi.fn(), update: vi.fn() },
    },
    rooms: {
      list: vi.fn(),
      skills: { list: vi.fn(), read: vi.fn(), remove: vi.fn() },
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

function agent(overrides: Partial<Agent> = {}): Agent {
  return {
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
    ...overrides,
  };
}

function room(
  id: number,
  name: string,
  memberIds: number[],
): Room {
  return {
    id,
    name,
    roomType: "group",
    workspaceDir: `C:/tmp/room-${id}`,
    workspaceDirs: [`C:/tmp/room-${id}`],
    moderatorAgentId: null,
    memberIds,
    noMentionMode: "mentioned",
    discussionMaxRounds: 5,
    permissionMode: "auto",
    createdAt: 1,
    lastActivityAt: null,
  };
}

function skill(name: string, description: string): SkillSummary {
  return {
    name,
    description,
    path: `C:/tmp/room-1/.agents/skills/${name}/SKILL.md`,
    chars: 120,
  };
}

function roomSkills(overrides: Partial<RoomSkills> = {}): RoomSkills {
  return {
    roomId: 1,
    workspaceDir: "C:/tmp/room-1",
    available: true,
    exists: true,
    skills: [skill("alpha", "第一个技能"), skill("beta", "第二个技能")],
    total: 2,
    truncated: false,
    indexChars: 120,
    limit: 20,
    maxSkillBytes: 65536,
    ...overrides,
  };
}

function agentSkills(binding: string[] | null, roomId = 1): AgentSkills {
  return {
    agentId: 2,
    roomId,
    binding,
    skills: roomSkills({ roomId }),
  };
}

function renderPage(entry = "/agents/2/skills") {
  render(
    <MemoryRouter initialEntries={[entry]}>
      <Routes>
        <Route path="/agents/:id/skills" element={<AgentSkillsPage />} />
      </Routes>
    </MemoryRouter>,
  );
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function mockBase(rooms: Room[]) {
  vi.mocked(api.agents.list).mockResolvedValue([agent()]);
  vi.mocked(api.rooms.list).mockResolvedValue(rooms);
}

describe("AgentSkillsPage", () => {
  beforeEach(() => {
    vi.mocked(api.agents.list).mockReset();
    vi.mocked(api.rooms.list).mockReset();
    vi.mocked(api.agents.skills.get).mockReset();
    vi.mocked(api.agents.skills.update).mockReset();
    vi.mocked(api.rooms.skills.list).mockReset();
    vi.mocked(api.rooms.skills.read).mockReset();
    vi.mocked(api.rooms.skills.remove).mockReset();
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("只列出成员房间，默认首个并展示技能目录与全部绑定", async () => {
    mockBase([
      room(1, "房间 A", [2]),
      room(2, "房间 B", [3]),
      room(3, "房间 C", [2, 4]),
    ]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(agentSkills(null));
    vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills());
    renderPage();

    const roomSelect = (await screen.findByLabelText(
      "来源房间",
    )) as HTMLSelectElement;
    expect(Array.from(roomSelect.options).map((item) => item.textContent)).toEqual([
      "房间 A",
      "房间 C",
    ]);
    expect(roomSelect.value).toBe("1");
    await waitFor(() =>
      expect(api.agents.skills.get).toHaveBeenCalledWith(2, 1),
    );
    expect(api.rooms.skills.list).toHaveBeenCalledWith(1);

    expect(await screen.findByText("alpha")).toBeTruthy();
    expect(screen.getByText("第一个技能")).toBeTruthy();
    expect(
      screen.getByText("C:/tmp/room-1/.agents/skills/alpha/SKILL.md"),
    ).toBeTruthy();
    expect(screen.getByText("主工作区：C:/tmp/room-1")).toBeTruthy();
    expect(screen.getByText("共 2 / 20 个技能")).toBeTruthy();
    expect(screen.getByText("单文件上限 64 KiB")).toBeTruthy();
    expect(
      (screen.getByLabelText("技能注入方式") as HTMLSelectElement).value,
    ).toBe("all");
  });

  it("空技能目录显示空态", async () => {
    mockBase([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(agentSkills(null));
    vi.mocked(api.rooms.skills.list).mockResolvedValue(
      roomSkills({ skills: [], total: 0, indexChars: 0 }),
    );
    renderPage();

    expect(await screen.findByText("房间主工作区没有技能。")).toBeTruthy();
    expect(screen.queryByRole("checkbox")).toBeNull();
    expect(
      (screen.getByRole("button", { name: "保存绑定" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
  });

  it("截断目录显示总数与展示数量", async () => {
    mockBase([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(agentSkills(null));
    vi.mocked(api.rooms.skills.list).mockResolvedValue(
      roomSkills({
        skills: [skill("alpha", "第一个技能")],
        total: 21,
        truncated: true,
      }),
    );
    renderPage();

    expect(await screen.findByText("共 21 / 20 个技能")).toBeTruthy();
    expect(screen.getByText("（仅展示前 1 个）")).toBeTruthy();
  });

  it("预览按需读取全文并再次点击收起", async () => {
    mockBase([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(agentSkills(null));
    vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills());
    vi.mocked(api.rooms.skills.read).mockResolvedValue({
      name: "alpha",
      path: "C:/tmp/room-1/.agents/skills/alpha/SKILL.md",
      content: "# Alpha\n\nAlpha body\n",
      chars: 18,
      limit: 65536,
    });
    renderPage();

    const alpha = (await screen.findByText("alpha")).closest("li");
    if (alpha === null) throw new Error("技能行未渲染");
    fireEvent.click(within(alpha).getByRole("button", { name: "预览" }));
    await waitFor(() =>
      expect(api.rooms.skills.read).toHaveBeenCalledWith(1, "alpha"),
    );
    await waitFor(() =>
      expect(alpha.querySelector("pre")?.textContent).toBe(
        "# Alpha\n\nAlpha body\n",
      ),
    );
    expect(
      within(alpha)
        .getByRole("button", { name: "收起预览" })
        .getAttribute("aria-expanded"),
    ).toBe("true");

    fireEvent.click(within(alpha).getByRole("button", { name: "收起预览" }));
    expect(alpha.querySelector("pre")).toBeNull();
  });

  it("预览失败显示服务端错误", async () => {
    mockBase([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(agentSkills(null));
    vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills());
    vi.mocked(api.rooms.skills.read).mockRejectedValue(
      new Error("技能文件超过 64 KiB"),
    );
    renderPage();

    const alpha = (await screen.findByText("alpha")).closest("li");
    if (alpha === null) throw new Error("技能行未渲染");
    fireEvent.click(within(alpha).getByRole("button", { name: "预览" }));

    expect(await screen.findByText("技能文件超过 64 KiB")).toBeTruthy();
    expect(
      within(alpha)
        .getByRole("button", { name: "收起预览" })
        .getAttribute("aria-expanded"),
    ).toBe("true");

    fireEvent.click(within(alpha).getByRole("button", { name: "收起预览" }));
    expect(screen.queryByText("技能文件超过 64 KiB")).toBeNull();
  });

  it("预览快速切换只保留最新响应", async () => {
    mockBase([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(agentSkills(null));
    vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills());
    const alphaRead = deferred<SkillContent>();
    const betaRead = deferred<SkillContent>();
    vi.mocked(api.rooms.skills.read)
      .mockImplementationOnce(() => alphaRead.promise)
      .mockImplementationOnce(() => betaRead.promise);
    renderPage();

    const alpha = (await screen.findByText("alpha")).closest("li");
    const beta = (await screen.findByText("beta")).closest("li");
    if (alpha === null || beta === null) throw new Error("技能行未渲染");
    fireEvent.click(within(alpha).getByRole("button", { name: "预览" }));
    fireEvent.click(within(beta).getByRole("button", { name: "预览" }));

    betaRead.resolve({
      name: "beta",
      path: "C:/tmp/room-1/.agents/skills/beta/SKILL.md",
      content: "BETA BODY",
      chars: 9,
      limit: 65536,
    });
    await waitFor(() =>
      expect(beta.querySelector("pre")?.textContent).toBe("BETA BODY"),
    );

    alphaRead.resolve({
      name: "alpha",
      path: "C:/tmp/room-1/.agents/skills/alpha/SKILL.md",
      content: "ALPHA BODY",
      chars: 10,
      limit: 65536,
    });
    // 让过期响应完成一次宏任务，确保没有守卫时状态已落地。
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(beta.querySelector("pre")?.textContent).toBe("BETA BODY");
    expect(alpha.querySelector("pre")).toBeNull();
  });

  it("切换来源房间清除预览", async () => {
    mockBase([room(1, "房间 A", [2]), room(2, "房间 B", [2])]);
    vi.mocked(api.agents.skills.get).mockImplementation((_agentId, roomId) =>
      Promise.resolve(agentSkills(null, roomId)),
    );
    vi.mocked(api.rooms.skills.list).mockImplementation((roomId) =>
      Promise.resolve(
        roomSkills({
          roomId,
          skills: [skill("alpha", "房间技能")],
          total: 1,
        }),
      ),
    );
    vi.mocked(api.rooms.skills.read).mockResolvedValue({
      name: "alpha",
      path: "C:/tmp/room-1/.agents/skills/alpha/SKILL.md",
      content: "ALPHA BODY",
      chars: 10,
      limit: 65536,
    });
    renderPage();

    const alpha = (await screen.findByText("alpha")).closest("li");
    if (alpha === null) throw new Error("技能行未渲染");
    fireEvent.click(within(alpha).getByRole("button", { name: "预览" }));
    await waitFor(() => expect(alpha.querySelector("pre")).not.toBeNull());

    fireEvent.change(screen.getByLabelText("来源房间"), {
      target: { value: "2" },
    });

    await waitFor(() =>
      expect(screen.queryByRole("button", { name: "收起预览" })).toBeNull(),
    );
    const nextAlpha = (await screen.findByText("alpha")).closest("li");
    if (nextAlpha === null) throw new Error("切换后的技能行未渲染");
    expect(nextAlpha.querySelector("pre")).toBeNull();
    expect(
      within(nextAlpha).getByRole("button", { name: "预览" }),
    ).toBeTruthy();
  });

  it("删除前提示未保存的绑定修改", async () => {
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
    mockBase([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(
      agentSkills(["alpha"]),
    );
    vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills());
    renderPage();

    const betaRow = (await screen.findByText("beta")).closest("li");
    if (betaRow === null) throw new Error("技能行未渲染");
    fireEvent.click(within(betaRow).getByRole("checkbox"));
    const alphaRow = (await screen.findByText("alpha")).closest("li");
    if (alphaRow === null) throw new Error("技能行未渲染");
    fireEvent.click(within(alphaRow).getByRole("button", { name: "删除" }));

    expect(confirm).toHaveBeenCalledWith(
      "删除技能「alpha」？将删除工作区 .agents/skills/alpha 目录，未保存的绑定修改也会放弃。",
    );
    expect(api.rooms.skills.remove).not.toHaveBeenCalled();
  });

  it("删除需确认，确认后刷新目录", async () => {
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
    mockBase([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(agentSkills(null));
    vi.mocked(api.rooms.skills.list)
      .mockResolvedValueOnce(roomSkills())
      .mockResolvedValueOnce(
        roomSkills({
          skills: [skill("beta", "第二个技能")],
          total: 1,
        }),
      );
    vi.mocked(api.rooms.skills.remove).mockResolvedValue(undefined);
    renderPage();

    const alpha = (await screen.findByText("alpha")).closest("li");
    if (alpha === null) throw new Error("技能行未渲染");
    fireEvent.click(within(alpha).getByRole("button", { name: "删除" }));
    expect(confirm).toHaveBeenCalledWith(
      "删除技能「alpha」？将删除工作区 .agents/skills/alpha 目录。",
    );
    expect(api.rooms.skills.remove).not.toHaveBeenCalled();

    confirm.mockReturnValue(true);
    fireEvent.click(within(alpha).getByRole("button", { name: "删除" }));
    await waitFor(() =>
      expect(api.rooms.skills.remove).toHaveBeenCalledWith(1, "alpha"),
    );
    await waitFor(() => expect(screen.queryByText("alpha")).toBeNull());
    expect(screen.getByText("beta")).toBeTruthy();
    expect(screen.getByText("共 1 / 20 个技能")).toBeTruthy();
  });

  it("删除失败显示错误横幅且保留列表", async () => {
    vi.spyOn(window, "confirm").mockReturnValue(true);
    mockBase([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(agentSkills(null));
    vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills());
    vi.mocked(api.rooms.skills.remove).mockRejectedValue(
      new Error("删除技能失败"),
    );
    renderPage();

    const alpha = (await screen.findByText("alpha")).closest("li");
    if (alpha === null) throw new Error("技能行未渲染");
    fireEvent.click(within(alpha).getByRole("button", { name: "删除" }));

    expect(await screen.findByText("删除技能失败")).toBeTruthy();
    expect(screen.getByText("alpha")).toBeTruthy();
  });

  it("其他绑定行不提供预览与删除", async () => {
    mockBase([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(
      agentSkills(["ghost"]),
    );
    vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills());
    renderPage();

    const alpha = (await screen.findByText("alpha")).closest("li");
    const ghost = (await screen.findByText("ghost")).closest("li");
    if (alpha === null || ghost === null) {
      throw new Error("技能行未渲染");
    }
    expect(within(alpha).getByRole("button", { name: "删除" })).toBeTruthy();
    expect(within(alpha).getByRole("button", { name: "预览" })).toBeTruthy();
    expect(within(ghost).queryByRole("button", { name: "删除" })).toBeNull();
    expect(within(ghost).queryByRole("button", { name: "预览" })).toBeNull();
  });

  it("空数组绑定加载为不注入且不可误保存", async () => {
    mockBase([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(agentSkills([]));
    vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills());
    renderPage();

    const mode = (await screen.findByLabelText(
      "技能注入方式",
    )) as HTMLSelectElement;
    expect(mode.value).toBe("none");
    expect(screen.queryByRole("checkbox")).toBeNull();
    expect(
      (screen.getByRole("button", { name: "保存绑定" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
  });

  it("仅选中模式保存勾选集合，成功后回填并禁用保存", async () => {
    mockBase([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(
      agentSkills(["alpha", "beta"]),
    );
    vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills());
    vi.mocked(api.agents.skills.update).mockImplementation((_id, skills) =>
      Promise.resolve(agent({ skills })),
    );
    renderPage();

    const beta = (await screen.findByRole("checkbox", {
      name: "beta",
    })) as HTMLInputElement;
    expect(beta.checked).toBe(true);
    fireEvent.click(beta);

    const save = screen.getByRole("button", {
      name: "保存绑定",
    }) as HTMLButtonElement;
    expect(save.disabled).toBe(false);
    fireEvent.click(save);

    await waitFor(() =>
      expect(api.agents.skills.update).toHaveBeenCalledWith(2, ["alpha"]),
    );
    expect(await screen.findByText("已保存；下一次运行生效。")).toBeTruthy();
    await waitFor(() =>
      expect(
        (screen.getByRole("button", { name: "保存绑定" }) as HTMLButtonElement)
          .disabled,
      ).toBe(true),
    );
    expect(
      (screen.getByRole("checkbox", { name: "beta" }) as HTMLInputElement)
        .checked,
    ).toBe(false);
  });

  it("保存后用服务端返回的绑定回填，而不是本地草稿", async () => {
    mockBase([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(
      agentSkills(["alpha", "beta"]),
    );
    vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills());
    vi.mocked(api.agents.skills.update).mockResolvedValue(
      agent({ skills: ["beta"] }),
    );
    renderPage();

    fireEvent.click(
      (await screen.findByRole("checkbox", { name: "beta" })) as HTMLInputElement,
    );
    fireEvent.click(screen.getByRole("button", { name: "保存绑定" }));

    await waitFor(() =>
      expect(api.agents.skills.update).toHaveBeenCalledWith(2, ["alpha"]),
    );
    await waitFor(() =>
      expect(
        (screen.getByRole("checkbox", { name: "alpha" }) as HTMLInputElement)
          .checked,
      ).toBe(false),
    );
    expect(
      (screen.getByRole("checkbox", { name: "beta" }) as HTMLInputElement)
        .checked,
    ).toBe(true);
    expect(
      (screen.getByRole("button", { name: "保存绑定" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
  });

  it("不注入模式保存空数组", async () => {
    mockBase([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(agentSkills(null));
    vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills());
    vi.mocked(api.agents.skills.update).mockResolvedValue(
      agent({ skills: [] }),
    );
    renderPage();

    const mode = (await screen.findByLabelText(
      "技能注入方式",
    )) as HTMLSelectElement;
    fireEvent.change(mode, { target: { value: "none" } });
    fireEvent.click(screen.getByRole("button", { name: "保存绑定" }));

    await waitFor(() =>
      expect(api.agents.skills.update).toHaveBeenCalledWith(2, []),
    );
  });

  it("从白名单切回全部时保存 null", async () => {
    mockBase([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(agentSkills(["alpha"]));
    vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills());
    vi.mocked(api.agents.skills.update).mockResolvedValue(
      agent({ skills: null }),
    );
    renderPage();

    const mode = (await screen.findByLabelText(
      "技能注入方式",
    )) as HTMLSelectElement;
    expect(mode.value).toBe("selected");
    fireEvent.change(mode, { target: { value: "all" } });
    fireEvent.click(screen.getByRole("button", { name: "保存绑定" }));

    await waitFor(() =>
      expect(api.agents.skills.update).toHaveBeenCalledWith(2, null),
    );
  });

  it("其他绑定默认勾选保留，取消勾选后才移除", async () => {
    mockBase([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(
      agentSkills(["alpha", "gamma"]),
    );
    vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills());
    vi.mocked(api.agents.skills.update).mockImplementation((_id, skills) =>
      Promise.resolve(agent({ skills })),
    );
    renderPage();

    expect(await screen.findByText("其他绑定")).toBeTruthy();
    const gamma = screen.getByRole("checkbox", {
      name: "gamma",
    }) as HTMLInputElement;
    expect(gamma.checked).toBe(true);

    fireEvent.click(screen.getByRole("checkbox", { name: "beta" }));
    fireEvent.click(screen.getByRole("button", { name: "保存绑定" }));
    await waitFor(() =>
      expect(api.agents.skills.update).toHaveBeenLastCalledWith(2, [
        "alpha",
        "beta",
        "gamma",
      ]),
    );

    await waitFor(() =>
      expect(
        (screen.getByRole("button", { name: "保存绑定" }) as HTMLButtonElement)
          .disabled,
      ).toBe(true),
    );
    fireEvent.click(screen.getByRole("checkbox", { name: "gamma" }));
    fireEvent.click(screen.getByRole("button", { name: "保存绑定" }));
    await waitFor(() =>
      expect(api.agents.skills.update).toHaveBeenLastCalledWith(2, [
        "alpha",
        "beta",
      ]),
    );
  });

  it("内置主持人只读且没有保存按钮", async () => {
    vi.mocked(api.agents.list).mockResolvedValue([
      agent({ builtinRole: "moderator", name: "主持人" }),
    ]);
    vi.mocked(api.rooms.list).mockResolvedValue([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(agentSkills(["alpha"]));
    vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills());
    renderPage();

    expect(
      await screen.findByText("内置主持人的技能绑定由系统管理，这里只能查看。"),
    ).toBeTruthy();
    expect(screen.queryByRole("button", { name: "保存绑定" })).toBeNull();
    const mode = (await screen.findByLabelText(
      "技能注入方式",
    )) as HTMLSelectElement;
    expect(mode.disabled).toBe(true);
    expect(
      (screen.getByRole("checkbox", { name: "alpha" }) as HTMLInputElement)
        .disabled,
    ).toBe(true);
    expect(api.agents.skills.update).not.toHaveBeenCalled();
  });

  it("没有成员房间时显示空态且不请求技能", async () => {
    mockBase([room(2, "房间 B", [3])]);
    renderPage();

    expect(
      await screen.findByText("该智能体还没有加入任何普通房间。"),
    ).toBeTruthy();
    expect(api.agents.skills.get).not.toHaveBeenCalled();
    expect(api.rooms.skills.list).not.toHaveBeenCalled();
  });

  it("加载失败显示错误并可重试", async () => {
    vi.mocked(api.agents.list)
      .mockRejectedValueOnce(new Error("加载失败"))
      .mockResolvedValueOnce([agent()]);
    vi.mocked(api.rooms.list).mockResolvedValue([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(agentSkills(null));
    vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills());
    renderPage();

    expect((await screen.findByRole("alert")).textContent).toContain("加载失败");
    fireEvent.click(screen.getByRole("button", { name: "重试" }));

    expect(await screen.findByLabelText("来源房间")).toBeTruthy();
    expect(await screen.findByText("alpha")).toBeTruthy();
  });

  it("非法 id 直接显示错误", async () => {
    renderPage("/agents/abc/skills");

    expect((await screen.findByRole("alert")).textContent).toContain(
      "智能体 id 不合法",
    );
    expect(api.agents.list).not.toHaveBeenCalled();
  });

  it("脏状态切换房间需要确认", async () => {
    mockBase([room(1, "房间 A", [2]), room(3, "房间 C", [2])]);
    vi.mocked(api.agents.skills.get).mockImplementation((_id, roomId) =>
      Promise.resolve(agentSkills(null, roomId)),
    );
    vi.mocked(api.rooms.skills.list).mockImplementation((roomId) =>
      Promise.resolve(roomSkills({ roomId })),
    );
    renderPage();

    const mode = (await screen.findByLabelText(
      "技能注入方式",
    )) as HTMLSelectElement;
    fireEvent.change(mode, { target: { value: "none" } });

    const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
    let roomSelect = screen.getByLabelText("来源房间") as HTMLSelectElement;
    fireEvent.change(roomSelect, { target: { value: "3" } });

    expect(confirm).toHaveBeenCalledTimes(1);
    expect(roomSelect.value).toBe("1");
    expect(api.agents.skills.get).toHaveBeenCalledTimes(1);

    confirm.mockReturnValue(true);
    roomSelect = screen.getByLabelText("来源房间") as HTMLSelectElement;
    fireEvent.change(roomSelect, { target: { value: "3" } });

    await waitFor(() =>
      expect(api.agents.skills.get).toHaveBeenLastCalledWith(2, 3),
    );
    expect(
      (screen.getByLabelText("来源房间") as HTMLSelectElement).value,
    ).toBe("3");
  });

  it("保存失败显示错误并保留草稿", async () => {
    mockBase([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(
      agentSkills(["alpha", "beta"]),
    );
    vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills());
    vi.mocked(api.agents.skills.update).mockRejectedValue(
      new Error("保存失败"),
    );
    renderPage();

    const beta = (await screen.findByRole("checkbox", {
      name: "beta",
    })) as HTMLInputElement;
    fireEvent.click(beta);
    fireEvent.click(screen.getByRole("button", { name: "保存绑定" }));

    expect((await screen.findByRole("alert")).textContent).toContain("保存失败");
    expect(
      (screen.getByRole("checkbox", { name: "beta" }) as HTMLInputElement)
        .checked,
    ).toBe(false);
    expect(
      (screen.getByRole("button", { name: "保存绑定" }) as HTMLButtonElement)
        .disabled,
    ).toBe(false);
  });

  it("保存中禁用按钮", async () => {
    mockBase([room(1, "房间 A", [2])]);
    vi.mocked(api.agents.skills.get).mockResolvedValue(
      agentSkills(["alpha", "beta"]),
    );
    vi.mocked(api.rooms.skills.list).mockResolvedValue(roomSkills());
    let resolveUpdate: (value: Agent) => void = () => {};
    vi.mocked(api.agents.skills.update).mockImplementation(
      () =>
        new Promise<Agent>((resolve) => {
          resolveUpdate = resolve;
        }),
    );
    renderPage();

    fireEvent.click(
      (await screen.findByRole("checkbox", { name: "beta" })) as HTMLInputElement,
    );
    fireEvent.click(screen.getByRole("button", { name: "保存绑定" }));

    await waitFor(() =>
      expect(
        (screen.getByRole("button", { name: "保存中…" }) as HTMLButtonElement)
          .disabled,
      ).toBe(true),
    );

    resolveUpdate(agent({ skills: ["alpha"] }));
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: "保存中…" })).toBeNull(),
    );
  });
});
