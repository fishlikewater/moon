// @vitest-environment jsdom
import { createRef } from "react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { Agent, Message, RunActivity, TimelineEntry } from "@moon/shared";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  ChatTimeline,
  VIRTUALIZE_THRESHOLD,
} from "./ChatTimeline";
import { projectChatTimeline } from "./projection";

vi.mock("../../components/MarkdownContent", () => ({
  default: ({ text }: { text: string }) => (
    <p className="markdown-body">{text}</p>
  ),
}));

const AGENT: Agent = {
  id: 2,
  name: "小助手",
  persona: "负责回答。",
  harness: "fake",
  customHarnessId: null,
  workspaceDir: null,
  modelConfig: null,
  builtinRole: null,
  createdAt: 1,
};

function message(id: number): Message {
  return {
    id,
    roomId: 20,
    seq: id,
    senderType: "user",
    senderAgentId: null,
    status: "final",
    kind: "reply",
    runId: null,
    content: `消息 ${id}`,
    taskId: null,
    createdAt: id,
  };
}

function messageRow(id: number): TimelineEntry {
  return {
    kind: "message",
    key: `msg:${id}`,
    message: message(id),
    isContinuation: false,
    runId: null,
    durationMs: null,
  };
}

const activity: RunActivity = {
  runId: 7,
  seq: 1,
  kind: "tool",
  title: "读取文件",
  detail: null,
  at: 1,
};

function renderTimeline(rows: readonly TimelineEntry[]): void {
  render(
    <ChatTimeline
      rows={rows}
      agent={AGENT}
      activeRuns={{}}
      onInspectRun={() => {}}
      onLayoutChange={() => {}}
      listRef={createRef<HTMLDivElement>()}
      onScroll={() => {}}
      empty={<p>空对话</p>}
    />,
  );
}

beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(600);
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(800);
  // jsdom 不布局；虚拟化测量按固定行高，窗口上界才可确定。
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(
    function (this: HTMLElement) {
      return this.classList.contains("chat-virtual-row") ? 96 : 0;
    },
  );
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("ChatTimeline", () => {
  it("空时间线渲染空态；日期与活动组共用普通渲染", () => {
    renderTimeline([]);
    expect(screen.getByText("空对话")).toBeTruthy();
    cleanup();

    const now = Date.now();
    renderTimeline([
      { kind: "date", key: "day:1", dayKey: "today", at: now },
      messageRow(1),
      {
        kind: "activities",
        key: "run:7",
        runId: 7,
        activities: [activity],
        at: now,
      },
    ]);

    expect(screen.getByRole("separator").textContent).toBe("今天");
    expect(screen.getByText("消息 1")).toBeTruthy();
    expect(screen.getByRole("region", { name: "运行活动" })).toBeTruthy();
    expect(document.querySelector(".chat-virtual")).toBeNull();
  });

  it("直聊投影隐藏空失败智能体消息，保留系统失败提示", () => {
    const rows = projectChatTimeline({
      messages: [
        message(1),
        {
          ...message(2),
          senderType: "agent",
          senderAgentId: 2,
          status: "failed",
          content: "",
          runId: 5,
        },
        {
          ...message(3),
          senderType: "system",
          senderAgentId: null,
          content: "智能体「小助手」运行失败：boom",
        },
      ],
    });
    renderTimeline(rows);

    expect(document.getElementById("message-2")).toBeNull();
    expect(document.querySelector(".msg-failed")).toBeNull();
    expect(screen.getByText("智能体「小助手」运行失败：boom")).toBeTruthy();
    expect(screen.getByText("消息 1")).toBeTruthy();
  });

  it("低于阈值时普通渲染全部行", () => {
    const rows = Array.from(
      { length: VIRTUALIZE_THRESHOLD - 1 },
      (_, index) => messageRow(index + 1),
    );
    renderTimeline(rows);

    expect(document.querySelector(".chat-virtual")).toBeNull();
    expect(document.querySelectorAll(".msg")).toHaveLength(rows.length);
  });

  it("达到阈值时启用虚拟化，只挂载可视窗口内的行", () => {
    const rows = Array.from(
      { length: VIRTUALIZE_THRESHOLD },
      (_, index) => messageRow(index + 1),
    );
    renderTimeline(rows);

    expect(document.querySelector(".chat-virtual")).not.toBeNull();
    const mounted = document.querySelectorAll(".msg").length;
    expect(mounted).toBeGreaterThan(0);
    // 视口 600 / 估算 96 + 两侧 overscan 10，留出测量余量。
    expect(mounted).toBeLessThanOrEqual(40);
    expect(mounted).toBeLessThan(rows.length);
  });

  it("触摸只在手指下移（内容上滚）时通知用户上滚意图", () => {
    const onUserScroll = vi.fn();
    render(
      <ChatTimeline
        rows={[messageRow(1)]}
        agent={AGENT}
        activeRuns={{}}
        onInspectRun={() => {}}
        onLayoutChange={() => {}}
        listRef={createRef<HTMLDivElement>()}
        onScroll={() => {}}
        onUserScroll={onUserScroll}
        empty={<p>空对话</p>}
      />,
    );
    const list = document.querySelector(".message-list") as HTMLElement;

    // 手指上移：内容向更晚消息滚动，不应取消贴底。
    fireEvent.touchStart(list, { touches: [{ clientY: 100 }] });
    fireEvent.touchMove(list, { touches: [{ clientY: 60 }] });
    expect(onUserScroll).not.toHaveBeenCalled();

    // 手指下移：内容向更早消息滚动，立即通知上滚意图。
    fireEvent.touchMove(list, { touches: [{ clientY: 140 }] });
    expect(onUserScroll).toHaveBeenCalledWith(true);
  });

  it("运行中只有最后一个活动行显示流式活动状态", () => {
    const reasoningRow = (seq: number): TimelineEntry => ({
      kind: "activities",
      key: `run:7:${seq}`,
      runId: 7,
      activities: [
        {
          runId: 7,
          seq,
          kind: "reasoning",
          title: "思考",
          detail: `推理 ${seq}`,
          at: seq,
        },
      ],
      at: seq,
    });
    render(
      <ChatTimeline
        rows={[reasoningRow(1), reasoningRow(2)]}
        agent={AGENT}
        activeRuns={{ 7: { runId: 7, agentId: 2 } }}
        onInspectRun={() => {}}
        onLayoutChange={() => {}}
        listRef={createRef<HTMLDivElement>()}
        onScroll={() => {}}
        empty={<p>空对话</p>}
      />,
    );

    const heads = document.querySelectorAll(".activity-reasoning-head");
    expect(heads).toHaveLength(2);
    expect(heads[0]!.querySelector(".activity-label")?.textContent).toBe("思考");
    expect(heads[0]!.querySelector(".activity-reasoning-preview")).toBeNull();
    expect(heads[1]!.querySelector(".activity-label")?.textContent).toBe(
      "正在思考",
    );
    expect(
      heads[1]!.querySelector(".activity-reasoning-preview")?.textContent,
    ).toBe("推理 2");
  });
});

describe("ChatTimeline 消息定位", () => {
  it("jumpToMessageId 滚动到目标并应用高亮", () => {
    const scroll = vi.fn();
    Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
      value: scroll,
      configurable: true,
    });
    render(
      <ChatTimeline
        rows={[messageRow(1), messageRow(2), messageRow(3)]}
        agent={AGENT}
        activeRuns={{}}
        onInspectRun={() => {}}
        onLayoutChange={() => {}}
        listRef={createRef<HTMLDivElement>()}
        onScroll={() => {}}
        jumpToMessageId={2}
        flashMessageId={2}
        empty={<p>空对话</p>}
      />,
    );

    expect(document.getElementById("message-2")?.className).toContain(
      "is-flash",
    );
    expect(document.getElementById("message-1")?.className).not.toContain(
      "is-flash",
    );
    expect(scroll).toHaveBeenCalled();
  });
});
