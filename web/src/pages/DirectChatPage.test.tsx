// @vitest-environment jsdom
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  Agent,
  Message,
  Room,
  RoomSuggestion,
  RunActivity,
} from "@moon/shared";
import DirectChatPage, {
  canSendDirectMessage,
  DirectEmptyState,
  DirectMessage,
} from "./DirectChatPage";
import {
  DirectDeleteDialog,
  DirectSideFacts,
  directDraftKey,
} from "../features/chat";

afterEach(() => {
  window.localStorage.clear();
  directEnv.messages.splice(2);
});

beforeEach(() => {
  directEnv.chat.mergeMessage.mockImplementation((incoming: Message) => {
    directEnv.messages.push(incoming);
  });
});

// 整页渲染只替换网络与聊天状态机；边聊预填、路由 state 清理与历史键盘保持真实接线。
const directEnv = vi.hoisted(() => {
  const navigate = vi.fn();
  const setChrome = vi.fn();
  let searchParams = new URLSearchParams();
  const location: {
    pathname: string;
    state: { sideChat?: { roomId?: number; messageId?: number; excerpt?: string } } | null;
  } = { pathname: "/chat/room/20", state: null };
  const messages: Message[] = [
    {
      id: 1,
      roomId: 20,
      seq: 1,
      senderType: "user",
      senderAgentId: null,
      status: "final",
      kind: "reply",
      runId: null,
      content: "更早的直聊提示",
      taskId: null,
      createdAt: 1,
    },
    {
      id: 2,
      roomId: 20,
      seq: 2,
      senderType: "user",
      senderAgentId: null,
      status: "final",
      kind: "reply",
      runId: null,
      content: "上一条直聊提示",
      taskId: null,
      createdAt: 2,
    },
  ];
  const chat = {
    messages,
    runningCount: 0,
    announcement: null,
    unseenCount: 0,
    stickToBottom: true,
    historyLoading: false,
    connected: true,
    runIdByMessageId: {},
    runDurations: {} as Record<number, number>,
    activitiesByRun: {} as Record<number, RunActivity[]>,
    activeRuns: {} as Record<number, { runId: number; agentId: number }>,
    pendingInteractions: [],
    orphanedInteractions: [],
    retryInteraction: vi.fn(),
    abandonInteraction: vi.fn(),
    resolveInteraction: vi.fn(),
    listRef: { current: null },
    onListScroll: vi.fn(),
    onMessageLayout: vi.fn(),
    jumpToLatest: vi.fn(),
    mergeMessage: vi.fn(),
    reloadMessages: vi.fn(async () => {}),
    suggestion: null as RoomSuggestion | null,
    dismissSuggestion: vi.fn(),
  };
  const room = {
    id: 20,
    name: "与 小助手 对话",
    roomType: "direct",
    workspaceDir: "C:/Users/test/.moon/harness-sessions/direct-workspaces/direct-1",
    workspaceDirs: [
      "C:/Users/test/.moon/harness-sessions/direct-workspaces/direct-1",
    ],
    moderatorAgentId: null,
    memberIds: [1],
    noMentionMode: "mentioned",
    discussionMaxRounds: 1,
    permissionMode: "auto",
    createdAt: 1,
    lastActivityAt: null,
  };
  const agent = {
    id: 1,
    name: "小助手",
    persona: "负责回答问题并给出可验收的结论。",
    harness: "fake",
    customHarnessId: null,
    workspaceDir: null,
    modelConfig: null,
    builtinRole: null,
    createdAt: 1,
  };
  const sendMessage = vi.fn(
    async (
      _roomId: number,
      content: string,
      _attachmentIds?: number[],
      _replyToId?: number | null,
      _idempotencyKey?: string | null,
    ) => ({
      userMessage: {
        id: 30,
        roomId: 20,
        seq: 3,
        senderType: "user",
        senderAgentId: null,
        status: "final",
        kind: "reply",
        runId: null,
        content,
        taskId: null,
        createdAt: 3,
      },
      idempotentReplay: false,
    }),
  );
  const uploadAttachment = vi.fn(async () => ({ id: 601 }));
  const removeAttachment = vi.fn(async () => {});
  const removeRoom = vi.fn(async () => {});
  const cancelRun = vi.fn(async (_roomId: number, _runId: number) => ({ id: 41 }));
  return {
    navigate,
    setChrome,
    location,
    get searchParams() {
      return searchParams;
    },
    set searchParams(value: URLSearchParams) {
      searchParams = value;
    },
    setSearchParams(next: URLSearchParams) {
      searchParams = next;
    },
    messages,
    chat,
    chatOptions: null as Record<string, unknown> | null,
    room,
    agent,
    sendMessage,
    uploadAttachment,
    removeAttachment,
    removeRoom,
    cancelRun,
  };
});

vi.mock("react-router-dom", async (importOriginal) => {
  const actual = await importOriginal<typeof import("react-router-dom")>();
  const { createElement } = await import("react");
  return {
    ...actual,
    Link: (props: { to?: unknown; children?: unknown }) =>
      createElement(
        "a",
        { href: typeof props.to === "string" ? props.to : "/" },
        props.children as never,
      ),
    useParams: () => ({ roomId: "20" }),
    useNavigate: () => directEnv.navigate,
    useLocation: () => directEnv.location,
    useSearchParams: () => [directEnv.searchParams, directEnv.setSearchParams],
  };
});

vi.mock("../hooks/useRoomChat", () => ({
  isEventForRoom: () => true,
  mergeMessages: (value: unknown) => value,
  useRoomChat: (_roomId: number, options: Record<string, unknown>) => {
    directEnv.chatOptions = options;
    return directEnv.chat;
  },
}));

vi.mock("../components/layout/roomChrome", () => ({
  buildRoomChrome: () => null,
  useRoomChrome: () => ({ setChrome: directEnv.setChrome }),
}));

vi.mock("../api/client", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../api/client")>();
  return {
    ...actual,
    api: {
      ...actual.api,
      rooms: {
        ...actual.api.rooms,
        list: async () => [directEnv.room as Room],
        remove: directEnv.removeRoom,
      },
      agents: {
        ...actual.api.agents,
        list: async () => [directEnv.agent as Agent],
      },
      runs: {
        ...actual.api.runs,
        cancel: directEnv.cancelRun,
      },
      messages: {
        ...actual.api.messages,
        send: directEnv.sendMessage,
      },
      attachments: {
        ...actual.api.attachments,
        upload: directEnv.uploadAttachment,
        remove: directEnv.removeAttachment,
      },
    },
  };
});

describe("DirectChatPage 边聊预填与历史接线", () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    vi.unstubAllGlobals();
    directEnv.location.state = null;
  });

  async function renderDirectPage(): Promise<HTMLTextAreaElement> {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    render(<DirectChatPage />);
    return (await screen.findByRole("textbox")) as HTMLTextAreaElement;
  }

  it("房间边聊入口的引用预填 composer，并立刻清掉路由 state", async () => {
    directEnv.location.state = {
      sideChat: { roomId: 20, messageId: 7, excerpt: "  被引用的\n结论  " },
    };

    const textarea = await renderDirectPage();

    await waitFor(() => expect(textarea.value).toBe("> 被引用的 结论\n\n"));
    expect(directEnv.navigate).toHaveBeenCalledWith("/chat/room/20", {
      replace: true,
      state: null,
    });
  });

  it("来自其他房间的边聊 state 只清理不预填", async () => {
    directEnv.location.state = {
      sideChat: { roomId: 99, excerpt: "别人的引用" },
    };

    const textarea = await renderDirectPage();

    expect(textarea.value).toBe("");
    expect(directEnv.navigate).toHaveBeenCalledWith("/chat/room/20", {
      replace: true,
      state: null,
    });
  });

  it("空输入时连续 ArrowUp 调回更早提示，ArrowDown 逐条前进", async () => {
    const textarea = await renderDirectPage();

    fireEvent.keyDown(textarea, { key: "ArrowUp" });
    expect(textarea.value).toBe("上一条直聊提示");

    fireEvent.keyDown(textarea, { key: "ArrowUp" });
    expect(textarea.value).toBe("更早的直聊提示");

    fireEvent.keyDown(textarea, { key: "ArrowDown" });
    expect(textarea.value).toBe("上一条直聊提示");

    fireEvent.keyDown(textarea, { key: "ArrowDown" });
    expect(textarea.value).toBe("");
  });

  it("草稿按房间持久，重新打开直聊后恢复", async () => {
    const first = await renderDirectPage();
    fireEvent.change(first, { target: { value: "还没发出去的草稿" } });
    expect(window.localStorage.getItem(directDraftKey(20))).toBe(
      "还没发出去的草稿",
    );

    cleanup();
    const second = await renderDirectPage();
    expect(second.value).toBe("还没发出去的草稿");
  });

  it("发送成功后清空草稿存储", async () => {
    const textarea = await renderDirectPage();
    fireEvent.change(textarea, { target: { value: "发送后清空" } });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));

    await waitFor(() =>
      expect(directEnv.sendMessage).toHaveBeenCalledTimes(1),
    );
    await waitFor(() => expect(textarea.value).toBe(""));
    expect(window.localStorage.getItem(directDraftKey(20))).toBeNull();
  });

  it("发送立即显示乐观消息，成功后由服务端消息替换", async () => {
    let resolveSend!: (
      value: Awaited<ReturnType<typeof directEnv.sendMessage>>,
    ) => void;
    directEnv.sendMessage.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveSend = resolve;
        }),
    );

    const textarea = await renderDirectPage();
    fireEvent.change(textarea, { target: { value: "乐观发送" } });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));

    expect(await screen.findByText("发送中…")).toBeTruthy();
    expect(textarea.value).toBe("");
    expect(screen.getAllByText("乐观发送")).toHaveLength(1);

    await act(async () => {
      resolveSend({
        userMessage: {
          id: 30,
          roomId: 20,
          seq: 3,
          senderType: "user",
          senderAgentId: null,
          status: "final",
          kind: "reply",
          runId: null,
          content: "乐观发送",
          taskId: null,
          createdAt: 3,
        },
        idempotentReplay: false,
      });
    });

    await waitFor(() => expect(screen.queryByText("发送中…")).toBeNull());
    expect(screen.getAllByText("乐观发送")).toHaveLength(1);
  });

  it("发送失败保留待发送附件与失败行", async () => {
    directEnv.sendMessage.mockRejectedValueOnce(new Error("上传后失败"));
    await renderDirectPage();
    const input = screen.getByLabelText("选择附件") as HTMLInputElement;
    fireEvent.change(input, {
      target: {
        files: [new File(["x"], "报告.txt", { type: "text/plain" })],
      },
    });
    expect(await screen.findByText("报告.txt")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "发送" }));
    await waitFor(() =>
      expect(directEnv.sendMessage).toHaveBeenCalledTimes(1),
    );
    await screen.findByRole("alert");

    expect(screen.getByText("报告.txt")).toBeTruthy();
    expect(screen.getByText("正在发送附件…")).toBeTruthy();
    expect(screen.getByText("失败")).toBeTruthy();
    expect(directEnv.removeAttachment).toHaveBeenCalledWith(601);
  });

  it("删除对话成功后清空草稿存储", async () => {
    const textarea = await renderDirectPage();
    fireEvent.change(textarea, { target: { value: "删除前草稿" } });
    expect(window.localStorage.getItem(directDraftKey(20))).toBe("删除前草稿");

    fireEvent.click(screen.getByRole("button", { name: "删除对话" }));
    fireEvent.click(screen.getByRole("button", { name: "确认删除" }));

    await waitFor(() =>
      expect(directEnv.removeRoom).toHaveBeenCalledWith(20),
    );
    await waitFor(() =>
      expect(window.localStorage.getItem(directDraftKey(20))).toBeNull(),
    );
    expect(directEnv.navigate).toHaveBeenCalledWith("/agents");
  });

  it("发送失败后重试复用同一幂等键", async () => {
    directEnv.sendMessage.mockRejectedValueOnce(new Error("网络错误"));
    const textarea = await renderDirectPage();

    fireEvent.change(textarea, { target: { value: "直聊重试" } });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));
    await waitFor(() => expect(directEnv.sendMessage).toHaveBeenCalledTimes(1));
    const firstKey = directEnv.sendMessage.mock.calls[0][4];
    expect(typeof firstKey).toBe("string");
    expect((await screen.findByRole("alert")).textContent).toContain("网络错误");
    expect(textarea.value).toBe("直聊重试");
    expect(screen.getByText("失败")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "发送" }));
    await waitFor(() => expect(directEnv.sendMessage).toHaveBeenCalledTimes(2));
    expect(directEnv.sendMessage.mock.calls[1][4]).toBe(firstKey);
    await waitFor(() => expect(screen.queryByText("失败")).toBeNull());
    expect(screen.getAllByText("直聊重试")).toHaveLength(1);
  });
});

const AGENT: Agent = {
  id: 1,
  name: "小助手",
  persona: "负责回答问题并给出可验收的结论。",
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
    senderAgentId: 1,
    status: "final",
    kind: "progress",
    runId: null,
    content: "",
    taskId: null,
    createdAt: 1,
    ...overrides,
  };
}

function renderMessage(
  overrides: Partial<Message> = {},
  runId: number | null = null,
): string {
  return renderToStaticMarkup(
    <DirectMessage
      message={message(overrides)}
      agent={AGENT}
      runId={runId}
      onInspectRun={() => {}}
      onLayoutChange={() => {}}
    />,
  );
}

describe("DirectChatPage 建议下一提示", () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    vi.unstubAllGlobals();
    directEnv.location.state = null;
    directEnv.chat.suggestion = null;
  });

  async function renderWithSuggestion(): Promise<HTMLTextAreaElement> {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    directEnv.chat.suggestion = {
      roomId: 20,
      runId: 41,
      text: "整理今天的要点",
      createdAt: 1,
    };
    render(<DirectChatPage />);
    return (await screen.findByRole("textbox")) as HTMLTextAreaElement;
  }

  it("点击建议填入草稿并关闭", async () => {
    const textarea = await renderWithSuggestion();
    fireEvent.click(await screen.findByText("整理今天的要点"));
    expect(textarea.value).toBe("整理今天的要点");
    expect(directEnv.chat.dismissSuggestion).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(document.activeElement).toBe(textarea));
  });

  it("关闭建议条不发送消息", async () => {
    await renderWithSuggestion();
    fireEvent.click(await screen.findByRole("button", { name: "关闭建议" }));
    expect(directEnv.chat.dismissSuggestion).toHaveBeenCalledTimes(1);
    expect(directEnv.sendMessage).not.toHaveBeenCalled();
  });
});

describe("DirectChatPage 时间线", () => {
  const activities: RunActivity[] = [
    {
      runId: 41,
      seq: 1,
      kind: "tool",
      title: "读取文件",
      detail: null,
      at: 3,
    },
  ];

  afterEach(() => {
    cleanup();
    directEnv.chat.activitiesByRun = {};
    directEnv.chat.activeRuns = {};
    directEnv.chat.runDurations = {};
  });

  it("跨日消息之间插入日期分隔，运行入口回退到消息 runId", async () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    const original = directEnv.messages[1];
    directEnv.messages[1] = {
      ...original,
      runId: 41,
      createdAt: original.createdAt + 24 * 60 * 60 * 1000,
    };
    try {
      render(<DirectChatPage />);
      await screen.findByRole("textbox");

      const separators = screen.getAllByRole("separator");
      expect(separators).toHaveLength(2);
      expect(separators[0].textContent).toMatch(/^1970年1月1日$/);
      expect(separators[1].textContent).toMatch(/^1970年1月2日$/);

      fireEvent.contextMenu(
        document.getElementById("message-2") as HTMLElement,
      );
      fireEvent.click(screen.getByRole("menuitem", { name: "执行详情" }));
      expect(directEnv.navigate).toHaveBeenCalledWith("/rooms/20/runs/41");
    } finally {
      directEnv.messages[1] = original;
    }
  });

  it("运行中的活动组锚定到该运行的最后一条消息", async () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    const original = directEnv.messages[1];
    directEnv.messages[1] = { ...original, runId: 41 };
    directEnv.chat.activitiesByRun = { 41: activities };
    directEnv.chat.runDurations = { 41: 61_000 };
    directEnv.chat.activeRuns = { 41: { runId: 41, agentId: 1 } };
    try {
      render(<DirectChatPage />);
      await screen.findByRole("textbox");

      expect(screen.getByText("读取文件")).toBeTruthy();
      expect(screen.queryByText(/已工作/)).toBeNull();
      expect(screen.getByRole("region", { name: "运行活动" })).toBeTruthy();
      expect(directEnv.chatOptions?.collectActivities).toBe(true);
    } finally {
      directEnv.messages[1] = original;
    }
  });

  it("该运行已有活动时不渲染空 streaming 占位，活动组直接展示步骤", async () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    directEnv.messages.push({
      id: 99,
      roomId: 20,
      seq: 3,
      senderType: "agent",
      senderAgentId: 1,
      status: "streaming",
      kind: "reply",
      runId: 41,
      content: "",
      taskId: null,
      createdAt: 5,
    });
    directEnv.chat.activitiesByRun = { 41: activities };

    const { unmount } = render(<DirectChatPage />);
    try {
      await screen.findByRole("textbox");

      expect(screen.getByRole("region", { name: "运行活动" })).toBeTruthy();
      expect(document.getElementById("message-99")).toBeNull();
      expect(screen.queryByText("正在思考…")).toBeNull();
    } finally {
      unmount();
    }
  });
  it("运行中点击停止调用取消接口，失败保留运行态并提示", async () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    directEnv.chat.activeRuns = { 41: { runId: 41, agentId: 1 } };
    directEnv.cancelRun.mockResolvedValueOnce({ id: 41 });
    render(<DirectChatPage />);
    await screen.findByRole("textbox");

    fireEvent.click(screen.getByRole("button", { name: "停止运行" }));
    await waitFor(() => expect(directEnv.cancelRun).toHaveBeenCalledWith(20, 41));

    directEnv.cancelRun.mockRejectedValueOnce(new Error("停止失败"));
    fireEvent.click(screen.getByRole("button", { name: "停止运行" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("停止失败");
    expect(screen.getByRole("button", { name: "停止运行" })).toBeTruthy();
  });
});

describe("DirectEmptyState", () => {
  it("展示智能体人设与独立沙盒说明", () => {
    const html = renderToStaticMarkup(<DirectEmptyState agent={AGENT} />);

    expect(html).toContain("与 小助手 对话");
    expect(html).toContain(AGENT.persona);
    expect(html).toContain("独立沙盒工作目录");
    expect(html).toContain("无需 @ 成员");
  });
});

function directRoom(): Room {
  return {
    id: 20,
    name: "与 小助手 对话",
    roomType: "direct",
    workspaceDir: "C:/Users/test/.moon/harness-sessions/direct-workspaces/direct-1",
    workspaceDirs: [
      "C:/Users/test/.moon/harness-sessions/direct-workspaces/direct-1",
    ],
    moderatorAgentId: null,
    memberIds: [1],
    noMentionMode: "mentioned",
    discussionMaxRounds: 1,
    permissionMode: "auto",
    createdAt: 1,
    lastActivityAt: null,
  };
}

describe("DirectSideFacts", () => {
  it("展示连接、运行、harness、模型、沙盒与权限", () => {
    const html = renderToStaticMarkup(
      <DirectSideFacts
        agent={{
          ...AGENT,
          modelConfig: { model: "deepseek-v4", reasoningLevel: "max" },
        }}
        room={directRoom()}
        connected
        runningCount={2}
        permissionSaving={false}
        onChangePermission={() => {}}
      />,
    );

    expect(html).toContain("实时已连接");
    expect(html).toContain("运行中");
    expect(html).toContain("2 个");
    expect(html).toContain("fake");
    expect(html).toContain("deepseek-v4 · max");
    expect(html).toContain("direct-workspaces/direct-1");
    expect(html).toContain("自主模式");
    expect(html).toContain("可读写，危险操作受拦截");
  });

  it("重连中与空闲状态不显示运行数量", () => {
    const html = renderToStaticMarkup(
      <DirectSideFacts
        agent={AGENT}
        room={directRoom()}
        connected={false}
        runningCount={0}
        permissionSaving={false}
        onChangePermission={() => {}}
      />,
    );

    expect(html).toContain("重连中…");
    expect(html).toContain("空闲");
    expect(html).not.toContain("0 个");
  });
});

describe("DirectMessage", () => {
  it("用户消息显示「我」与正文", () => {
    const html = renderMessage({
      senderType: "user",
      senderAgentId: null,
      content: "你好",
    });

    expect(html).toContain("我");
    expect(html).toContain("你好");
    expect(html).not.toContain("执行详情");
  });

  it("智能体消息显示名字；不显示执行详情按钮", () => {
    const html = renderMessage({ content: "收到" }, 7);

    expect(html).toContain("小助手");
    expect(html).toContain("收到");
    expect(html).not.toContain("执行详情");
  });

  it("失败消息带失败状态标记", () => {
    const html = renderMessage({ status: "failed", content: "运行失败" });

    expect(html).toMatch(/status-pill blocked[^>]*>失败</);
  });

  it("空失败智能体消息不渲染空行", () => {
    expect(renderMessage({ status: "failed", content: "  " })).toBe("");
  });

  it("消息操作区提供复制与链接入口", () => {
    const html = renderMessage({ content: "可复制内容" }, 7);

    expect(html).toContain('aria-haspopup="menu"');
    expect(html).toContain(">复制<");
    expect(html).toContain(">链接<");
    expect(html).not.toContain("执行详情");
  });
});

describe("DirectMessage 附件", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    Reflect.deleteProperty(URL, "createObjectURL");
    Reflect.deleteProperty(URL, "revokeObjectURL");
    delete window.__MOON_API_TOKEN__;
    delete window.__MOON_API_BASE__;
  });

  it("图片附件经带令牌请求取得对象地址后展示", async () => {
    window.__MOON_API_TOKEN__ = "token-123";
    const fetchMock = vi.fn().mockResolvedValue(
      new Response("img", { status: 200, headers: { "content-type": "image/png" } }),
    );
    vi.stubGlobal("fetch", fetchMock);
    Object.assign(URL, {
      createObjectURL: vi.fn(() => "blob:direct-7"),
      revokeObjectURL: vi.fn(),
    });

    render(
      <DirectMessage
        message={message({
          id: 7,
          attachments: [
            {
              id: 7,
              name: "直聊图.png",
              mimeType: "image/png",
              size: 1024,
              createdAt: 1,
            },
          ],
        })}
        agent={AGENT}
        runId={null}
        onInspectRun={() => {}}
        onLayoutChange={() => {}}
      />,
    );

    const image = await screen.findByRole("img", { name: "直聊图.png" });
    expect(image.getAttribute("src")).toBe("blob:direct-7");
    expect(
      image.getAttribute("src")?.endsWith("/api/attachments/7"),
    ).toBe(false);

    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [requestUrl, init] = fetchMock.mock.calls[0];
    expect(requestUrl).toBe("/api/attachments/7");
    expect((init.headers as Headers).get("Authorization")).toBe(
      "Bearer token-123",
    );
  });

  it("注入 base 时图片地址只解析一次，不产生双前缀", async () => {
    // 桌面端：初始化脚本注入 base 后 api.attachments.url 已是绝对地址，
    // 取数链路若再拼一次 base 会得到 http://host/http://host/api/...
    window.__MOON_API_BASE__ = "http://127.0.0.1:39001";
    window.__MOON_API_TOKEN__ = "token-123";
    const fetchMock = vi.fn().mockResolvedValue(
      new Response("img", { status: 200, headers: { "content-type": "image/png" } }),
    );
    vi.stubGlobal("fetch", fetchMock);
    Object.assign(URL, {
      createObjectURL: vi.fn(() => "blob:direct-8"),
      revokeObjectURL: vi.fn(),
    });

    render(
      <DirectMessage
        message={message({
          id: 8,
          attachments: [
            {
              id: 8,
              name: "桌面图.png",
              mimeType: "image/png",
              size: 1024,
              createdAt: 1,
            },
          ],
        })}
        agent={AGENT}
        runId={null}
        onInspectRun={() => {}}
        onLayoutChange={() => {}}
      />,
    );

    const image = await screen.findByRole("img", { name: "桌面图.png" });
    expect(image.getAttribute("src")).toBe("blob:direct-8");

    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(fetchMock.mock.calls[0][0]).toBe(
      "http://127.0.0.1:39001/api/attachments/8",
    );
  });
});

describe("DirectMessage 复制操作", () => {
  const originalClipboard = Object.getOwnPropertyDescriptor(
    navigator,
    "clipboard",
  );

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    if (originalClipboard === undefined) {
      Reflect.deleteProperty(navigator, "clipboard");
    } else {
      Object.defineProperty(navigator, "clipboard", originalClipboard);
    }
    window.history.replaceState({}, "", "/");
  });

  function installClipboard(writeText: (text: string) => Promise<void>): void {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });
  }

  function renderInteractive(): void {
    render(
      <DirectMessage
        message={message({ id: 43, content: "直聊复制内容" })}
        agent={AGENT}
        runId={null}
        onInspectRun={() => {}}
        onLayoutChange={() => {}}
      />,
    );
  }

  it("点击链接把当前消息 URL 写入剪贴板并反馈", async () => {
    window.history.replaceState({}, "", "/chat/room/20");
    const writeText = vi.fn<(text: string) => Promise<void>>().mockResolvedValue();
    installClipboard(writeText);
    renderInteractive();

    fireEvent.click(screen.getByRole("button", { name: "链接" }));

    expect(await screen.findByRole("button", { name: "已复制链接" })).toBeTruthy();
    expect(writeText).toHaveBeenCalledWith(
      "http://localhost:3000/chat/room/20#message-43",
    );
  });

  it("点击复制写入消息正文", async () => {
    const writeText = vi.fn<(text: string) => Promise<void>>().mockResolvedValue();
    installClipboard(writeText);
    renderInteractive();

    fireEvent.click(screen.getByRole("button", { name: "复制" }));

    expect(await screen.findByRole("button", { name: "已复制" })).toBeTruthy();
    expect(writeText).toHaveBeenCalledWith("直聊复制内容");
  });

  it("剪贴板失败时按钮反馈失败", async () => {
    const writeText = vi
      .fn<(text: string) => Promise<void>>()
      .mockRejectedValue(new Error("denied"));
    installClipboard(writeText);
    renderInteractive();

    fireEvent.click(screen.getByRole("button", { name: "链接" }));

    expect(await screen.findByRole("button", { name: "链接失败" })).toBeTruthy();
  });

  it("反馈 1.5 秒后恢复，卸载后计时器不再触发", async () => {
    vi.useFakeTimers();
    try {
      const writeText = vi
        .fn<(text: string) => Promise<void>>()
        .mockResolvedValue();
      installClipboard(writeText);
      const view = render(
        <DirectMessage
          message={message({ id: 44, content: "计时反馈" })}
          agent={AGENT}
          runId={null}
          onInspectRun={() => {}}
          onLayoutChange={() => {}}
        />,
      );

      await act(async () => {
        fireEvent.click(screen.getByRole("button", { name: "复制" }));
      });
      expect(screen.getByRole("button", { name: "已复制" })).toBeTruthy();

      act(() => {
        vi.advanceTimersByTime(1500);
      });
      expect(screen.getByRole("button", { name: "复制" })).toBeTruthy();

      await act(async () => {
        fireEvent.click(screen.getByRole("button", { name: "复制" }));
      });
      view.unmount();
      expect(() => {
        act(() => {
          vi.advanceTimersByTime(2000);
        });
      }).not.toThrow();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("DirectChatPage 暂停状态", () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    vi.unstubAllGlobals();
    delete (directEnv.agent as Partial<Agent>).status;
  });

  it("暂停时显示提示并禁用输入与发送", async () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    (directEnv.agent as Agent).status = "paused";
    window.localStorage.setItem(directDraftKey(20), "暂停期间的草稿");

    render(<DirectChatPage />);

    const textarea = (await screen.findByRole("textbox")) as HTMLTextAreaElement;
    expect(textarea.value).toBe("暂停期间的草稿");
    expect(textarea.disabled).toBe(true);
    expect(
      screen.getByText("该智能体已暂停，恢复后可继续发送。"),
    ).toBeTruthy();
    expect(
      (screen.getByRole("button", { name: "发送" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
  });
});

describe("canSendDirectMessage", () => {
  it("空白草稿且无附件时禁用", () => {
    expect(canSendDirectMessage("", 0, false)).toBe(false);
    expect(canSendDirectMessage("   ", 0, false)).toBe(false);
  });

  it("有正文或附件时可用；发送中始终禁用", () => {
    expect(canSendDirectMessage("hi", 0, false)).toBe(true);
    expect(canSendDirectMessage("", 1, false)).toBe(true);
    expect(canSendDirectMessage("hi", 1, true)).toBe(false);
  });
});

describe("DirectDeleteDialog", () => {
  function render(overrides: {
    runningCount?: number;
    deleting?: boolean;
    error?: string | null;
  } = {}): string {
    return renderToStaticMarkup(
      <DirectDeleteDialog
        agentName="小助手"
        runningCount={overrides.runningCount ?? 0}
        deleting={overrides.deleting ?? false}
        error={overrides.error ?? null}
        onCancel={() => {}}
        onConfirm={() => {}}
      />,
    );
  }

  it("说明删除后果并保留工作区文件", () => {
    const html = render();

    expect(html).toContain("删除对话");
    expect(html).toContain("消息、运行记录与会话都会删除，无法恢复");
    expect(html).toContain("工作区文件保留");
    expect(html).toMatch(/<button[^>]*>确认删除<\/button>/);
  });

  it("运行中禁用确认并提示等待", () => {
    const html = render({ runningCount: 1 });

    expect(html).toContain("有运行中的回复");
    expect(html).toMatch(/<button[^>]*disabled=""[^>]*>确认删除<\/button>/);
  });

  it("删除中与失败原因都在弹层内反馈", () => {
    const deleting = render({ deleting: true });
    expect(deleting).toContain("删除中…");

    const failed = render({ error: "房间有运行中的回复" });
    expect(failed).toMatch(/role="alert"[^>]*>房间有运行中的回复</);
  });
});

describe("DirectChatPage 消息定位", () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    vi.unstubAllGlobals();
    directEnv.searchParams = new URLSearchParams();
    directEnv.location.state = null;
  });

  it("?messageId= 定位并高亮后清理参数", async () => {
    directEnv.searchParams = new URLSearchParams("messageId=2");
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    render(<DirectChatPage />);
    await screen.findByRole("textbox");

    await waitFor(() =>
      expect(document.getElementById("message-2")?.className).toContain(
        "is-flash",
      ),
    );
    expect(directEnv.searchParams.get("messageId")).toBeNull();
  });
});
