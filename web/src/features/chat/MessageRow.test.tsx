// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Agent, Message } from "@moon/shared";
import { MessageRow } from "./MessageRow";

// Markdown 是懒加载重依赖；测试只关心行布局与操作入口。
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

function message(overrides: Partial<Message> = {}): Message {
  return {
    id: 1,
    roomId: 20,
    seq: 1,
    senderType: "agent",
    senderAgentId: 2,
    status: "final",
    kind: "reply",
    runId: null,
    content: "消息正文",
    taskId: null,
    createdAt: 1,
    ...overrides,
  };
}

function renderRow(
  overrides: Partial<Message> = {},
  runId: number | null = null,
): {
  onInspectRun: ReturnType<typeof vi.fn>;
  onLayoutChange: ReturnType<typeof vi.fn>;
  container: HTMLElement;
} {
  const onInspectRun = vi.fn();
  const onLayoutChange = vi.fn();
  const { container } = render(
    <MessageRow
      message={message(overrides)}
      agent={AGENT}
      runId={runId}
      isContinuation={false}
      onInspectRun={onInspectRun}
      onLayoutChange={onLayoutChange}
    />,
  );
  return { onInspectRun, onLayoutChange, container };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("MessageRow", () => {
  it("用户消息右对齐、智能体消息占满宽度", () => {
    const user = renderRow({ senderType: "user", senderAgentId: null });
    const userRow = user.container.querySelector(".msg");
    expect(userRow?.classList.contains("is-user")).toBe(true);
    expect(userRow?.classList.contains("msg-user")).toBe(true);
    cleanup();

    const agent = renderRow({ senderType: "agent" });
    const agentRow = agent.container.querySelector(".msg");
    expect(agentRow?.classList.contains("is-agent")).toBe(true);
    expect(agentRow?.classList.contains("msg-agent")).toBe(true);
  });

  it("进度消息是纯文本，不进 Markdown 渲染", () => {
    const { container } = renderRow({
      kind: "progress",
      content: "正在读取文件",
    });
    expect(container.querySelector(".is-progress")).not.toBeNull();
    expect(container.querySelector(".markdown-body")).toBeNull();
    const text = screen.getByText("正在读取文件");
    expect(text.classList.contains("muted")).toBe(true);
  });

  it("运行入口只在有 runId 时出现并回传运行号", () => {
    renderRow();
    expect(screen.queryByRole("button", { name: "运行详情" })).toBeNull();
    cleanup();

    const { onInspectRun } = renderRow({}, 41);
    fireEvent.click(screen.getByRole("button", { name: "运行详情" }));
    expect(onInspectRun).toHaveBeenCalledWith(41);
  });

  it("负 id 乐观用户消息显示发送中，失败后显示失败标记", () => {
    const { container } = renderRow({
      id: -1,
      senderType: "user",
      senderAgentId: null,
      status: "streaming",
      content: "乐观消息",
    });
    expect(screen.getByText("发送中…")).toBeTruthy();
    expect(screen.queryByText("生成中…")).toBeNull();
    expect(container.querySelector(".msg-streaming")).not.toBeNull();
    expect(screen.queryByRole("button", { name: "链接" })).toBeNull();
    fireEvent.contextMenu(container.querySelector(".msg") as HTMLElement);
    expect(
      screen.queryByRole("menuitem", { name: "复制消息链接" }),
    ).toBeNull();
    expect(screen.getByRole("menuitem", { name: "复制文本" })).toBeTruthy();

    cleanup();
    const failed = renderRow({
      id: -2,
      senderType: "user",
      senderAgentId: null,
      status: "failed",
      content: "失败消息",
    });
    expect(screen.getByText("失败")).toBeTruthy();
    expect(failed.container.querySelector(".msg-failed")).not.toBeNull();
  });

  it("右键菜单只有复制类与执行详情，没有回复/表情", () => {
    const { container } = renderRow({}, 41);
    const article = container.querySelector(".msg");
    expect(article).not.toBeNull();
    fireEvent.contextMenu(article as HTMLElement);

    expect(screen.getByRole("menuitem", { name: "复制文本" })).toBeTruthy();
    expect(screen.getByRole("menuitem", { name: "复制消息链接" })).toBeTruthy();
    expect(screen.getByRole("menuitem", { name: "执行详情" })).toBeTruthy();
    expect(screen.queryByRole("menuitem", { name: "回复" })).toBeNull();
    expect(screen.queryByRole("menuitem", { name: "👍" })).toBeNull();
  });
});
