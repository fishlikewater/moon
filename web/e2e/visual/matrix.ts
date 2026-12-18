import { fileURLToPath } from "node:url";

/** 视觉基线覆盖的 7 个关键界面；顺序即截图报告顺序。 */
export interface VisualPage {
  readonly name: string;
  readonly path: string;
  /** 数据就绪后才会出现的容器；避免截到加载骨架。 */
  readonly readySelector: string;
  /** 容器内必须出现的一段固定文案。 */
  readonly readyText: string;
  /** 截图前需要写入 localStorage 的页面偏好。 */
  readonly storage?: Readonly<Record<string, string>>;
}

export const VISUAL_PAGES = [
  {
    name: "agents",
    path: "/agents",
    readySelector: ".agent-list",
    readyText: "视觉助手",
  },
  {
    name: "direct-chat",
    path: "/chat/room/20",
    readySelector: ".direct-page .message-list",
    readyText: "视觉助手",
  },
  {
    name: "room",
    path: "/rooms/1",
    readySelector: ".room-page .message-list",
    readyText: "先把截图基线补齐",
  },
  {
    name: "inbox",
    path: "/inbox",
    readySelector: ".inbox-sections",
    readyText: "需要你",
  },
  {
    name: "tasks",
    path: "/tasks",
    readySelector: ".tasks-page .task-board",
    readyText: "视觉任务：截图基线",
    storage: { "moon.tasks.view": "board" },
  },
  {
    name: "settings",
    path: "/settings",
    readySelector: ".settings-page #settings-appearance",
    readyText: "外观",
  },
  {
    name: "usage",
    path: "/usage",
    readySelector: ".usage-page .usage-totals",
    readyText: "运行数",
  },
] as const satisfies readonly VisualPage[];

export const VISUAL_THEMES = ["light", "dark", "midnight"] as const;
export type VisualTheme = (typeof VISUAL_THEMES)[number];

/** 宽屏为桌面常用宽度，窄屏覆盖侧栏折叠与单列布局。 */
export const VISUAL_VIEWPORTS = [
  { name: "wide", width: 1280, height: 900 },
  { name: "narrow", width: 420, height: 900 },
] as const;
export type VisualViewport = (typeof VISUAL_VIEWPORTS)[number];

/**
 * 固定时钟：2026-12-01 10:00 Asia/Shanghai。
 *
 * 夹具时间都相对它计算，页面里的「x 分钟前」不会随真实时间漂移。
 */
export const FIXED_NOW = Date.UTC(2026, 11, 1, 2, 0, 0);

export const baselineDir = fileURLToPath(new URL("./baseline/", import.meta.url));

export interface VisualCase {
  readonly page: (typeof VISUAL_PAGES)[number];
  readonly theme: VisualTheme;
  readonly viewport: VisualViewport;
  readonly path: string;
  readonly file: string;
}

export function baselineName(
  page: string,
  theme: VisualTheme,
  viewport: string,
): string {
  return `${page}-${theme}-${viewport}.png`;
}

/** 7 界面 × 3 主题 × 2 视口 = 42 个唯一基线。 */
export function visualMatrix(): VisualCase[] {
  return VISUAL_PAGES.flatMap((page) =>
    VISUAL_THEMES.flatMap((theme) =>
      VISUAL_VIEWPORTS.map((viewport) => ({
        page,
        theme,
        viewport,
        path: page.path,
        file: baselineName(page.name, theme, viewport.name),
      })),
    ),
  );
}
