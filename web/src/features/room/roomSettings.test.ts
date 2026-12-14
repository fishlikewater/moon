import { describe, expect, it } from "vitest";
import type { Room } from "@moon/shared";
import {
  addWorkspaceDirs,
  defaultProject,
  draftFromRoom,
  memberChanges,
  nextRoomSettingsSection,
  removeWorkspaceDir,
  ROOM_SETTINGS_SECTION_ORDER,
  roomUpdateInput,
  setDefaultProject,
  toggleMember,
  validateRoomSettingsDraft,
} from "./roomSettings";

function room(overrides: Partial<Room> = {}): Room {
  return {
    id: 1,
    name: "房间 A",
    roomType: "group",
    workspaceDir: "C:/work/a",
    workspaceDirs: ["C:/work/a", "C:/work/b"],
    moderatorAgentId: 1,
    memberIds: [1, 2, 3],
    noMentionMode: "mentioned",
    discussionMaxRounds: 5,
    permissionMode: "auto",
    createdAt: 1,
    lastActivityAt: null,
    ...overrides,
  };
}

describe("房间设置草稿", () => {
  it("分区顺序固定，键盘导航循环到两端", () => {
    expect(ROOM_SETTINGS_SECTION_ORDER).toEqual([
      "overview",
      "members",
      "orchestration",
      "permissions",
      "directories",
      "sources",
      "archive",
    ]);
    expect(nextRoomSettingsSection("overview", "ArrowDown")).toBe("members");
    expect(nextRoomSettingsSection("archive", "ArrowDown")).toBe("overview");
    expect(nextRoomSettingsSection("overview", "ArrowUp")).toBe("archive");
    expect(nextRoomSettingsSection("members", "Home")).toBe("overview");
    expect(nextRoomSettingsSection("members", "End")).toBe("archive");
    expect(nextRoomSettingsSection("members", "Enter")).toBeNull();
  });

  it("从房间生成草稿并在目录为空时回退主目录", () => {
    const draft = draftFromRoom(room());
    expect(draft).toEqual({
      name: "房间 A",
      workspaceDirs: ["C:/work/a", "C:/work/b"],
      memberIds: [1, 2, 3],
      noMentionMode: "mentioned",
      discussionMaxRounds: "5",
      permissionMode: "auto",
    });
    expect(defaultProject(draft)).toBe("C:/work/a");
    expect(
      draftFromRoom(room({ workspaceDirs: [], workspaceDir: "C:/only" }))
        .workspaceDirs,
    ).toEqual(["C:/only"]);
  });

  it("选择第二个目录后它成为默认项目且不重复", () => {
    const draft = setDefaultProject(draftFromRoom(room()), "C:/work/b");
    expect(draft.workspaceDirs).toEqual(["C:/work/b", "C:/work/a"]);
    expect(defaultProject(draft)).toBe("C:/work/b");
    expect(setDefaultProject(draft, "C:/missing")).toBe(draft);
  });

  it("添加目录 trim、去空、去重并保持顺序；移除后下一个成为默认", () => {
    const draft = addWorkspaceDirs(draftFromRoom(room()), [
      " C:/work/c ",
      "C:/work/a",
      "",
    ]);
    expect(draft.workspaceDirs).toEqual([
      "C:/work/a",
      "C:/work/b",
      "C:/work/c",
    ]);
    const removed = removeWorkspaceDir(draft, "C:/work/a");
    expect(removed.workspaceDirs).toEqual(["C:/work/b", "C:/work/c"]);
    expect(defaultProject(removed)).toBe("C:/work/b");
  });

  it("主持人不可取消，普通成员可切换", () => {
    const draft = draftFromRoom(room());
    expect(toggleMember(draft, 1, 1)).toBe(draft);
    expect(toggleMember(draft, 2, 1).memberIds).toEqual([1, 3]);
    expect(toggleMember(draft, 4, 1).memberIds).toEqual([1, 2, 3, 4]);
  });

  it("成员差量排除主持人，只返回新增与移除的普通成员", () => {
    const draft = {
      ...draftFromRoom(room()),
      memberIds: [1, 3, 4],
    };
    expect(memberChanges(room(), draft, 1)).toEqual({
      added: [4],
      removed: [2],
    });
  });

  it("校验名称、目录与轮数边界", () => {
    const base = draftFromRoom(room());
    expect(validateRoomSettingsDraft(base)).toBeNull();
    expect(
      validateRoomSettingsDraft({ ...base, name: "   " }),
    ).toBe("房间名称不能为空");
    expect(
      validateRoomSettingsDraft({ ...base, workspaceDirs: [] }),
    ).toBe("请至少选择一个工作空间目录。");
    expect(
      validateRoomSettingsDraft({ ...base, workspaceDirs: ["  "] }),
    ).toBe("请至少选择一个工作空间目录。");
    for (const rounds of ["0", "51", "2.5", ""]) {
      expect(
        validateRoomSettingsDraft({ ...base, discussionMaxRounds: rounds }),
      ).toBe("讨论轮数必须是 1 到 50 的整数");
    }
  });

  it("PATCH payload 不携带成员，轮数转数字且名称目录 trim", () => {
    const draft = {
      ...draftFromRoom(room()),
      name: "  改名  ",
      workspaceDirs: [" C:/work/b ", "C:/work/a", "C:/work/b"],
      noMentionMode: "all" as const,
      discussionMaxRounds: "8",
      permissionMode: "full" as const,
    };
    expect(roomUpdateInput(draft)).toEqual({
      name: "改名",
      workspaceDirs: ["C:/work/b", "C:/work/a"],
      noMentionMode: "all",
      discussionMaxRounds: 8,
      permissionMode: "full",
    });
    expect("memberIds" in roomUpdateInput(draft)).toBe(false);
  });
});
