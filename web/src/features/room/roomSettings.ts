import type {
  Room,
  RoomNoMentionMode,
  RoomPermissionMode,
} from "@moon/shared";
import type { RoomUpdateInput } from "../../api/client";

/** 房间设置分区顺序：抽屉导航与键盘循环的唯一来源。 */
export const ROOM_SETTINGS_SECTIONS = [
  { id: "overview", label: "概览" },
  { id: "members", label: "成员" },
  { id: "orchestration", label: "编排" },
  { id: "permissions", label: "权限" },
  { id: "directories", label: "目录" },
  { id: "sources", label: "来源" },
  { id: "archive", label: "归档" },
] as const;

export type RoomSettingsSectionId =
  (typeof ROOM_SETTINGS_SECTIONS)[number]["id"];

export const ROOM_SETTINGS_SECTION_ORDER = ROOM_SETTINGS_SECTIONS.map(
  (section) => section.id,
);

/** 与 shared 常量保持一致；web 不加载 shared 运行时。 */
const DISCUSSION_ROUNDS = { min: 1, max: 50 } as const;

/** 表单草稿：轮数保留输入字符串，提交时才转数字。 */
export interface RoomSettingsDraft {
  name: string;
  workspaceDirs: string[];
  memberIds: number[];
  noMentionMode: RoomNoMentionMode;
  discussionMaxRounds: string;
  permissionMode: RoomPermissionMode;
}

/** 从房间生成草稿；工作目录为空时回退到主目录。 */
export function draftFromRoom(room: Room): RoomSettingsDraft {
  const workspaceDirs =
    room.workspaceDirs.length > 0
      ? [...room.workspaceDirs]
      : room.workspaceDir.trim() === ""
        ? []
        : [room.workspaceDir];
  return {
    name: room.name,
    workspaceDirs,
    memberIds: [...room.memberIds],
    noMentionMode: room.noMentionMode,
    discussionMaxRounds: String(room.discussionMaxRounds),
    permissionMode: room.permissionMode,
  };
}

/** 默认项目即第一个工作目录；没有目录时为 null。 */
export function defaultProject(draft: RoomSettingsDraft): string | null {
  return draft.workspaceDirs[0] ?? null;
}

/** 把已存在的目录移到首位；未命中时保持原草稿。 */
export function setDefaultProject(
  draft: RoomSettingsDraft,
  directory: string,
): RoomSettingsDraft {
  const trimmed = directory.trim();
  if (!draft.workspaceDirs.includes(trimmed)) {
    return draft;
  }
  return {
    ...draft,
    workspaceDirs: [
      trimmed,
      ...draft.workspaceDirs.filter((item) => item !== trimmed),
    ],
  };
}

function normalizeDirectories(directories: string[]): string[] {
  const result: string[] = [];
  for (const directory of directories) {
    const trimmed = directory.trim();
    if (trimmed !== "" && !result.includes(trimmed)) {
      result.push(trimmed);
    }
  }
  return result;
}

/** 追加目录：去空、trim、去重并保持原顺序。 */
export function addWorkspaceDirs(
  draft: RoomSettingsDraft,
  directories: string[],
): RoomSettingsDraft {
  const next = normalizeDirectories([
    ...draft.workspaceDirs,
    ...directories,
  ]);
  return next.length === draft.workspaceDirs.length
    ? draft
    : { ...draft, workspaceDirs: next };
}

/** 移除目录；可以移除到空，由校验阻止保存。 */
export function removeWorkspaceDir(
  draft: RoomSettingsDraft,
  directory: string,
): RoomSettingsDraft {
  const next = draft.workspaceDirs.filter((item) => item !== directory);
  return next.length === draft.workspaceDirs.length
    ? draft
    : { ...draft, workspaceDirs: next };
}

/** 勾选/取消普通成员；主持人始终保留且不可切换。 */
export function toggleMember(
  draft: RoomSettingsDraft,
  agentId: number,
  moderatorId: number | null,
): RoomSettingsDraft {
  if (agentId === moderatorId) {
    return draft;
  }
  if (draft.memberIds.includes(agentId)) {
    return {
      ...draft,
      memberIds: draft.memberIds.filter((id) => id !== agentId),
    };
  }
  return { ...draft, memberIds: [...draft.memberIds, agentId] };
}

/** 成员差量：removed 永不包含主持人，added 为草稿新增 id。 */
export function memberChanges(
  room: Room,
  draft: RoomSettingsDraft,
  moderatorId: number | null,
): { added: number[]; removed: number[] } {
  const current = new Set(room.memberIds);
  const next = new Set(draft.memberIds);
  return {
    added: draft.memberIds.filter((id) => !current.has(id)),
    removed: room.memberIds.filter(
      (id) => !next.has(id) && id !== moderatorId,
    ),
  };
}

/** 校验草稿；返回 null 表示可提交。 */
export function validateRoomSettingsDraft(
  draft: RoomSettingsDraft,
): string | null {
  if (draft.name.trim() === "") {
    return "房间名称不能为空";
  }
  if (normalizeDirectories(draft.workspaceDirs).length === 0) {
    return "请至少选择一个工作空间目录。";
  }
  if (!/^\d+$/.test(draft.discussionMaxRounds.trim())) {
    return "讨论轮数必须是 1 到 50 的整数";
  }
  const rounds = Number(draft.discussionMaxRounds.trim());
  if (rounds < DISCUSSION_ROUNDS.min || rounds > DISCUSSION_ROUNDS.max) {
    return "讨论轮数必须是 1 到 50 的整数";
  }
  return null;
}

/** 房间 PATCH 输入；成员差量走独立接口，不进这里。 */
export function roomUpdateInput(
  draft: RoomSettingsDraft,
): RoomUpdateInput {
  return {
    name: draft.name.trim(),
    workspaceDirs: normalizeDirectories(draft.workspaceDirs),
    noMentionMode: draft.noMentionMode,
    discussionMaxRounds: Number(draft.discussionMaxRounds.trim()),
    permissionMode: draft.permissionMode,
  };
}

/** 分区键盘导航：上下循环，Home/End 到两端；其他键返回 null。 */
export function nextRoomSettingsSection(
  current: RoomSettingsSectionId,
  key: string,
): RoomSettingsSectionId | null {
  const order = ROOM_SETTINGS_SECTION_ORDER;
  const index = order.indexOf(current);
  const count = order.length;
  switch (key) {
    case "ArrowDown":
    case "ArrowRight":
      return order[(index + 1) % count];
    case "ArrowUp":
    case "ArrowLeft":
      return order[(index - 1 + count) % count];
    case "Home":
      return order[0];
    case "End":
      return order[count - 1];
    default:
      return null;
  }
}
