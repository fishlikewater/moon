import { describe, expect, it } from "vitest";
import {
  buildCommandItems,
  buildSearchItems,
  filterCommands,
  formatSearchTime,
  nextIndex,
  parseHighlightedSnippet,
  stripSnippetMarkers,
  type CommandEntities,
} from "./commandPalette";
import type { SearchResponse } from "@moon/shared";

const ENTITIES: CommandEntities = {
  rooms: [
    { id: 1, name: "设计讨论" },
    { id: 2, name: "发布筹备" },
  ],
  agents: [
    { id: 10, name: "小月" },
    { id: 11, name: "阿蓝" },
  ],
  tasks: [{ id: 100, title: "整理验收清单", roomId: 1 }],
};

describe("buildCommandItems", () => {
  it("可按原名称或路径名进入每个导航页面，包括收起的页面", () => {
    const items = buildCommandItems(ENTITIES);
    for (const [query, path] of Object.entries({
      收件箱: "/inbox", 房间: "/rooms", 任务: "/tasks", 智能体: "/agents",
      工作流: "/workflows", 会话: "/sessions", 用量: "/usage", 模型: "/models",
      Harness: "/harnesses", 设置: "/settings", workflows: "/workflows",
    })) {
      const pages = filterCommands(items, query).filter((item) => item.group === "页面");
      expect(pages.map((item) => item.to)).toContain(path);
    }
    expect(filterCommands(items, "")).toHaveLength(12);
  });

  it("包含动作、页面、房间、任务与智能体五组", () => {
    const items = buildCommandItems(ENTITIES);
    const groups = new Set(items.map((item) => item.group));
    expect([...groups].sort()).toEqual(
      ["动作", "页面", "房间", "任务", "智能体"].sort(),
    );
    expect(items.find((item) => item.id === "action-new-room")?.action).toBe(
      "new-room",
    );
    expect(items.find((item) => item.id === "room-2")?.to).toBe("/rooms/2");
  });
});

describe("filterCommands", () => {
  it("空查询先显示动作与页面", () => {
    const result = filterCommands(buildCommandItems(ENTITIES), "");
    expect(result.slice(0, 2).every((item) => item.group === "动作")).toBe(true);
    expect(result.some((item) => item.group === "页面")).toBe(true);
  });

  it("按标签与关键字过滤，多关键词全部命中", () => {
    const items = buildCommandItems(ENTITIES);
    expect(filterCommands(items, "设计")[0]?.label).toBe("设计讨论");
    expect(filterCommands(items, "room 发布")[0]?.label).toBe("发布筹备");
    expect(filterCommands(items, "任务 验收")[0]?.label).toBe("整理验收清单");
    expect(filterCommands(items, "不存在的词")).toEqual([]);
  });

  it("前缀匹配优先于包含匹配", () => {
    const items = [
      {
        id: "contains",
        label: "打开设置",
        group: "动作" as const,
        keywords: "",
      },
      {
        id: "prefix",
        label: "设置",
        group: "页面" as const,
        keywords: "",
      },
    ];
    expect(filterCommands(items, "设置")[0]?.id).toBe("prefix");
  });

  it("按 limit 截断", () => {
    expect(filterCommands(buildCommandItems(ENTITIES), "", 3).length).toBe(3);
  });
});

describe("nextIndex", () => {
  it("循环移动且空列表回 0", () => {
    expect(nextIndex(0, 3, 1)).toBe(1);
    expect(nextIndex(2, 3, 1)).toBe(0);
    expect(nextIndex(0, 3, -1)).toBe(2);
    expect(nextIndex(0, 0, 1)).toBe(0);
  });
});

const SEARCH_RESPONSE: SearchResponse = {
  query: "部署",
  messages: [
    {
      messageId: 7,
      roomId: 3,
      roomName: "发布房",
      roomType: "group",
      senderType: "agent",
      senderName: "小月",
      snippet: "先部署再验证",
      createdAt: Date.UTC(2026, 11, 4, 10, 30),
    },
    {
      messageId: 8,
      roomId: 4,
      roomName: "小月",
      roomType: "direct",
      senderType: "user",
      senderName: null,
      snippet: "部署直聊",
      createdAt: Date.UTC(2026, 11, 4, 11, 0),
    },
  ],
  tasks: [
    {
      taskId: 11,
      roomId: 3,
      roomName: "发布房",
      roomType: "group",
      title: "上线检查",
      status: "backlog",
      snippet: "上线部署清单",
      updatedAt: Date.UTC(2026, 11, 4, 9, 0),
    },
  ],
  sessions: [
    {
      sessionId: 21,
      roomId: 3,
      roomName: "发布房",
      roomType: "group",
      agentId: 5,
      agentName: "小月",
      harness: "zcode",
      status: "active",
      lastUsedAt: Date.UTC(2026, 11, 3, 8, 0),
      createdAt: Date.UTC(2026, 11, 1, 8, 0),
      snippet: "发布房 · 小月 · zcode",
    },
  ],
};

describe("buildSearchItems", () => {
  it("把三类命中转换为搜索分组与跳转目标", () => {
    const items = buildSearchItems(SEARCH_RESPONSE);
    expect(items.map((item) => item.id)).toEqual([
      "search-message-7",
      "search-message-8",
      "search-task-11",
      "search-session-21",
    ]);
    expect(items.every((item) => item.group === "搜索")).toBe(true);
    expect(items[0]?.to).toBe("/rooms/3?messageId=7");
    expect(items[1]?.to).toBe("/chat/room/4?messageId=8");
    expect(items[2]?.to).toBe("/tasks?taskId=11");
    expect(items[3]?.to).toBe("/sessions?sessionId=21");
    expect(items[0]?.label).toBe("先部署再验证");
    expect(items[0]?.detail).toContain("发布房");
    expect(items[3]?.label).toBe("小月 · zcode");
  });

  it("空响应不产生条目", () => {
    expect(
      buildSearchItems({ query: "", messages: [], tasks: [], sessions: [] }),
    ).toEqual([]);
  });
});

describe("parseHighlightedSnippet", () => {
  it("拆分命中与普通片段", () => {
    expect(parseHighlightedSnippet("先部署再验证")).toEqual([
      { text: "先", match: false },
      { text: "部署", match: true },
      { text: "再验证", match: false },
    ]);
  });

  it("未配对标记按普通文本处理", () => {
    expect(parseHighlightedSnippet("孤立标记")).toEqual([
      { text: "孤立", match: false },
      { text: "标记", match: true },
    ]);
    expect(stripSnippetMarkers("孤立标记")).toBe("孤立标记");
  });
});

describe("formatSearchTime", () => {
  const now = new Date(2026, 11, 4, 12, 0);
  it("当年只显示月日与时分", () => {
    expect(formatSearchTime(new Date(2026, 11, 4, 9, 5).getTime(), now)).toBe(
      "12-04 09:05",
    );
  });

  it("跨年补年份", () => {
    expect(formatSearchTime(new Date(2025, 0, 2, 3, 4).getTime(), now)).toBe(
      "2025-01-02 03:04",
    );
  });
});
