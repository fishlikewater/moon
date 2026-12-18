/**
 * 应用外壳导航的纯逻辑：路径分组、导航项与侧栏折叠状态存储。
 *
 * 这些函数不依赖 React，便于直接测试抽屉/折叠在存储异常时的降级行为。
 */

export type ShellSection =
  | "inbox"
  | "models"
  | "harnesses"
  | "agents"
  | "rooms"
  | "tasks"
  | "workflows"
  | "sessions"
  | "usage"
  | "settings";

export interface ShellNavItem {
  section: ShellSection;
  to: string;
  label: string;
  group: "main" | "history" | "connections" | "footer";
  keywords?: string;
}

export const SHELL_NAV_ITEMS: readonly ShellNavItem[] = [
  { section: "inbox", to: "/inbox", label: "收件箱", group: "main" },
  { section: "rooms", to: "/rooms", label: "房间", group: "main", keywords: "rooms 房间 列表" },
  { section: "tasks", to: "/tasks", label: "任务", group: "main", keywords: "tasks 任务 列表" },
  { section: "agents", to: "/agents", label: "智能体", group: "main", keywords: "agents 智能体 列表" },
  { section: "workflows", to: "/workflows", label: "工作流", group: "history" },
  { section: "sessions", to: "/sessions", label: "会话", group: "history" },
  { section: "usage", to: "/usage", label: "用量", group: "history" },
  { section: "models", to: "/models", label: "模型", group: "connections" },
  { section: "harnesses", to: "/harnesses", label: "Harness", group: "connections" },
  { section: "settings", to: "/settings", label: "设置", group: "footer", keywords: "settings 设置 配置" },
];

export const SIDEBAR_COLLAPSED_KEY = "moon.sidebar.collapsed";
export const SIDEBAR_DIRECTS_COLLAPSED_KEY = "moon.sidebar.directs.collapsed";

/** 把当前路径归到唯一导航分组；未知路径按默认首页处理。 */
export function activeSection(pathname: string): ShellSection {
  return SHELL_NAV_ITEMS.find(({ to }) =>
    pathname === to || pathname.startsWith(`${to}/`),
  )?.section ?? "agents";
}

export function sectionLabel(section: ShellSection): string {
  return SHELL_NAV_ITEMS.find((item) => item.section === section)?.label ?? "智能体";
}

type SidebarStorage = Pick<Storage, "getItem" | "setItem">;

function browserStorage(): SidebarStorage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

/** 读取折叠状态；无存储、存储不可用或值非法时一律回退为展开。 */
export function readSidebarCollapsed(
  storage: SidebarStorage | null = browserStorage(),
): boolean {
  return readFlag(SIDEBAR_COLLAPSED_KEY, storage);
}

/** 写入折叠状态；写入失败不影响界面切换。 */
export function writeSidebarCollapsed(
  collapsed: boolean,
  storage: SidebarStorage | null = browserStorage(),
): void {
  writeFlag(SIDEBAR_COLLAPSED_KEY, collapsed, storage);
}

/** 侧栏「对话」分组的折叠状态；语义与主导航折叠一致。 */
export function readSidebarDirectsCollapsed(
  storage: SidebarStorage | null = browserStorage(),
): boolean {
  return readFlag(SIDEBAR_DIRECTS_COLLAPSED_KEY, storage);
}

export function writeSidebarDirectsCollapsed(
  collapsed: boolean,
  storage: SidebarStorage | null = browserStorage(),
): void {
  writeFlag(SIDEBAR_DIRECTS_COLLAPSED_KEY, collapsed, storage);
}

function readFlag(key: string, storage: SidebarStorage | null): boolean {
  try {
    return storage?.getItem(key) === "1";
  } catch {
    return false;
  }
}

function writeFlag(
  key: string,
  value: boolean,
  storage: SidebarStorage | null,
): void {
  try {
    storage?.setItem(key, value ? "1" : "0");
  } catch {
    // 隐私模式或配额异常时放弃持久化，本次会话仍按内存状态切换。
  }
}
