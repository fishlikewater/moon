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
import { MemoryRouter, useLocation } from "react-router-dom";
import type { Room, RoomOverview } from "@moon/shared";
import { api } from "../api/client";
import RoomsPage from "./RoomsPage";

vi.mock("../api/client", () => ({
  api: {
    agents: { list: vi.fn() },
    rooms: {
      list: vi.fn(),
      overview: vi.fn(),
      remove: vi.fn(),
      create: vi.fn(),
      update: vi.fn(),
      archive: vi.fn(),
      restore: vi.fn(),
    },
    settings: { get: vi.fn() },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
  ROOM_DISCUSSION_ROUNDS: { min: 1, max: 50, fallback: 5 },
}));

function room(overrides: Partial<Room> = {}): Room {
  return {
    id: 1,
    name: "房间 A",
    roomType: "group",
    workspaceDir: "C:/tmp/room-a",
    workspaceDirs: ["C:/tmp/room-a"],
    moderatorAgentId: null,
    memberIds: [],
    noMentionMode: "mentioned",
    discussionMaxRounds: 5,
    permissionMode: "auto",
    createdAt: 1,
    lastActivityAt: null,
    ...overrides,
  };
}

function LocationProbe() {
  const location = useLocation();
  return <div data-testid="location">{location.pathname}</div>;
}

function renderPage(rooms: Room[], overviews: RoomOverview[] = []) {
  vi.mocked(api.agents.list).mockResolvedValue([]);
  vi.mocked(api.rooms.list).mockResolvedValue(rooms);
  vi.mocked(api.rooms.overview).mockResolvedValue(overviews);
  vi.mocked(api.rooms.remove).mockResolvedValue(undefined);
  vi.mocked(api.rooms.create).mockResolvedValue(room());
  vi.mocked(api.rooms.update).mockResolvedValue(room());
  vi.mocked(api.rooms.archive).mockResolvedValue(room());
  vi.mocked(api.rooms.restore).mockResolvedValue(room());
  vi.mocked(api.settings.get).mockRejectedValue(new Error("skip"));
  render(
    <MemoryRouter initialEntries={["/rooms"]}>
      <RoomsPage />
      <LocationProbe />
    </MemoryRouter>,
  );
}

async function openRowMenu(roomName: string): Promise<HTMLElement> {
  const row = (await screen.findByText(roomName)).closest("li");
  if (row === null) {
    throw new Error("房间行未渲染");
  }
  expect(row.getAttribute("aria-haspopup")).toBe("menu");
  const notPrevented = fireEvent.contextMenu(row, {
    clientX: 120,
    clientY: 160,
  });
  expect(notPrevented).toBe(false);
  return screen.findByRole("menu", { name: "房间操作" });
}

function menuLabels(menu: HTMLElement): (string | undefined)[] {
  return within(menu)
    .getAllByRole("menuitem")
    .map((item) => item.textContent?.trim());
}

describe("RoomsPage 右键菜单", () => {
  beforeEach(() => {
    vi.mocked(api.agents.list).mockReset();
    vi.mocked(api.rooms.list).mockReset();
    vi.mocked(api.rooms.remove).mockReset();
    vi.mocked(api.rooms.create).mockReset();
    vi.mocked(api.rooms.update).mockReset();
    vi.mocked(api.rooms.archive).mockReset();
    vi.mocked(api.rooms.restore).mockReset();
    vi.mocked(api.settings.get).mockReset();
    vi.spyOn(console, "warn").mockImplementation(() => {});
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("房间行的菜单顺序与可见操作一致", async () => {
    renderPage([room()]);

    const menu = await openRowMenu("房间 A");

    expect(menuLabels(menu)).toEqual(["进入房间", "编辑", "归档房间", "删除"]);
    expect(within(menu).getAllByRole("separator")).toHaveLength(1);
  });

  it("进入房间走路由导航", async () => {
    renderPage([room({ id: 5 })]);

    const menu = await openRowMenu("房间 A");
    fireEvent.click(within(menu).getByRole("menuitem", { name: "进入房间" }));

    await waitFor(() =>
      expect(screen.getByTestId("location").textContent).toBe("/rooms/5"),
    );
  });

  it("编辑复用现有房间表单", async () => {
    renderPage([room()]);

    const menu = await openRowMenu("房间 A");
    fireEvent.click(within(menu).getByRole("menuitem", { name: "编辑" }));

    const dialog = await screen.findByRole("dialog");
    expect(
      within(dialog).getByRole("heading", { name: "编辑房间" }).textContent,
    ).toBe("编辑房间");
    expect(
      (within(dialog).getByDisplayValue("房间 A") as HTMLInputElement).value,
    ).toBe("房间 A");
  });

  it("删除进行中时菜单删除项禁用", async () => {
    vi.spyOn(window, "confirm").mockReturnValue(true);
    renderPage([room({ id: 3 })]);
    let resolveRemove: () => void = () => {};
    vi.mocked(api.rooms.remove).mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          resolveRemove = resolve;
        }),
    );

    let menu = await openRowMenu("房间 A");
    fireEvent.click(within(menu).getByRole("menuitem", { name: "删除" }));
    await waitFor(() => expect(api.rooms.remove).toHaveBeenCalledWith(3));
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());

    menu = await openRowMenu("房间 A");
    const deleteItem = within(menu).getByRole("menuitem", { name: "删除" });
    expect(deleteItem.getAttribute("aria-disabled")).toBe("true");
    expect((deleteItem as HTMLButtonElement).disabled).toBe(true);

    resolveRemove();
    await waitFor(() => expect(api.rooms.list).toHaveBeenCalledTimes(2));
  });

  it("删除复用确认与接口调用", async () => {
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(true);
    renderPage([room({ id: 3 })]);

    const menu = await openRowMenu("房间 A");
    fireEvent.click(within(menu).getByRole("menuitem", { name: "删除" }));

    await waitFor(() => expect(api.rooms.remove).toHaveBeenCalledWith(3));
    expect(confirm).toHaveBeenCalledTimes(1);
  });

  it("新建房间选择全部伙伴响应后按 all 提交", async () => {
    renderPage([]);

    fireEvent.click(screen.getAllByRole("button", { name: "新建房间" })[0]!);
    fireEvent.change(screen.getByPlaceholderText(/例如：设计讨论间/), {
      target: { value: "广播房" },
    });
    fireEvent.change(screen.getByPlaceholderText(/输入本机绝对路径/), {
      target: { value: "E:/workspace/broadcast" },
    });
    fireEvent.click(screen.getByRole("button", { name: "添加" }));

    const all = screen.getByRole("radio", {
      name: /全部伙伴响应/,
    }) as HTMLInputElement;
    expect(all.checked).toBe(false);
    fireEvent.click(all);
    expect(all.checked).toBe(true);

    vi.mocked(api.rooms.create).mockResolvedValue(
      room({ name: "广播房", noMentionMode: "all" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "创建房间" }));

    await waitFor(() => expect(api.rooms.create).toHaveBeenCalledTimes(1));
    expect(vi.mocked(api.rooms.create).mock.calls[0]![0]).toMatchObject({
      name: "广播房",
      workspaceDirs: ["E:/workspace/broadcast"],
      noMentionMode: "all",
    });
  });

  it("编辑房间预选回复模式并在保存时携带 all", async () => {
    renderPage([room({ id: 9, noMentionMode: "all" })]);

    const menu = await openRowMenu("房间 A");
    fireEvent.click(within(menu).getByRole("menuitem", { name: "编辑" }));
    const dialog = await screen.findByRole("dialog");

    const all = within(dialog).getByRole("radio", {
      name: /全部伙伴响应/,
    }) as HTMLInputElement;
    expect(all.checked).toBe(true);

    fireEvent.click(within(dialog).getByRole("button", { name: "保存修改" }));

    await waitFor(() => expect(api.rooms.update).toHaveBeenCalledTimes(1));
    expect(vi.mocked(api.rooms.update).mock.calls[0]![0]).toBe(9);
    expect(vi.mocked(api.rooms.update).mock.calls[0]![1]).toMatchObject({
      noMentionMode: "all",
    });
  });

  it("列表徽标对三种回复模式显示对应文案", async () => {
    renderPage([
      room({ id: 1, name: "全部房", noMentionMode: "all" }),
      room({ id: 2, name: "仅提房", noMentionMode: "mentioned" }),
      room({ id: 3, name: "主持房", noMentionMode: "moderator" }),
    ]);

    expect(await screen.findByText("全部伙伴响应")).toBeTruthy();
    expect(screen.getByText("仅 @ 成员回复")).toBeTruthy();
    expect(screen.getByText("主持人自动接管")).toBeTruthy();
  });
});

describe("RoomsPage 状态徽标", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("房间行按概览渲染需要你徽标与未读数", async () => {
    const target = room({ id: 7, name: "未读房" });
    renderPage(
      [target],
      [
        {
          room: target,
          status: "needs_you",
          unreadCount: 3,
          pendingInteractionCount: 1,
          orphanedInteractionCount: 0,
          lastReadSeq: 1,
        },
      ],
    );

    const heading = await screen.findByRole("heading", { name: /未读房/ });
    const row = heading.closest("li");
    expect(row).not.toBeNull();
    expect(within(row as HTMLElement).getByText("需要你")).toBeTruthy();

    cleanup();
    const unread = room({ id: 8, name: "数字房" });
    renderPage(
      [unread],
      [
        {
          room: unread,
          status: "unread",
          unreadCount: 5,
          pendingInteractionCount: 0,
          orphanedInteractionCount: 0,
          lastReadSeq: 2,
        },
      ],
    );
    const unreadHeading = await screen.findByRole("heading", {
      name: /数字房/,
    });
    const unreadRow = unreadHeading.closest("li");
    expect(within(unreadRow as HTMLElement).getByText("5")).toBeTruthy();
  });
});

describe("RoomsPage 归档筛选", () => {
  beforeEach(() => {
    vi.mocked(api.agents.list).mockReset();
    vi.mocked(api.rooms.list).mockReset();
    vi.mocked(api.rooms.overview).mockReset();
    vi.mocked(api.rooms.remove).mockReset();
    vi.mocked(api.rooms.create).mockReset();
    vi.mocked(api.rooms.update).mockReset();
    vi.mocked(api.rooms.archive).mockReset();
    vi.mocked(api.rooms.restore).mockReset();
    vi.mocked(api.settings.get).mockReset();
    vi.spyOn(console, "warn").mockImplementation(() => {});
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("默认请求活跃房间，切换到已归档时带 archived 参数", async () => {
    renderPage([room({ id: 1, name: "活跃房" })]);
    await screen.findByText("活跃房");
    expect(api.rooms.list).toHaveBeenCalledWith(undefined, "active");

    vi.mocked(api.rooms.list).mockResolvedValue([
      room({ id: 2, name: "归档房", archivedAt: 123 }),
    ]);
    fireEvent.change(screen.getByLabelText("房间状态筛选"), {
      target: { value: "archived" },
    });

    const heading = await screen.findByRole("heading", { name: /归档房/ });
    expect(api.rooms.list).toHaveBeenLastCalledWith(undefined, "archived");
    expect(screen.queryByText("活跃房")).toBeNull();
    expect(
      within(heading.closest("li") as HTMLElement).getByText("已归档"),
    ).toBeTruthy();
  });

  it("已归档房间搜索无匹配时可清除全部筛选回到活跃列表", async () => {
    renderPage([room({ name: "活跃房" })]);
    await screen.findByText("活跃房");
    vi.mocked(api.rooms.list).mockResolvedValueOnce([room({ name: "归档房", archivedAt: 123 })]);
    fireEvent.change(screen.getByLabelText("房间状态筛选"), { target: { value: "archived" } });
    await screen.findByText("归档房");
    fireEvent.change(screen.getByLabelText("搜索房间"), { target: { value: "不存在" } });
    fireEvent.click(screen.getByRole("button", { name: "清除筛选" }));
    expect(await screen.findByText("活跃房")).toBeTruthy();
  });

  it("行内归档调用接口后从活跃列表移除该行", async () => {
    renderPage([room({ id: 3, name: "待归档房" })]);
    await screen.findByText("待归档房");
    vi.mocked(api.rooms.list).mockResolvedValue([]);

    fireEvent.click(
      screen.getByRole("button", { name: "归档房间 待归档房" }),
    );

    await waitFor(() => expect(api.rooms.archive).toHaveBeenCalledWith(3));
    await waitFor(() =>
      expect(api.rooms.list).toHaveBeenLastCalledWith(undefined, "active"),
    );
    expect(await screen.findByText("还没有房间，先创建一个。")).toBeTruthy();
    expect(screen.queryByText("待归档房")).toBeNull();
  });

  it("已归档视图提供恢复动作并在成功后重拉", async () => {
    renderPage([]);
    await screen.findByText("还没有房间，先创建一个。");

    vi.mocked(api.rooms.list).mockResolvedValue([
      room({ id: 4, name: "归档房", archivedAt: 99 }),
    ]);
    fireEvent.change(screen.getByLabelText("房间状态筛选"), {
      target: { value: "archived" },
    });
    await screen.findByRole("heading", { name: /归档房/ });
    expect(
      screen.queryByRole("button", { name: "归档房间 归档房" }),
    ).toBeNull();

    vi.mocked(api.rooms.list).mockResolvedValue([]);
    fireEvent.click(screen.getByRole("button", { name: "恢复房间 归档房" }));

    await waitFor(() => expect(api.rooms.restore).toHaveBeenCalledWith(4));
    await waitFor(() =>
      expect(api.rooms.list).toHaveBeenLastCalledWith(undefined, "archived"),
    );
    expect(await screen.findByText("没有已归档房间")).toBeTruthy();
  });

  it("归档失败显示错误并保留当前列表", async () => {
    renderPage([room({ id: 5, name: "失败房" })]);
    await screen.findByText("失败房");
    vi.mocked(api.rooms.archive).mockRejectedValue(new Error("归档失败"));

    fireEvent.click(screen.getByRole("button", { name: "归档房间 失败房" }));

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("归档失败");
    expect(screen.getByText("失败房")).toBeTruthy();
  });
});
