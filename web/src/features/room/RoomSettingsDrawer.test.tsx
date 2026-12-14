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
import type { Agent, Room, Source } from "@moon/shared";
import { api } from "../../api/client";
import { RoomSettingsDrawer } from "./RoomSettingsDrawer";

vi.mock("../../api/client", () => ({
  api: {
    rooms: {
      update: vi.fn(),
      addMember: vi.fn(),
      removeMember: vi.fn(),
      remove: vi.fn(),
      list: vi.fn(),
      sources: {
        list: vi.fn(),
        create: vi.fn(),
        update: vi.fn(),
        remove: vi.fn(),
        poll: vi.fn(),
      },
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

function room(overrides: Partial<Room> = {}): Room {
  return {
    id: 7,
    name: "设置房",
    roomType: "group",
    workspaceDir: "C:/work/a",
    workspaceDirs: ["C:/work/a", "C:/work/b"],
    moderatorAgentId: 1,
    memberIds: [1, 2],
    noMentionMode: "mentioned",
    discussionMaxRounds: 5,
    permissionMode: "auto",
    createdAt: 1_700_000_000_000,
    lastActivityAt: null,
    ...overrides,
  };
}

function agent(
  id: number,
  name: string,
  builtinRole: Agent["builtinRole"] = null,
): Agent {
  return {
    id,
    name,
    persona: "",
    harness: "fake",
    modelConfig: null,
    builtinRole,
    customHarnessId: null,
    workspaceDir: null,
    status: "active",
    createdAt: 1,
  };
}

const agents = [
  agent(1, "月亮主持人", "moderator"),
  agent(2, "成员甲"),
  agent(3, "成员乙"),
];

function renderDrawer(overrides: Partial<Room> = {}) {
  const target = room(overrides);
  const onClose = vi.fn();
  const onSaved = vi.fn();
  const onDeleted = vi.fn();
  const onOpenCleanup = vi.fn();
  render(
    <RoomSettingsDrawer
      open
      room={target}
      agents={agents}
      onClose={onClose}
      onSaved={onSaved}
      onDeleted={onDeleted}
      onOpenCleanup={onOpenCleanup}
    />,
  );
  return { target, onClose, onSaved, onDeleted, onOpenCleanup };
}

describe("RoomSettingsDrawer", () => {
  beforeEach(() => {
    vi.mocked(api.rooms.update).mockReset();
    vi.mocked(api.rooms.addMember).mockReset();
    vi.mocked(api.rooms.removeMember).mockReset();
    vi.mocked(api.rooms.remove).mockReset();
    vi.mocked(api.rooms.list).mockReset();
    vi.mocked(api.rooms.sources.list).mockReset();
    vi.mocked(api.rooms.sources.list).mockResolvedValue([]);
    vi.mocked(api.rooms.sources.create).mockReset();
    vi.mocked(api.rooms.sources.update).mockReset();
    vi.mocked(api.rooms.sources.remove).mockReset();
    vi.mocked(api.rooms.sources.poll).mockReset();
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("默认概览，七个分区顺序固定并可用键盘切换", () => {
    renderDrawer();

    const tabs = screen.getAllByRole("tab");
    expect(tabs.map((tab) => tab.textContent)).toEqual([
      "概览",
      "成员",
      "编排",
      "权限",
      "目录",
      "来源",
      "归档",
    ]);
    expect(tabs[0]!.getAttribute("aria-selected")).toBe("true");
    expect(tabs[0]!.getAttribute("aria-controls")).toBe("room-settings-panel");
    expect(tabs[1]!.getAttribute("aria-controls")).toBeNull();
    expect(screen.getByRole("tabpanel", { name: "概览" })).toBeTruthy();
    expect(screen.getByDisplayValue("设置房")).toBeTruthy();
    expect(screen.getByText("月亮主持人")).toBeTruthy();
    expect(screen.getByText("2 名")).toBeTruthy();

    const overview = screen.getByRole("tab", { name: "概览" });
    overview.focus();
    fireEvent.keyDown(overview, { key: "ArrowDown" });
    expect(
      screen.getByRole("tab", { name: "成员" }).getAttribute("aria-selected"),
    ).toBe("true");
    expect(document.activeElement).toBe(
      screen.getByRole("tab", { name: "成员" }),
    );

    fireEvent.keyDown(screen.getByRole("tab", { name: "成员" }), {
      key: "End",
    });
    expect(
      screen.getByRole("tab", { name: "归档" }).getAttribute("aria-selected"),
    ).toBe("true");
  });

  it("成员区保留主持人并只提交普通成员差量", async () => {
    const updated = room({ memberIds: [1, 3] });
    vi.mocked(api.rooms.update).mockResolvedValue(updated);
    vi.mocked(api.rooms.removeMember).mockResolvedValue(updated);
    vi.mocked(api.rooms.addMember).mockResolvedValue(updated);
    const { onSaved } = renderDrawer();

    fireEvent.click(screen.getByRole("tab", { name: "成员" }));
    expect(screen.getByText(/月亮主持人/)).toBeTruthy();
    expect(screen.queryByRole("checkbox", { name: /月亮主持人/ })).toBeNull();
    const memberA = screen.getByRole("checkbox", { name: "成员甲" });
    const memberB = screen.getByRole("checkbox", { name: "成员乙" });
    expect((memberA as HTMLInputElement).checked).toBe(true);
    expect((memberB as HTMLInputElement).checked).toBe(false);

    fireEvent.click(memberA);
    fireEvent.click(memberB);
    fireEvent.click(screen.getByRole("button", { name: "保存修改" }));

    await waitFor(() =>
      expect(api.rooms.removeMember).toHaveBeenCalledWith(7, 2),
    );
    expect(api.rooms.addMember).toHaveBeenCalledWith(7, 3);
    expect(vi.mocked(api.rooms.update).mock.calls[0]![0]).toBe(7);
    expect(onSaved).toHaveBeenCalledWith(updated);
  });

  it("编排区同屏设置默认项目与无 @ 行为，权限区显示 full 警告并提交完整 payload", async () => {
    const updated = room({
      workspaceDirs: ["C:/work/b", "C:/work/a"],
      noMentionMode: "all",
      discussionMaxRounds: 8,
      permissionMode: "full",
    });
    vi.mocked(api.rooms.update).mockResolvedValue(updated);
    const { onSaved } = renderDrawer();

    fireEvent.click(screen.getByRole("tab", { name: "编排" }));
    const panel = screen.getByRole("tabpanel", { name: "编排" });
    expect(within(panel).getByRole("combobox", { name: "默认项目" })).toBeTruthy();
    fireEvent.change(within(panel).getByRole("combobox", { name: "默认项目" }), {
      target: { value: "C:/work/b" },
    });
    fireEvent.click(
      within(panel).getByRole("radio", { name: /全部伙伴响应/ }),
    );
    fireEvent.change(
      within(panel).getByRole("spinbutton", { name: /讨论轮数上限/ }),
      { target: { value: "8" } },
    );

    fireEvent.click(screen.getByRole("tab", { name: "权限" }));
    fireEvent.click(screen.getByRole("radio", { name: /完全访问/ }));
    expect(
      screen.getByText(/完全访问会跳过审批/),
    ).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "保存修改" }));
    await waitFor(() => expect(api.rooms.update).toHaveBeenCalledTimes(1));
    expect(vi.mocked(api.rooms.update).mock.calls[0]![1]).toEqual({
      name: "设置房",
      workspaceDirs: ["C:/work/b", "C:/work/a"],
      noMentionMode: "all",
      discussionMaxRounds: 8,
      permissionMode: "full",
    });
    expect(onSaved).toHaveBeenCalledWith(updated);
  });

  it("目录区可添加与移除，并始终保留默认项目标记", async () => {
    vi.mocked(api.rooms.update).mockResolvedValue(room());
    renderDrawer();

    fireEvent.click(screen.getByRole("tab", { name: "目录" }));
    const panel = screen.getByRole("tabpanel", { name: "目录" });
    expect(within(panel).getAllByText("默认项目")).toHaveLength(1);
    fireEvent.change(within(panel).getByRole("textbox", { name: "目录路径" }), {
      target: { value: " C:/work/c " },
    });
    fireEvent.click(within(panel).getByRole("button", { name: "添加" }));
    expect(within(panel).getByText("C:/work/c")).toBeTruthy();
    fireEvent.click(
      within(panel).getAllByRole("button", { name: "移除" })[0]!,
    );
    expect(within(panel).queryByText("C:/work/a")).toBeNull();
    expect(within(panel).getByText("C:/work/b")).toBeTruthy();
    expect(within(panel).getAllByText("默认项目")).toHaveLength(1);
  });

  it("归档区复用清理回调，删除需确认", async () => {
    const confirm = vi.spyOn(window, "confirm");
    vi.mocked(api.rooms.remove).mockResolvedValue(undefined);
    const { onDeleted, onOpenCleanup } = renderDrawer();

    fireEvent.click(screen.getByRole("tab", { name: "归档" }));
    fireEvent.click(screen.getByRole("button", { name: "清理历史…" }));
    expect(onOpenCleanup).toHaveBeenCalledTimes(1);

    confirm.mockReturnValueOnce(false);
    fireEvent.click(screen.getByRole("button", { name: "删除房间" }));
    expect(api.rooms.remove).not.toHaveBeenCalled();
    expect(onDeleted).not.toHaveBeenCalled();

    confirm.mockReturnValueOnce(true);
    fireEvent.click(screen.getByRole("button", { name: "删除房间" }));
    await waitFor(() => expect(api.rooms.remove).toHaveBeenCalledWith(7));
    expect(onDeleted).toHaveBeenCalledTimes(1);
  });

  it("成员提交失败时回读房间并保留错误提示", async () => {
    const updated = room({ memberIds: [1, 2] });
    const fresh = room({ memberIds: [1, 3] });
    vi.mocked(api.rooms.update).mockResolvedValue(updated);
    vi.mocked(api.rooms.addMember).mockRejectedValue(new Error("添加成员失败"));
    vi.mocked(api.rooms.list).mockResolvedValue([fresh]);
    const { onSaved } = renderDrawer();

    fireEvent.click(screen.getByRole("tab", { name: "成员" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "成员乙" }));
    fireEvent.click(screen.getByRole("button", { name: "保存修改" }));

    expect((await screen.findByRole("alert")).textContent).toContain("添加成员失败");
    expect(api.rooms.list).toHaveBeenCalledTimes(1);
    expect(onSaved).toHaveBeenCalledWith(fresh);
  });

  it("校验失败时不调用保存接口", async () => {
    renderDrawer();

    const name = screen.getByRole("textbox", { name: "名称" });
    fireEvent.change(name, { target: { value: "   " } });
    fireEvent.click(screen.getByRole("button", { name: "保存修改" }));

    expect((await screen.findByRole("alert")).textContent).toContain(
      "房间名称不能为空",
    );
    expect(api.rooms.update).not.toHaveBeenCalled();
  });

  it("来源区可创建并立即检查", async () => {
    const source: Source = {
      id: 3,
      roomId: 7,
      kind: "github",
      name: "主仓库",
      config: {
        repo: "octo/moon",
        token: "***",
        pollSecs: 300,
        allowlist: ["*"],
      },
      mode: "observe",
      rulesText: "",
      state: {},
      createdAt: 1,
      updatedAt: 1,
    };
    vi.mocked(api.rooms.sources.list).mockResolvedValue([source]);
    vi.mocked(api.rooms.sources.create).mockResolvedValue(source);
    vi.mocked(api.rooms.sources.poll).mockResolvedValue({
      source: {
        ...source,
        state: { lastPolledAt: 1_700_000_100_000 },
      },
      report: {
        issues: 1,
        comments: 0,
        candidates: 1,
        tasks: 0,
        delivered: 0,
        ignored: 0,
        rateLimited: false,
      },
    });
    renderDrawer();

    fireEvent.click(screen.getByRole("tab", { name: "来源" }));
    expect(await screen.findByText("主仓库")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "立即检查" }));
    expect(await screen.findByText(/检查完成：新 issue 1/)).toBeTruthy();
    expect(api.rooms.sources.poll).toHaveBeenCalledWith(3);

    fireEvent.click(screen.getByRole("button", { name: "新建来源" }));
    fireEvent.change(screen.getByRole("textbox", { name: "来源名称" }), {
      target: { value: "主仓库" },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "仓库" }), {
      target: { value: "octo/moon" },
    });
    fireEvent.change(screen.getByLabelText("令牌"), {
      target: { value: "secret" },
    });
    fireEvent.click(screen.getByRole("button", { name: "创建来源" }));

    await waitFor(() =>
      expect(api.rooms.sources.create).toHaveBeenCalledWith(7, {
        name: "主仓库",
        repo: "octo/moon",
        pollSecs: 300,
        mode: "observe",
        allowlist: [],
        rulesText: "",
        token: "secret",
      }),
    );
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: "创建来源" })).toBeNull(),
    );
  });
});
