// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Message } from "@moon/shared";
import { ThreadPanel } from "./ThreadPanel";

// Markdown 是懒加载重依赖；话题测试只关心消息与输入区行为。
vi.mock("../../components/MarkdownContent", () => ({
  default: ({ text }: { text: string }) => (
    <p className="markdown-body">{text}</p>
  ),
}));

vi.mock("../../api/client", () => ({
  api: {
    tasks: {
      list: vi.fn(async () => []),
      threadSubscriptions: vi.fn(async () => []),
      subscribeThread: vi.fn(),
      unsubscribeThread: vi.fn(),
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

vi.mock("../../runtime", () => ({
  deviceScope: vi.fn(() => null),
}));

const NAMES = new Map([[2, "小助手"]]);

function message(overrides: Partial<Message> = {}): Message {
  return {
    id: 1,
    roomId: 1,
    seq: 1,
    senderType: "user",
    senderAgentId: null,
    status: "final",
    kind: "reply",
    runId: null,
    content: "根消息",
    taskId: null,
    createdAt: 1,
    ...overrides,
  };
}

function renderPanel(overrides: {
  root?: Message | null;
  replies?: Message[];
  loading?: boolean;
  sending?: boolean;
  error?: string | null;
  draft?: string;
} = {}) {
  const root = overrides.root === undefined ? message() : overrides.root;
  const replies = overrides.replies ?? [];
  const props = {
    open: true,
    rootId: root?.id ?? 1,
    root,
    replies,
    messageById: new Map(
      [root, ...replies]
        .filter((item): item is Message => item !== null)
        .map((item) => [item.id, item]),
    ),
    agentNameById: NAMES,
    builtinModeratorId: null,
    senderName: (item: Message) =>
      item.senderType === "user"
        ? "我"
        : (NAMES.get(item.senderAgentId ?? 0) ?? "智能体"),
    runIdByMessageId: {},
    runDurations: {},
    loading: overrides.loading ?? false,
    sending: overrides.sending ?? false,
    error: overrides.error ?? null,
    draft: overrides.draft ?? "",
    onDraftChange: vi.fn(),
    onSend: vi.fn(),
    onClose: vi.fn(),
    onInspectRun: vi.fn(),
    onCopy: vi.fn(),
    onCopyLink: vi.fn(),
    onToggleReaction: vi.fn(),
    onDeleteMessage: vi.fn(),
    onRestoreMessage: vi.fn(),
  };
  render(<ThreadPanel {...props} />);
  return props;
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
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("ThreadPanel（话题检查器）", () => {
  it("按根展示根消息与回复，不展示线程路由提示", async () => {
    renderPanel({
      root: message({ id: 1, threadReplyCount: 2 }),
      replies: [
        message({ id: 2, seq: 2, threadRootId: 1, content: "线程回复一" }),
        message({
          id: 3,
          seq: 3,
          threadRootId: 1,
          senderType: "agent",
          senderAgentId: 2,
          content: "线程回复二",
        }),
      ],
    });

    expect(screen.getByRole("dialog", { name: "话题" })).toBeTruthy();
    expect(screen.getByText("根消息")).toBeTruthy();
    expect(screen.getByText("线程回复一")).toBeTruthy();
    expect(await screen.findByText("线程回复二")).toBeTruthy();
    expect(screen.getByText("共 2 条回复")).toBeTruthy();
    expect(
      screen.queryByText("话题内只有 @ 成员会得到回复"),
    ).toBeNull();
    expect(document.body.querySelectorAll(".msg")).toHaveLength(3);
  });

  it("根消息已删除时只读：占位、禁用输入与发送，但可恢复", () => {
    const props = renderPanel({
      root: message({ id: 1, deletedAt: 5, content: "", threadReplyCount: 1 }),
      replies: [message({ id: 2, threadRootId: 1, content: "仍然可见" })],
      draft: "草稿",
    });

    expect(screen.getByText("根消息已删除")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "恢复消息" }));
    expect(props.onRestoreMessage).toHaveBeenCalledWith(
      expect.objectContaining({ id: 1 }),
    );
    expect(screen.getByText("仍然可见")).toBeTruthy();
    const textarea = screen.getByLabelText("话题回复") as HTMLTextAreaElement;
    expect(textarea.disabled).toBe(true);
    expect(textarea.placeholder).toBe("根消息已删除，话题只读");
    expect(
      (screen.getByRole("button", { name: "发送" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(
      screen.queryByRole("button", { name: "添加表情反应" }),
    ).toBeNull();

    // 只读面板同样不提供删除：右键回复也不出现「删除消息」。
    const reply = screen.getByText("仍然可见").closest(".msg") as HTMLElement;
    fireEvent.contextMenu(reply);
    expect(
      screen.queryByRole("menuitem", { name: "删除消息" }),
    ).toBeNull();
  });

  it("空失败智能体回复不渲染空行，系统失败提示保留", () => {
    renderPanel({
      root: message({ id: 1, threadReplyCount: 2 }),
      replies: [
        message({
          id: 2,
          seq: 2,
          threadRootId: 1,
          senderType: "agent",
          senderAgentId: 2,
          status: "failed",
          content: "",
        }),
        message({
          id: 3,
          seq: 3,
          threadRootId: 1,
          senderType: "system",
          senderAgentId: null,
          content: "智能体「小助手」运行失败：boom",
        }),
      ],
    });

    expect(document.getElementById("message-2")).toBeNull();
    expect(document.body.querySelector(".msg-failed")).toBeNull();
    expect(screen.getByText("智能体「小助手」运行失败：boom")).toBeTruthy();
    expect(document.body.querySelectorAll(".msg")).toHaveLength(2);
  });

  it("已删除的线程回复显示占位且不提供表情", () => {
    renderPanel({
      root: message({ id: 1, threadReplyCount: 1 }),
      replies: [
        message({
          id: 2,
          seq: 2,
          threadRootId: 1,
          content: "",
          deletedAt: 9,
        }),
      ],
    });

    expect(screen.getByText("消息已删除")).toBeTruthy();
    // 根仍可互动，已删除的回复不再提供表情操作。
    expect(
      screen.getAllByRole("button", { name: "添加表情反应" }),
    ).toHaveLength(1);
  });

  it("输入交给页面，空草稿禁用发送，提交触发发送", () => {
    const props = renderPanel();
    const textarea = screen.getByLabelText("话题回复") as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: "@小助手 继续" } });
    expect(props.onDraftChange).toHaveBeenCalledWith("@小助手 继续");

    const send = screen.getByRole("button", { name: "发送" }) as HTMLButtonElement;
    expect(send.disabled).toBe(true);

    cleanup();
    const withDraft = renderPanel({ draft: "@小助手 继续" });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));
    expect(withDraft.onSend).toHaveBeenCalledTimes(1);
  });

  it("加载、错误与空态互斥展示", () => {
    renderPanel({ root: null, loading: true });
    expect(screen.getByText("正在加载话题…")).toBeTruthy();
    cleanup();

    renderPanel({ root: null, error: "话题加载失败" });
    expect(screen.getByRole("alert").textContent).toBe("话题加载失败");
    cleanup();

    renderPanel({ root: null });
    expect(
      screen.getByText("还没有话题回复。发送第一条消息开始话题。"),
    ).toBeTruthy();
  });
});
