import { describe, expect, it } from "vitest";
import type { SearchMessageHit } from "@moon/shared";
import { buildRoomSearchItems, nextResultIndex } from "./roomSearch";

function hit(overrides: Partial<SearchMessageHit> = {}): SearchMessageHit {
  return {
    messageId: 7,
    roomId: 3,
    roomName: "发布房",
    roomType: "group",
    senderType: "agent",
    senderName: "小月",
    snippet: "先\u0001部署\u0002再验证",
    createdAt: 100,
    ...overrides,
  };
}

describe("buildRoomSearchItems", () => {
  it("保留消息 id、片段与发送者", () => {
    expect(buildRoomSearchItems([hit()])).toEqual([
      {
        id: "search-message-7",
        messageId: 7,
        snippet: "先\u0001部署\u0002再验证",
        senderName: "小月",
        createdAt: 100,
      },
    ]);
  });

  it("空命中返回空列表", () => {
    expect(buildRoomSearchItems([])).toEqual([]);
  });
});

describe("nextResultIndex", () => {
  it("循环移动且空列表回 0", () => {
    expect(nextResultIndex(0, 3, 1)).toBe(1);
    expect(nextResultIndex(2, 3, 1)).toBe(0);
    expect(nextResultIndex(0, 3, -1)).toBe(2);
    expect(nextResultIndex(0, 0, 1)).toBe(0);
  });
});
