// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent, Message } from "@moon/shared";
import { MessageRow, isSystemBlock, isSystemMarkdown } from "./MessageRow";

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

beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
});

afterEach(() => {
  vi.unstubAllGlobals();
});

const EMPTY_NAMES: ReadonlyMap<number, string> = new Map();
const EMPTY_MENTIONS: readonly string[] = [];
const NOOP = () => {};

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

interface RenderOptions {
  overrides?: Partial<Message>;
  runId?: number | null;
  capabilities?: boolean;
  direct?: boolean;
  threadReplyCount?: number;
  withThreadActions?: boolean;
  deletedLabel?: string;
}

function renderRow({
  overrides = {},
  runId = null,
  capabilities = false,
  direct = true,
  threadReplyCount = 0,
  withThreadActions = false,
  deletedLabel,
}: RenderOptions = {}): {
  onInspectRun: ReturnType<typeof vi.fn>;
  onCopy: ReturnType<typeof vi.fn>;
  onOpenThread: ReturnType<typeof vi.fn>;
  onDelete: ReturnType<typeof vi.fn>;
  onRestore: ReturnType<typeof vi.fn>;
  container: HTMLElement;
} {
  const onInspectRun = vi.fn();
  const onCopy = vi.fn();
  const onOpenThread = vi.fn();
  const onDelete = vi.fn();
  const onRestore = vi.fn();
  const current = message(overrides);
  const { container } = render(
    <MessageRow
      message={current}
      name={current.senderType === "user" ? "我" : AGENT.name}
      isContinuation={false}
      isModerator={false}
      moderatorId={null}
      agentNameById={EMPTY_NAMES}
      quoted={undefined}
      quotedName={null}
      replyToId={null}
      mentionNames={EMPTY_MENTIONS}
      durationMs={null}
      runId={runId}
      onInspectRun={onInspectRun}
      onReply={NOOP}
      onSideChat={NOOP}
      onCopy={onCopy}
      onCopyLink={NOOP}
      onToggleReaction={NOOP}
      onJumpToMessage={NOOP}
      copied={false}
      copiedLink={false}
      reactionBusy={false}
      flash={false}
      onLayoutChange={NOOP}
      canReply={capabilities}
      canReact={capabilities}
      canSideChat={capabilities}
      alwaysShowActions
      direct={direct}
      threadReplyCount={threadReplyCount}
      onOpenThread={withThreadActions ? onOpenThread : undefined}
      onDelete={withThreadActions ? onDelete : undefined}
      onRestore={withThreadActions ? onRestore : undefined}
      deletedLabel={deletedLabel}
    />,
  );
  return {
    onInspectRun,
    onCopy,
    onOpenThread,
    onDelete,
    onRestore,
    container,
  };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("MessageRow（共享消息行）", () => {
  it("阶段总结按普通文本直接输出，不显示徽标", () => {
    renderRow({ overrides: { kind: "progress", content: "正在整理资料" } });

    expect(screen.getByText("正在整理资料")).toBeTruthy();
    expect(screen.queryByText("阶段总结")).toBeNull();
  });

  it("用户消息右对齐、智能体消息占满宽度", () => {
    const user = renderRow({ overrides: { senderType: "user", senderAgentId: null } });
    const userRow = user.container.querySelector(".msg");
    expect(userRow?.classList.contains("is-user")).toBe(true);
    expect(userRow?.classList.contains("msg-user")).toBe(true);
    cleanup();

    const agent = renderRow();
    const agentRow = agent.container.querySelector(".msg");
    expect(agentRow?.classList.contains("is-agent")).toBe(true);
    expect(agentRow?.classList.contains("msg-agent")).toBe(true);
  });

  it("进度消息直接输出纯文本，不进 Markdown 渲染", () => {
    const { container } = renderRow({
      overrides: { kind: "progress", content: "正在读取文件" },
    });
    expect(container.querySelector(".is-progress")).toBeNull();
    expect(container.querySelector(".markdown-body")).toBeNull();
    expect(screen.getByText("正在读取文件")).toBeTruthy();
  });

  it("能力关闭时只有复制/链接入口，不显示执行详情按钮", () => {
    const { onInspectRun, container } = renderRow({ runId: 41 });

    expect(screen.getByRole("button", { name: "复制" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "链接" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "回复" })).toBeNull();
    expect(screen.queryByRole("button", { name: "边聊" })).toBeNull();
    expect(screen.queryByRole("button", { name: "表情" })).toBeNull();
    expect(screen.queryByRole("button", { name: "执行详情" })).toBeNull();
    expect(container.querySelector(".msg-inspect")).toBeNull();
    expect(container.querySelector(".msg-run")).toBeNull();
    expect(onInspectRun).not.toHaveBeenCalled();
  });

  it("能力开启时渲染回复/边聊/表情（房间路径）", () => {
    renderRow({ capabilities: true, runId: 41 });
    expect(screen.getByRole("button", { name: "回复" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "与 小助手 边聊" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "添加表情反应" })).toBeTruthy();
  });

  it("负 id 乐观用户消息显示发送中，且没有链接入口", () => {
    const { container } = renderRow({
      overrides: {
        id: -1,
        senderType: "user",
        senderAgentId: null,
        status: "streaming",
        content: "乐观消息",
      },
    });
    expect(screen.getByText("发送中…")).toBeTruthy();
    expect(screen.queryByText("生成中")).toBeNull();
    expect(container.querySelector(".msg-streaming")).not.toBeNull();
    expect(screen.queryByRole("button", { name: "链接" })).toBeNull();

    fireEvent.contextMenu(container.querySelector(".msg") as HTMLElement);
    expect(
      screen.queryByRole("menuitem", { name: "复制消息链接" }),
    ).toBeNull();
    expect(screen.getByRole("menuitem", { name: "复制文本" })).toBeTruthy();
  });

  it("右键菜单只有复制类与执行详情，没有回复/表情", () => {
    const { container, onInspectRun } = renderRow({ runId: 41 });
    fireEvent.contextMenu(container.querySelector(".msg") as HTMLElement);

    expect(screen.getByRole("menuitem", { name: "复制文本" })).toBeTruthy();
    expect(screen.getByRole("menuitem", { name: "复制消息链接" })).toBeTruthy();
    expect(screen.getByRole("menuitem", { name: "执行详情" })).toBeTruthy();
    expect(screen.queryByRole("menuitem", { name: "回复" })).toBeNull();
    expect(screen.queryByRole("menuitem", { name: "👍" })).toBeNull();

    fireEvent.click(screen.getByRole("menuitem", { name: "执行详情" }));
    expect(onInspectRun).toHaveBeenCalledWith(41);
  });

  it("长终态智能体回复默认折叠，可展开与收起", () => {
    const long = "长".repeat(1300);
    const { container } = renderRow({ overrides: { content: long } });

    expect(container.querySelector(".msg-markdown.is-collapsed")).not.toBeNull();
    fireEvent.click(
      screen.getByRole("button", { name: "展开全文（共 1300 字）" }),
    );
    expect(container.querySelector(".msg-markdown.is-collapsed")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "收起" }));
    expect(container.querySelector(".msg-markdown.is-collapsed")).not.toBeNull();
  });

  it("失败消息带失败状态标记", () => {
    const { container } = renderRow({
      overrides: { status: "failed", content: "运行失败" },
    });
    expect(screen.getByText("失败")).toBeTruthy();
    expect(container.querySelector(".msg-failed")).not.toBeNull();
  });

  it("空失败智能体消息不渲染空行", () => {
    const { container } = renderRow({
      overrides: { status: "failed", content: "  \n " },
    });
    expect(container.firstChild).toBeNull();
  });

  it("话题入口显示回复数并可打开检查器", () => {
    const { onOpenThread } = renderRow({
      direct: false,
      withThreadActions: true,
      threadReplyCount: 2,
    });
    expect(screen.getByRole("button", { name: "话题" })).toBeTruthy();
    const link = screen.getByRole("button", { name: "话题 · 2" });
    fireEvent.click(link);
    expect(onOpenThread).toHaveBeenCalledTimes(1);
    expect(onOpenThread).toHaveBeenCalledWith(
      expect.objectContaining({ id: 1 }),
    );

    fireEvent.click(screen.getByRole("button", { name: "话题" }));
    expect(onOpenThread).toHaveBeenCalledTimes(2);
  });

  it("线程回复不能再开话题，也不显示回复数入口", () => {
    renderRow({
      direct: false,
      withThreadActions: true,
      threadReplyCount: 2,
      overrides: { id: 9, threadRootId: 1 },
    });
    expect(screen.queryByRole("button", { name: "话题" })).toBeNull();
    expect(screen.queryByRole("button", { name: "话题 · 2" })).toBeNull();
  });

  it("已软删的话题根保留入口并显示占位", () => {
    const { container } = renderRow({
      direct: false,
      withThreadActions: true,
      threadReplyCount: 3,
      deletedLabel: "根消息已删除",
      overrides: { deletedAt: 1_700_000_000_001, content: "" },
    });
    expect(screen.getByText("根消息已删除")).toBeTruthy();
    expect(screen.getByRole("button", { name: "话题 · 3" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "话题" })).toBeTruthy();
    expect(container.querySelector(".msg-content")).toBeNull();

    fireEvent.contextMenu(container.querySelector(".msg") as HTMLElement);
    expect(screen.queryByRole("menuitem", { name: "删除消息" })).toBeNull();
  });

  it("只有纯用户最终消息在菜单中提供软删除", () => {
    const pure = renderRow({
      direct: false,
      withThreadActions: true,
      overrides: { senderType: "user", senderAgentId: null },
    });
    fireEvent.contextMenu(pure.container.querySelector(".msg") as HTMLElement);
    fireEvent.click(screen.getByRole("menuitem", { name: "删除消息" }));
    expect(pure.onDelete).toHaveBeenCalledWith(
      expect.objectContaining({ id: 1 }),
    );
    cleanup();

    const agent = renderRow({ direct: false, withThreadActions: true });
    fireEvent.contextMenu(agent.container.querySelector(".msg") as HTMLElement);
    expect(screen.queryByRole("menuitem", { name: "删除消息" })).toBeNull();
    cleanup();

    const structured = renderRow({
      direct: false,
      withThreadActions: true,
      overrides: {
        senderType: "user",
        senderAgentId: null,
        discussion: {
          discussionId: 1,
          round: 1,
          stance: null,
          replyToMessageId: null,
          stopVote: null,
          stopReason: null,
        },
      },
    });
    fireEvent.contextMenu(
      structured.container.querySelector(".msg") as HTMLElement,
    );
    expect(screen.queryByRole("menuitem", { name: "删除消息" })).toBeNull();
  });

  it("已删除的用户消息显示恢复入口，智能体消息不显示", () => {
    const user = renderRow({
      direct: false,
      withThreadActions: true,
      overrides: {
        senderType: "user",
        senderAgentId: null,
        deletedAt: 1_700_000_000_002,
        content: "",
      },
    });
    fireEvent.click(screen.getByRole("button", { name: "恢复消息" }));
    expect(user.onRestore).toHaveBeenCalledWith(
      expect.objectContaining({ id: 1 }),
    );
    cleanup();

    const agent = renderRow({
      direct: false,
      withThreadActions: true,
      overrides: { deletedAt: 1_700_000_000_002, content: "" },
    });
    expect(screen.queryByRole("button", { name: "恢复消息" })).toBeNull();
    expect(agent.container.querySelector(".msg-deleted")).not.toBeNull();
  });

  it("完成智能体回复带 runId 时渲染产出哨兵，无 runId 时不渲染", () => {
    const withRun = renderRow({ runId: 77 });
    expect(
      withRun.container.querySelector(".run-outputs-sentinel"),
    ).not.toBeNull();
    cleanup();

    const withoutRun = renderRow({ runId: null });
    expect(withoutRun.container.querySelector(".run-outputs-sentinel")).toBeNull();
    cleanup();

    const streaming = renderRow({
      runId: 78,
      overrides: { status: "streaming" },
    });
    expect(
      streaming.container.querySelector(".run-outputs-sentinel"),
    ).toBeNull();
  });
});

describe("MessageRow 系统消息", () => {
  it("只把带标题/列表的长内容判定为 Markdown", () => {
    const summary =
      "主持人总结：## 结论\n已完成全部复核，所有证据均已归档并覆盖三个验收点，复核结论通过。\n- 证据一：全量测试通过\n- 证据二：构建成功\n- 证据三：样式门禁通过\n- 证据四：类型检查通过";
    expect(isSystemMarkdown(summary)).toBe(true);

    const runFailure = `运行失败：Provider 返回错误\n# run agent\n${"错误详情：请检查依赖安装、网络连通性与工作区权限。\n".repeat(7)}`;
    expect(runFailure.length).toBeGreaterThan(200);
    expect(isSystemMarkdown(runFailure)).toBe(false);

    expect(
      isSystemMarkdown("讨论已开始：评估框架。\n参与者：A、B"),
    ).toBe(false);
    expect(
      isSystemMarkdown("运行失败：Provider 返回错误\n  responseBody: {error}"),
    ).toBe(false);
    expect(
      isSystemBlock("讨论已开始：评估框架。\n参与者：A、B"),
    ).toBe(true);
    expect(isSystemBlock("讨论已结束：全员同意结束")).toBe(false);
  });

  it("Markdown 总结渲染为左对齐文档卡", () => {
    const { container } = renderRow({
      overrides: {
        senderType: "system",
        senderAgentId: null,
        content:
          "主持人总结：## 结论\n已完成全部复核，所有证据均已归档并覆盖三个验收点，复核结论通过。\n- 证据一：全量测试通过\n- 证据二：构建成功\n- 证据三：样式门禁通过\n- 证据四：类型检查通过",
      },
    });

    expect(
      container.querySelector(".msg-system.is-system-block"),
    ).not.toBeNull();
    expect(
      container.querySelector(".msg-content.msg-markdown .markdown-body"),
    ).not.toBeNull();
    expect(
      container.querySelector(".msg-system .msg-content:not(.msg-markdown)"),
    ).toBeNull();
  });

  it("长纯文本系统消息保留换行并成块展示", () => {
    const content = `智能体「评审官」运行失败：${"错误详情".repeat(40)}\n第二行\n第三行`;
    const { container } = renderRow({
      overrides: { senderType: "system", content },
    });

    expect(
      container.querySelector(".msg-system.is-system-block"),
    ).not.toBeNull();
    expect(container.querySelector(".msg-markdown")).toBeNull();
    expect(container.querySelector(".msg-content")?.textContent).toBe(content);
  });

  it("短系统通知居中显示", () => {
    const { container } = renderRow({
      overrides: { senderType: "system", content: "讨论已结束：全员同意结束" },
    });

    expect(
      container.querySelector(".msg-system.is-system-block"),
    ).toBeNull();
    expect(container.querySelector(".msg-markdown")).toBeNull();
  });

  it("进度消息裁掉首尾空白，避免纯文本渲染出大片空白", () => {
    const { container } = renderRow({
      overrides: {
        kind: "progress",
        content: "\n阶段总结。\n\n\n\n",
      },
    });

    expect(container.querySelector(".msg-content")?.textContent).toBe(
      "阶段总结。",
    );
  });
});
