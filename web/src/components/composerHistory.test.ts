import { describe, expect, it } from "vitest";
import type { Message } from "@moon/shared";
import {
  buildPromptHistory,
  sideChatDraft,
  stepPromptHistory,
} from "./composerHistory";

function message(
  id: number,
  content: string,
  overrides: Partial<Message> = {},
): Message {
  return {
    id,
    roomId: 1,
    seq: id,
    senderType: "user",
    senderAgentId: null,
    status: "final",
    kind: "reply",
    runId: null,
    content,
    taskId: null,
    createdAt: id,
    ...overrides,
  };
}

describe("buildPromptHistory", () => {
  it("只保留用户提示，最新在前并跳过空白", () => {
    const history = buildPromptHistory([
      message(1, "第一条"),
      message(2, "   "),
      message(3, "智能体回复", { senderType: "agent", senderAgentId: 7 }),
      message(4, "第二条"),
    ]);

    expect(history).toEqual(["第二条", "第一条"]);
  });

  it("合并相邻重复但保留隔开的相同内容", () => {
    const history = buildPromptHistory([
      message(1, "重复"),
      message(2, "重复"),
      message(3, "中间"),
      message(4, "重复"),
    ]);

    expect(history).toEqual(["重复", "中间", "重复"]);
  });

  it("按 limit 截断且 trim 后入历史", () => {
    const history = buildPromptHistory(
      [message(1, " 一 "), message(2, " 二 "), message(3, " 三 ")],
      2,
    );

    expect(history).toEqual(["三", "二"]);
  });

  it("空消息列表返回空历史", () => {
    expect(buildPromptHistory([])).toEqual([]);
  });
});

describe("stepPromptHistory", () => {
  const history = ["最新", "中间", "最旧"];

  it("从草稿进入历史取最新一条", () => {
    expect(stepPromptHistory(history, -1, "", "up")).toEqual({
      cursor: 0,
      draft: "",
      text: "最新",
    });
  });

  it("连续向上取更早，到最旧后不再处理", () => {
    expect(stepPromptHistory(history, 0, "", "up")?.text).toBe("中间");
    expect(stepPromptHistory(history, 1, "", "up")?.text).toBe("最旧");
    expect(stepPromptHistory(history, 2, "", "up")).toBeNull();
  });

  it("向下逐条前进并在越过最新后恢复草稿", () => {
    expect(stepPromptHistory(history, 2, "草稿", "down")).toEqual({
      cursor: 1,
      draft: "草稿",
      text: "中间",
    });
    expect(stepPromptHistory(history, 1, "草稿", "down")?.text).toBe("最新");
    expect(stepPromptHistory(history, 0, "草稿", "down")).toEqual({
      cursor: -1,
      draft: "草稿",
      text: "草稿",
    });
  });

  it("未进入历史时向下不处理", () => {
    expect(stepPromptHistory(history, -1, "", "down")).toBeNull();
  });

  it("空历史不处理", () => {
    expect(stepPromptHistory([], -1, "", "up")).toBeNull();
    expect(stepPromptHistory([], 0, "", "down")).toBeNull();
  });
});

describe("sideChatDraft", () => {
  it("生成引用块并保留空行，不自动追加指令", () => {
    expect(sideChatDraft("  结论\n第二行  ")).toBe("> 结论 第二行\n\n");
  });

  it("超过 500 字截断并加省略号", () => {
    const draft = sideChatDraft("字".repeat(600));

    expect(draft.startsWith("> ")).toBe(true);
    expect(draft.endsWith("…\n\n")).toBe(true);
    expect(Array.from(draft).length).toBe(2 + 500 + 1 + 2);
  });
});
