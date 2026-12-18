// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type {
  Agent,
  CollaborationAssignment,
  CollaborationBatch,
  Message,
  QueueJob,
  RunActivity,
  QueueSnapshot,
  Room,
  RoomSuggestion,
} from "@moon/shared";
import RoomPage, { MessageCard, RoomQueueList } from "./RoomPage";

// 房间页整页渲染只替换网络与聊天状态机；队列、composer、路由行为保持真实接线。
const pageEnv = vi.hoisted(() => {
  const navigate = vi.fn();
  const setChrome = vi.fn();
  const search = vi.fn();
  let searchParams = new URLSearchParams();
  let collaborationLatest: CollaborationBatch | null = null;
  const collaborationsContinue = vi.fn();
  const collaborationsSkip = vi.fn();
  const collaborationsRework = vi.fn();
  const messages: Message[] = [
    {
      id: 10,
      roomId: 1,
      seq: 1,
      senderType: "user",
      senderAgentId: null,
      status: "final",
      kind: "reply",
      runId: null,
      content: "第一条待编辑",
      taskId: null,
      createdAt: 1,
      threadReplyCount: 1,
    },
    {
      id: 11,
      roomId: 1,
      seq: 2,
      senderType: "user",
      senderAgentId: null,
      status: "final",
      kind: "reply",
      runId: null,
      content: "第二条待插队",
      taskId: null,
      createdAt: 2,
    },
    {
      id: 12,
      roomId: 1,
      seq: 3,
      senderType: "user",
      senderAgentId: null,
      status: "final",
      kind: "reply",
      runId: null,
      content: "话题内的回复",
      taskId: null,
      createdAt: 3,
      threadRootId: 10,
    },
  ];
  const initialQueue = {
    roomId: 1,
    paused: false,
    busy: true,
    jobs: [
      {
        id: 2,
        roomId: 1,
        agentId: 2,
        label: "成员2",
        kind: "chat",
        state: "waiting",
        position: 1,
        enqueuedAt: 1_000,
        startedAt: null,
        finishedAt: null,
        error: null,
        messageId: 10,
        batchId: null,
        batchIndex: null,
        batchTotal: null,
      },
      {
        id: 3,
        roomId: 1,
        agentId: 2,
        label: "成员2",
        kind: "chat",
        state: "waiting",
        position: 2,
        enqueuedAt: 2_000,
        startedAt: null,
        finishedAt: null,
        error: null,
        messageId: 11,
        batchId: null,
        batchIndex: null,
        batchTotal: null,
      },
    ],
  };
  const chat = {
    messages,
    setMessages: vi.fn(),
    messagesRef: { current: messages },
    activeRuns: [],
    runDurations: {},
    runIdByMessageId: {},
    activitiesByRun: {} as Record<number, RunActivity[]>,
    announcement: null,
    unseenCount: 0,
    pendingInteractions: [],
    orphanedInteractions: [],
    retryInteraction: vi.fn(),
    abandonInteraction: vi.fn(),
    suggestion: null as RoomSuggestion | null,
    dismissSuggestion: vi.fn(),
    resolveInteraction: vi.fn(),
    stickToBottom: true,
    runningCount: 0,
    contextRefreshKey: 0,
    queueRefreshKey: 0,
    filesRefreshKey: 0,
    historyLoading: false,
    connected: true,
    refreshQueue: vi.fn(),
    refreshFiles: vi.fn(),
    listRef: { current: null },
    onListScroll: vi.fn(),
    onMessageLayout: vi.fn(),
    jumpToLatest: vi.fn(),
    resetStick: vi.fn(),
    mergeMessage: vi.fn(),
    reloadMessages: vi.fn(async () => {}),
  };
  const room = {
    id: 1,
    name: "测试房间",
    roomType: "group",
    workspaceDir: "E:/workspace/room-1",
    workspaceDirs: ["E:/workspace/room-1"],
    moderatorAgentId: null,
    memberIds: [2],
    noMentionMode: "mentioned",
    discussionMaxRounds: 3,
    permissionMode: "auto",
    createdAt: 1,
    lastActivityAt: null,
  };
  const agent = {
    id: 2,
    name: "成员2",
    persona: "",
    harness: "fake",
    customHarnessId: null,
    workspaceDir: null,
    modelConfig: null,
    builtinRole: null,
    createdAt: 1,
  };
  const patchQueueJob = vi.fn(async () => initialQueue.jobs[0]);
  const promoteQueueJob = vi.fn(async () => initialQueue);
  const cancelQueueJob = vi.fn(async () => {});
  const setQueuePaused = vi.fn(async () => initialQueue);
  const stepQueue = vi.fn(async () => initialQueue);
  const stopAllQueue = vi.fn(async () => initialQueue);
  const moveQueueJob = vi.fn(async () => initialQueue);
  const updateRoom = vi.fn(async (_roomId: number, patch: object) => ({
    ...room,
    ...patch,
  }));
  const removeRoom = vi.fn(async (_roomId: number) => {});
  const sendMessage = vi.fn(
    async (
      _roomId: number,
      content: string,
      _attachmentIds?: number[],
      _replyToId?: number | null,
      _idempotencyKey?: string | null,
      threadRootId: number | null = null,
    ) => ({
      userMessage: {
        id: 90,
        roomId: 1,
        seq: 3,
        senderType: "user",
        senderAgentId: null,
        status: "final",
        kind: "reply",
        runId: null,
        content,
        taskId: null,
        createdAt: 3,
        threadRootId,
      },
      idempotentReplay: false,
    }),
  );
  const loadThread = vi.fn(async () => ({
    root: messages[0]!,
    replies: [messages[2]!],
  }));
  const removeMessage = vi.fn(async () => ({
    ...messages[0]!,
    content: "",
    deletedAt: 10,
  }));
  const restoreMessage = vi.fn(async () => ({
    ...messages[0]!,
    content: "第一条待编辑",
    deletedAt: null,
  }));
  const cleanupPreview = vi.fn(async () => ({
    deleting: 0,
    keeping: 2,
    eligible: 2,
    hidden: 0,
  }));
  const uploadAttachment = vi.fn(async () => ({ id: 501 }));
  const removeAttachment = vi.fn(async () => {});
  return {
    navigate,
    setChrome,
    search,
    get searchParams() {
      return searchParams;
    },
    set searchParams(value: URLSearchParams) {
      searchParams = value;
    },
    setSearchParams(next: URLSearchParams) {
      searchParams = next;
    },
    get collaborationLatest() {
      return collaborationLatest;
    },
    set collaborationLatest(value: CollaborationBatch | null) {
      collaborationLatest = value;
    },
    collaborationsContinue,
    collaborationsSkip,
    collaborationsRework,
    messages,
    initialQueue,
    chat,
    chatOptions: null as Record<string, unknown> | null,
    room,
    agent,
    patchQueueJob,
    promoteQueueJob,
    cancelQueueJob,
    setQueuePaused,
    stepQueue,
    stopAllQueue,
    moveQueueJob,
    updateRoom,
    removeRoom,
    sendMessage,
    uploadAttachment,
    removeAttachment,
    loadThread,
    removeMessage,
    restoreMessage,
    cleanupPreview,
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
    useParams: () => ({ id: "1" }),
    useNavigate: () => pageEnv.navigate,
    useSearchParams: () => [pageEnv.searchParams, pageEnv.setSearchParams],
  };
});

vi.mock("../hooks/useRoomChat", () => ({
  isEventForRoom: () => true,
  mergeMessages: (value: unknown) => value,
  useRoomChat: (_roomId: number, options: Record<string, unknown>) => {
    pageEnv.chatOptions = options;
    return pageEnv.chat;
  },
}));

vi.mock("../components/layout/roomChrome", () => ({
  buildRoomChrome: () => null,
  useRoomChrome: () => ({ setChrome: pageEnv.setChrome }),
}));

vi.mock("../api/client", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../api/client")>();
  return {
    ...actual,
    api: {
      ...actual.api,
      rooms: {
        ...actual.api.rooms,
        list: async () => [pageEnv.room as Room],
        queue: async () => pageEnv.initialQueue,
        files: async () => ({ roomId: 1, roots: [] }),
        contextPreview: async () => ({
          enabled: true,
          budgetChars: 1_000,
          rawChars: 10,
          effectiveChars: 10,
          estimatedTokens: 3,
          includedMessages: 2,
          compressedMessages: 0,
          omittedMessages: 0,
          sessionReused: false,
        }),
        patchQueueJob: pageEnv.patchQueueJob,
        promoteQueueJob: pageEnv.promoteQueueJob,
        cancelQueueJob: pageEnv.cancelQueueJob,
        setQueuePaused: pageEnv.setQueuePaused,
        stepQueue: pageEnv.stepQueue,
        stopAllQueue: pageEnv.stopAllQueue,
        moveQueueJob: pageEnv.moveQueueJob,
        update: pageEnv.updateRoom,
        remove: pageEnv.removeRoom,
      },
      agents: {
        ...actual.api.agents,
        list: async () => [pageEnv.agent as Agent],
      },
      search: { query: pageEnv.search },
      messages: {
        ...actual.api.messages,
        send: pageEnv.sendMessage,
        thread: pageEnv.loadThread,
        remove: pageEnv.removeMessage,
        restore: pageEnv.restoreMessage,
        cleanupPreview: pageEnv.cleanupPreview,
      },
      attachments: {
        ...actual.api.attachments,
        upload: pageEnv.uploadAttachment,
        remove: pageEnv.removeAttachment,
      },
      discussions: {
        ...actual.api.discussions,
        latest: async () => null,
      },
      collaborations: {
        ...actual.api.collaborations,
        latest: async () => pageEnv.collaborationLatest,
        continueBatch: pageEnv.collaborationsContinue,
        skipStep: pageEnv.collaborationsSkip,
        reworkStep: pageEnv.collaborationsRework,
      },
      settings: {
        ...actual.api.settings,
        get: async () => ({
          settings: {
            attachmentMaxFileBytes: 10_485_760,
            attachmentMaxFilesPerMessage: 10,
          },
        }),
      },
    },
  };
});

// 整页渲染需要队列面板里两条任务都能被识别为可编辑/可插队。
describe("RoomPage 队列编辑与插队接线", () => {
  afterEach(() => {
    pageEnv.collaborationLatest = null;
    cleanup();
    vi.clearAllMocks();
    vi.unstubAllGlobals();
    window.localStorage.clear();
  });

  async function renderRoomPage() {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    render(<RoomPage />);
    fireEvent.click(await screen.findByRole("tab", { name: /队列/ }));
    const panel = await screen.findByRole("tabpanel", { name: /队列/ });
    await within(panel).findByText("第一条待编辑");
    const textarea = screen.getByRole("textbox") as HTMLTextAreaElement;
    return { panel, textarea };
  }

  function collaborationBatch(
    overrides: Partial<CollaborationBatch> = {},
  ): CollaborationBatch {
    const assignment: CollaborationAssignment = {
      id: 21,
      batchId: 9,
      round: 1,
      agentId: 2,
      instruction: "继续工作",
      status: "queued",
      runId: null,
      messageId: null,
      error: null,
      startedAt: null,
      attempt: 1,
      feedback: null,
      createdAt: 1,
      finishedAt: null,
    };
    return {
      id: 9,
      roomId: 1,
      moderatorAgentId: 3,
      userMessageId: 10,
      status: "running",
      currentRound: 1,
      maxRounds: 2,
      stopReason: null,
      stopRequested: false,
      awaitingStep: true,
      pendingAssignmentId: 21,
      summary: null,
      reviewRunId: null,
      assignments: [assignment],
      createdAt: 1,
      updatedAt: 1,
      ...overrides,
    };
  }

  it("无需切换到概览即可启动本轮复核，认领后提示消失", async () => {
    const batch = collaborationBatch({ pendingAssignmentId: null });
    batch.assignments = batch.assignments.map((entry) => ({ ...entry, status: "succeeded" }));
    pageEnv.collaborationLatest = batch;
    pageEnv.collaborationsContinue.mockResolvedValue({ ...batch, awaitingStep: false, updatedAt: 2 });
    await renderRoomPage();
    const notice = await screen.findByRole("region", { name: "分工待复核" });
    fireEvent.click(within(notice).getByRole("button", { name: "开始轮次复核" }));
    await waitFor(() => expect(screen.queryByRole("region", { name: "分工待复核" })).toBeNull());
    expect(pageEnv.collaborationsContinue).toHaveBeenCalledWith(1, 9);
  });

  it("只读设备可查看待复核提示但不能启动复核", async () => {
    const batch = collaborationBatch({ pendingAssignmentId: null });
    batch.assignments = batch.assignments.map((entry) => ({ ...entry, status: "succeeded" }));
    pageEnv.collaborationLatest = batch;
    localStorage.setItem("moon.device.info", JSON.stringify({ name: "只读", pairedAt: 1, scope: "read_only" }));
    try {
      await renderRoomPage();
      const notice = await screen.findByRole("region", { name: "分工待复核" });
      const review = within(notice).getByRole("button", { name: "开始轮次复核" });
      expect(review.hasAttribute("disabled")).toBe(true);
      fireEvent.click(review);
      expect(pageEnv.collaborationsContinue).not.toHaveBeenCalled();
    } finally {
      localStorage.removeItem("moon.device.info");
    }
  });

  it("分工步骤继续调用协作接口并接受新快照", async () => {
    const collaboration = collaborationBatch();
    pageEnv.collaborationLatest = collaboration;
    pageEnv.collaborationsContinue.mockResolvedValue({
      ...collaboration,
      awaitingStep: false,
      pendingAssignmentId: null,
      updatedAt: 2,
      assignments: [
        { ...collaboration.assignments[0]!, status: "running", startedAt: 2 },
      ],
    });

    await renderRoomPage();
    fireEvent.click(screen.getByRole("tab", { name: /概览/ }));
    const overview = await screen.findByRole("tabpanel", { name: /概览/ });
    fireEvent.click(
      await within(overview).findByRole("button", { name: "继续第 1 步" }),
    );
    await waitFor(() =>
      expect(pageEnv.collaborationsContinue).toHaveBeenCalledWith(1, 9),
    );
    expect(within(overview).getByText("进行中")).toBeTruthy();
  });

  it("分工步骤跳过调用跳过接口并接受新快照", async () => {
    const collaboration = collaborationBatch();
    pageEnv.collaborationLatest = collaboration;
    pageEnv.collaborationsSkip.mockResolvedValue({
      ...collaboration,
      pendingAssignmentId: null,
      updatedAt: 2,
      assignments: [
        { ...collaboration.assignments[0]!, status: "skipped", finishedAt: 2 },
      ],
    });

    await renderRoomPage();
    fireEvent.click(screen.getByRole("tab", { name: /概览/ }));
    const overview = await screen.findByRole("tabpanel", { name: /概览/ });
    fireEvent.click(
      await within(overview).findByRole("button", { name: "跳过第 1 步" }),
    );
    await waitFor(() =>
      expect(pageEnv.collaborationsSkip).toHaveBeenCalledWith(1, 9),
    );
    expect(within(overview).getByText("已跳过")).toBeTruthy();
  });

  it("分工步骤返工提交内联要求", async () => {
    const base = collaborationBatch();
    const collaboration = collaborationBatch({
      pendingAssignmentId: null,
      assignments: [
        {
          ...base.assignments[0]!,
          status: "succeeded",
          startedAt: 1,
          finishedAt: 2,
        },
      ],
    });
    pageEnv.collaborationLatest = collaboration;
    pageEnv.collaborationsRework.mockResolvedValue({
      ...collaboration,
      updatedAt: 2,
      assignments: [
        { ...collaboration.assignments[0]!, status: "running", attempt: 2 },
      ],
    });

    await renderRoomPage();
    fireEvent.click(screen.getByRole("tab", { name: /概览/ }));
    const overview = await screen.findByRole("tabpanel", { name: /概览/ });
    fireEvent.click(
      await within(overview).findByRole("button", { name: "返工上一步" }),
    );
    fireEvent.change(screen.getByLabelText("返工要求（可选）"), {
      target: { value: "  修正边界  " },
    });
    fireEvent.click(screen.getByRole("button", { name: "确认返工" }));
    await waitFor(() =>
      expect(pageEnv.collaborationsRework).toHaveBeenCalledWith(
        1,
        9,
        "修正边界",
      ),
    );
  });

  it("分工操作失败显示现有错误条并保留快照", async () => {
    const collaboration = collaborationBatch();
    pageEnv.collaborationLatest = collaboration;
    pageEnv.collaborationsContinue.mockRejectedValueOnce(
      new Error("分工操作失败"),
    );

    await renderRoomPage();
    fireEvent.click(screen.getByRole("tab", { name: /概览/ }));
    const overview = await screen.findByRole("tabpanel", { name: /概览/ });
    fireEvent.click(
      await within(overview).findByRole("button", { name: "继续第 1 步" }),
    );
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("分工操作失败");
    expect(within(overview).getByText("排队中")).toBeTruthy();
  });

  it("编辑回填消息内容，保存调用 PATCH 后退出编辑并刷新", async () => {
    const { panel, textarea } = await renderRoomPage();
    const first = within(panel).getAllByRole("listitem")[0];

    fireEvent.click(within(first).getByRole("button", { name: "编辑" }));

    expect(textarea.value).toBe("第一条待编辑");
    expect(screen.getByText(/正在编辑排队消息 #2/)).toBeTruthy();
    expect(within(first).getByRole("button", { name: "编辑中" })).toBeTruthy();

    fireEvent.change(textarea, { target: { value: "  第一条改后  " } });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));

    await waitFor(() =>
      expect(pageEnv.patchQueueJob).toHaveBeenCalledWith(1, 2, "第一条改后"),
    );
    expect(pageEnv.chat.refreshQueue).toHaveBeenCalled();
    expect(pageEnv.chat.reloadMessages).toHaveBeenCalled();
    await waitFor(() => expect(textarea.value).toBe(""));
    expect(screen.queryByText(/正在编辑排队消息/)).toBeNull();
  });

  it("取消编辑恢复进入编辑前的草稿", async () => {
    const { panel, textarea } = await renderRoomPage();
    fireEvent.change(textarea, { target: { value: "未发送的草稿" } });

    const second = within(panel).getAllByRole("listitem")[1];
    fireEvent.click(within(second).getByRole("button", { name: "编辑" }));
    expect(textarea.value).toBe("第二条待插队");

    fireEvent.change(textarea, { target: { value: "临时改动" } });
    fireEvent.click(screen.getByRole("button", { name: "取消编辑" }));

    expect(textarea.value).toBe("未发送的草稿");
    expect(screen.queryByText(/正在编辑排队消息/)).toBeNull();
  });

  it("插队按钮调用 promote 接口", async () => {
    const { panel } = await renderRoomPage();
    const second = within(panel).getAllByRole("listitem")[1];

    fireEvent.click(within(second).getByRole("button", { name: "插队" }));

    await waitFor(() =>
      expect(pageEnv.promoteQueueJob).toHaveBeenCalledWith(1, 3),
    );
  });

  it("停止全部调用队列接口并刷新运行态", async () => {
    const { panel } = await renderRoomPage();

    fireEvent.click(within(panel).getByRole("button", { name: "停止全部" }));

    await waitFor(() =>
      expect(pageEnv.stopAllQueue).toHaveBeenCalledWith(1),
    );
    expect(pageEnv.chat.refreshQueue).toHaveBeenCalled();
  });

  it("保存失败保留编辑态并在 composer 上方显示错误", async () => {
    pageEnv.patchQueueJob.mockRejectedValueOnce(
      new Error("排队任务已开始运行，无法编辑"),
    );
    const { panel, textarea } = await renderRoomPage();
    const first = within(panel).getAllByRole("listitem")[0];

    fireEvent.click(within(first).getByRole("button", { name: "编辑" }));
    fireEvent.change(textarea, { target: { value: "改后内容" } });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("排队任务已开始运行，无法编辑");
    expect(screen.getByText(/正在编辑排队消息 #2/)).toBeTruthy();
  });

  it("空输入时连续 ArrowUp 调回更早提示，ArrowDown 逐条前进", async () => {
    const { textarea } = await renderRoomPage();

    fireEvent.keyDown(textarea, { key: "ArrowUp" });
    expect(textarea.value).toBe("第二条待插队");

    fireEvent.keyDown(textarea, { key: "ArrowUp" });
    expect(textarea.value).toBe("第一条待编辑");

    fireEvent.keyDown(textarea, { key: "ArrowDown" });
    expect(textarea.value).toBe("第二条待插队");

    fireEvent.keyDown(textarea, { key: "ArrowDown" });
    expect(textarea.value).toBe("");
  });

  it("发送失败后重试复用同一幂等键，成功后换新键", async () => {
    pageEnv.sendMessage.mockRejectedValueOnce(new Error("网络错误"));
    const { textarea } = await renderRoomPage();

    fireEvent.change(textarea, { target: { value: "重试消息" } });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));
    await waitFor(() => expect(pageEnv.sendMessage).toHaveBeenCalledTimes(1));
    const firstKey = pageEnv.sendMessage.mock.calls[0][4];
    expect(typeof firstKey).toBe("string");
    expect((await screen.findByRole("alert")).textContent).toContain("网络错误");

    // 同一内容再次点击发送等同重试，必须复用同一个键。
    fireEvent.click(screen.getByRole("button", { name: "发送" }));
    await waitFor(() => expect(pageEnv.sendMessage).toHaveBeenCalledTimes(2));
    expect(pageEnv.sendMessage.mock.calls[1][4]).toBe(firstKey);
    await waitFor(() => expect(textarea.value).toBe(""));

    // 成功发送后重新输入同样内容属于新请求，使用新键。
    fireEvent.change(textarea, { target: { value: "重试消息" } });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));
    await waitFor(() => expect(pageEnv.sendMessage).toHaveBeenCalledTimes(3));
    expect(pageEnv.sendMessage.mock.calls[2][4]).not.toBe(firstKey);
  });
});

describe("RoomPage 建议下一提示", () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    vi.unstubAllGlobals();
    pageEnv.chat.suggestion = null;
  });

  function renderWithSuggestion() {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    pageEnv.chat.suggestion = {
      roomId: 1,
      runId: 41,
      text: "补充一条回归测试",
      createdAt: 1,
    };
    render(<RoomPage />);
  }

  it("点击建议填入草稿并关闭建议条", async () => {
    renderWithSuggestion();
    const textarea = (await screen.findByRole("textbox")) as HTMLTextAreaElement;

    fireEvent.click(await screen.findByText("补充一条回归测试"));
    expect(textarea.value).toBe("补充一条回归测试");
    expect(pageEnv.chat.dismissSuggestion).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(document.activeElement).toBe(textarea));
  });

  it("× 关闭建议条只触发关闭回调", async () => {
    renderWithSuggestion();
    fireEvent.click(
      await screen.findByRole("button", { name: "关闭建议" }),
    );
    expect(pageEnv.chat.dismissSuggestion).toHaveBeenCalledTimes(1);
    expect(pageEnv.sendMessage).not.toHaveBeenCalled();
  });

  it("没有建议时不渲染建议条", async () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    pageEnv.chat.suggestion = null;
    render(<RoomPage />);
    expect(screen.queryByRole("status", { name: "建议下一提示" })).toBeNull();
  });
});

describe("RoomPage 消息筛选接线", () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    vi.unstubAllGlobals();
  });

  function renderPage() {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    render(<RoomPage />);
  }

  it("选择成员后只保留该成员消息，清除筛选后恢复全部", async () => {
    renderPage();
    const select = await screen.findByLabelText("按成员筛选");
    const list = document.querySelector(".message-list") as HTMLElement;
    expect(await within(list).findByText("第一条待编辑")).toBeTruthy();

    fireEvent.change(select, { target: { value: "2" } });
    expect(await within(list).findByText("当前筛选没有消息。")).toBeTruthy();
    expect(within(list).queryByText("第一条待编辑")).toBeNull();

    fireEvent.click(within(list).getByRole("button", { name: "清除筛选" }));
    expect(await within(list).findByText("第一条待编辑")).toBeTruthy();
    expect(within(list).queryByText("当前筛选没有消息。")).toBeNull();
  });
});

function message(overrides: Partial<Message> = {}): Message {
  return {
    id: 301,
    roomId: 1,
    seq: 1,
    senderType: "user",
    senderAgentId: null,
    status: "final",
    kind: "reply",
    runId: null,
    content: "房间消息",
    taskId: null,
    createdAt: 1,
    ...overrides,
  };
}

function renderCard(
  overrides: Partial<Message> = {},
  runId: number | null = null,
  name = "我",
) {
  const handlers = {
    onInspectRun: vi.fn(),
    onReply: vi.fn(),
    onSideChat: vi.fn(),
    onCopy: vi.fn(),
    onCopyLink: vi.fn(),
    onToggleReaction: vi.fn(),
    onJumpToMessage: vi.fn(),
    onLayoutChange: vi.fn(),
  };
  render(
    <MessageCard
      message={message(overrides)}
      name={name}
      isContinuation={false}
      isModerator={false}
      moderatorId={null}
      agentNameById={new Map()}
      quoted={undefined}
      quotedName={null}
      replyToId={null}
      mentionNames={[]}
      durationMs={null}
      runId={runId}
      onInspectRun={handlers.onInspectRun}
      onReply={handlers.onReply}
      onSideChat={handlers.onSideChat}
      onCopy={handlers.onCopy}
      onCopyLink={handlers.onCopyLink}
      onToggleReaction={handlers.onToggleReaction}
      onJumpToMessage={handlers.onJumpToMessage}
      copied={false}
      copiedLink={false}
      reactionBusy={false}
      flash={false}
      onLayoutChange={handlers.onLayoutChange}
    />,
  );
  const article = document.getElementById("message-301");
  if (article === null) {
    throw new Error("消息 article 未渲染");
  }
  return { article, ...handlers };
}

async function openMenu(article: HTMLElement): Promise<HTMLElement> {
  const notPrevented = fireEvent.contextMenu(article, {
    clientX: 120,
    clientY: 160,
  });
  expect(notPrevented).toBe(false);
  return screen.findByRole("menu", { name: "消息操作" });
}

describe("RoomQueueList", () => {
  afterEach(() => {
    cleanup();
  });

  function queueJob(
    overrides: Partial<QueueJob> & Pick<QueueJob, "id" | "kind" | "state">,
  ): QueueJob {
    const base = {
      roomId: 1,
      agentId: 2,
      label: `成员${overrides.id}`,
      position: overrides.state === "waiting" ? 1 : 0,
      enqueuedAt: 1_000,
      startedAt: overrides.state === "running" ? 2_000 : null,
      finishedAt: null,
      error: null,
      messageId: null,
      batchId: null,
      batchIndex: null,
      batchTotal: null,
    };
    return { ...base, ...overrides };
  }

  function renderQueue(
    queue: QueueSnapshot,
    messages: Message[] = [],
    editingJobId: number | null = null,
  ) {
    const handlers = {
      onCancel: vi.fn(),
      onPromote: vi.fn(),
      onMove: vi.fn(),
      onEdit: vi.fn(),
    };
    render(
      <RoomQueueList
        queue={queue}
        messages={messages}
        now={5_000}
        cancellingJobId={null}
        promotingJobId={null}
        movingJobId={null}
        editingJobId={editingJobId}
        editingBusy={false}
        {...handlers}
      />,
    );
    return handlers;
  }

  it("排队项显示摘要与编辑/插队，运行中不提供编辑/插队", () => {
    const running = queueJob({ id: 1, kind: "chat", state: "running" });
    const first = queueJob({
      id: 2,
      kind: "chat",
      state: "waiting",
      position: 1,
      messageId: 10,
    });
    const second = queueJob({
      id: 3,
      kind: "moderator",
      state: "waiting",
      position: 2,
      messageId: 11,
    });
    const handlers = renderQueue(
      { roomId: 1, paused: false, busy: true, jobs: [running, first, second] },
      [
        message({ id: 10, content: "第一条待编辑" }),
        message({ id: 11, content: "第二条待插队" }),
      ],
    );

    const items = screen.getAllByRole("listitem");
    expect(items).toHaveLength(3);
    expect(
      within(items[0]).queryByRole("button", { name: "编辑" }),
    ).toBeNull();
    expect(
      within(items[0]).queryByRole("button", { name: "插队" }),
    ).toBeNull();
    expect(within(items[1]).getByText("第一条待编辑")).toBeTruthy();
    expect(
      within(items[1]).getByRole("button", { name: "编辑" }),
    ).toBeTruthy();
    expect(
      within(items[1]).queryByRole("button", { name: "插队" }),
    ).toBeNull();
    expect(
      within(items[2]).getByRole("button", { name: "插队" }),
    ).toBeTruthy();

    fireEvent.click(within(items[1]).getByRole("button", { name: "编辑" }));
    expect(handlers.onEdit).toHaveBeenCalledWith(first);
    fireEvent.click(within(items[2]).getByRole("button", { name: "插队" }));
    expect(handlers.onPromote).toHaveBeenCalledWith(3);
  });

  it("附件或回复引用消息不显示编辑按钮", () => {
    const job = queueJob({
      id: 2,
      kind: "chat",
      state: "waiting",
      messageId: 10,
    });
    renderQueue({ roomId: 1, paused: false, busy: true, jobs: [job] }, [
      message({
        id: 10,
        attachments: [
          { id: 1, name: "a.txt", mimeType: "text/plain", size: 1, createdAt: 1 },
        ],
      }),
    ]);

    expect(screen.queryByRole("button", { name: "编辑" })).toBeNull();
    expect(screen.getByRole("button", { name: "取消" })).toBeTruthy();
  });

  it("空队列按暂停状态显示不同文案", () => {
    renderQueue({ roomId: 1, paused: false, busy: false, jobs: [] });
    expect(screen.getByText("队列空闲")).toBeTruthy();
    cleanup();
    renderQueue({ roomId: 1, paused: true, busy: false, jobs: [] });
    expect(screen.getByText("队列已暂停，暂无任务")).toBeTruthy();
  });
});

describe("MessageCard 附件", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    Reflect.deleteProperty(URL, "createObjectURL");
    Reflect.deleteProperty(URL, "revokeObjectURL");
    delete window.__MOON_API_TOKEN__;
  });

  it("图片附件经带令牌请求取得对象地址后展示", async () => {
    window.__MOON_API_TOKEN__ = "token-123";
    const fetchMock = vi.fn().mockResolvedValue(
      new Response("img", { status: 200, headers: { "content-type": "image/png" } }),
    );
    vi.stubGlobal("fetch", fetchMock);
    const createObjectURL = vi.fn(() => "blob:attachment-42");
    Object.assign(URL, {
      createObjectURL,
      revokeObjectURL: vi.fn(),
    });

    renderCard({
      attachments: [
        { id: 42, name: "图.png", mimeType: "image/png", size: 2048, createdAt: 1 },
      ],
    });

    const image = await screen.findByRole("img", { name: "图.png" });
    expect(image.getAttribute("src")).toBe("blob:attachment-42");
    expect(
      image.getAttribute("src")?.endsWith("/api/attachments/42"),
    ).toBe(false);

    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [requestUrl, init] = fetchMock.mock.calls[0];
    expect(requestUrl).toBe("/api/attachments/42");
    expect((init.headers as Headers).get("Authorization")).toBe(
      "Bearer token-123",
    );
  });
});

describe("MessageCard 右键菜单", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("可交互消息暴露菜单语义并按 AC-002 顺序渲染菜单项", async () => {
    const { article } = renderCard({}, 7);

    expect(article.getAttribute("aria-haspopup")).toBe("menu");

    const menu = await openMenu(article);
    const labels = within(menu)
      .getAllByRole("menuitem")
      .map((item) => item.textContent?.trim());

    expect(labels).toEqual([
      "回复",
      "复制文本",
      "复制消息链接",
      "👍",
      "❤️",
      "😄",
      "🎉",
      "👀",
      "🙏",
      "执行详情",
    ]);
    expect(within(menu).getAllByRole("separator")).toHaveLength(2);
  });

  it("菜单项调用与消息绑定的房间回调", async () => {
    const {
      article,
      onReply,
      onCopy,
      onCopyLink,
      onToggleReaction,
      onInspectRun,
    } = renderCard({}, 7);

    await openMenu(article);
    fireEvent.click(screen.getByRole("menuitem", { name: "回复" }));
    expect(onReply).toHaveBeenCalledWith(
      expect.objectContaining({ id: 301 }),
    );

    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    await openMenu(article);
    fireEvent.click(screen.getByRole("menuitem", { name: "复制文本" }));
    expect(onCopy).toHaveBeenCalledWith(
      expect.objectContaining({ id: 301 }),
    );

    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    await openMenu(article);
    fireEvent.click(screen.getByRole("menuitem", { name: "复制消息链接" }));
    expect(onCopyLink).toHaveBeenCalledWith(
      expect.objectContaining({ id: 301 }),
    );

    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    await openMenu(article);
    fireEvent.click(screen.getByRole("menuitem", { name: "👍" }));
    expect(onToggleReaction).toHaveBeenCalledWith(301, "👍");

    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    await openMenu(article);
    fireEvent.click(screen.getByRole("menuitem", { name: "执行详情" }));
    expect(onInspectRun).toHaveBeenCalledWith(7);
  });

  it("流式消息不接管右键，也不声明菜单语义", async () => {
    const { article } = renderCard({ status: "streaming" });

    expect(article.getAttribute("aria-haspopup")).toBeNull();
    const notPrevented = fireEvent.contextMenu(article, {
      clientX: 10,
      clientY: 10,
    });

    expect(notPrevented).toBe(true);
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("阶段总结消息不接管右键", () => {
    const { article } = renderCard({ kind: "progress" });

    expect(article.getAttribute("aria-haspopup")).toBeNull();
    const notPrevented = fireEvent.contextMenu(article, {
      clientX: 10,
      clientY: 10,
    });

    expect(notPrevented).toBe(true);
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("runId 为空时菜单没有执行详情", async () => {
    const { article } = renderCard({}, null);

    const menu = await openMenu(article);

    expect(
      within(menu).queryByRole("menuitem", { name: "执行详情" }),
    ).toBeNull();
    expect(within(menu).getAllByRole("separator")).toHaveLength(1);
  });

  it("智能体消息提供与成员边聊入口，用户消息不提供", async () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    const agent = renderCard(
      { senderType: "agent", senderAgentId: 7, content: "结论" },
      7,
      "小助手",
    );
    const actions = screen.getByRole("group", { name: "消息操作" });
    expect(
      within(actions).getByRole("button", { name: "与 小助手 边聊" }),
    ).toBeTruthy();

    const menu = await openMenu(agent.article);
    fireEvent.click(
      within(menu).getByRole("menuitem", { name: "与 小助手 边聊" }),
    );
    expect(agent.onSideChat).toHaveBeenCalledWith(
      expect.objectContaining({ id: 301 }),
    );

    cleanup();
    const user = renderCard({ senderType: "user" }, 7, "我");
    const userActions = screen.getByRole("group", { name: "消息操作" });
    expect(
      within(userActions).queryByRole("button", { name: /边聊/ }),
    ).toBeNull();
    const userMenu = await openMenu(user.article);
    expect(
      within(userMenu).queryByRole("menuitem", { name: /边聊/ }),
    ).toBeNull();
  });
});

describe("RoomPage 话题检查器接线", () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    vi.unstubAllGlobals();
  });

  it("从消息行打开话题并在面板内发送线程回复", async () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    render(<RoomPage />);
    await waitFor(() =>
      expect(document.getElementById("message-10")).not.toBeNull(),
    );
    const article = document.getElementById("message-10");
    expect(article).not.toBeNull();

    fireEvent.click(
      within(article!).getByRole("button", { name: "话题" }),
    );
    const dialog = await screen.findByRole("dialog", { name: "话题" });
    await waitFor(() => expect(pageEnv.loadThread).toHaveBeenCalledWith(1, 10));
    expect(within(dialog).getByText("话题内的回复")).toBeTruthy();
    expect(within(dialog).getByText("共 1 条回复")).toBeTruthy();

    fireEvent.change(within(dialog).getByLabelText("话题回复"), {
      target: { value: "@成员2 继续" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "发送" }));

    await waitFor(() =>
      expect(pageEnv.sendMessage).toHaveBeenLastCalledWith(
        1,
        "@成员2 继续",
        [],
        null,
        null,
        10,
      ),
    );
  }, 10_000);

  it("删除话题根时确认保留回复并软删消息", async () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    const confirm = vi.fn(() => true);
    vi.stubGlobal("confirm", confirm);
    render(<RoomPage />);
    await waitFor(() =>
      expect(document.getElementById("message-10")).not.toBeNull(),
    );
    const article = document.getElementById("message-10");

    fireEvent.contextMenu(article!, { clientX: 20, clientY: 30 });
    const menu = await screen.findByRole("menu", { name: "消息操作" });
    fireEvent.click(
      within(menu).getByRole("menuitem", { name: "删除消息" }),
    );

    await waitFor(() => expect(pageEnv.removeMessage).toHaveBeenCalledWith(1, 10));
    expect(confirm).toHaveBeenCalledWith(
      "删除根消息？话题内的 1 条回复会保留。",
    );
    expect(pageEnv.chat.mergeMessage).toHaveBeenCalledWith(
      expect.objectContaining({ id: 10, deletedAt: 10 }),
    );
  }, 10_000);

  it("已删除的用户消息恢复原文并合并回时间线", async () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    const original = pageEnv.chat.messages;
    pageEnv.chat.messages = [
      {
        ...original[0]!,
        content: "",
        deletedAt: 10,
        threadReplyCount: 1,
      },
    ];
    try {
      render(<RoomPage />);
      fireEvent.click(
        await screen.findByRole("button", { name: "恢复消息" }),
      );
      await waitFor(() =>
        expect(pageEnv.restoreMessage).toHaveBeenCalledWith(1, 10),
      );
      expect(pageEnv.chat.mergeMessage).toHaveBeenCalledWith(
        expect.objectContaining({ id: 10, content: "第一条待编辑" }),
      );
    } finally {
      pageEnv.chat.messages = original;
    }
  }, 10_000);

  it("主线已软删的话题根显示「根消息已删除」并保留回复数入口", async () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    const original = pageEnv.chat.messages;
    pageEnv.chat.messages = [
      {
        ...original[0]!,
        content: "",
        deletedAt: 10,
        threadReplyCount: 1,
      },
    ];
    try {
      render(<RoomPage />);
      await waitFor(() =>
        expect(screen.getByText("根消息已删除")).toBeTruthy(),
      );
      expect(screen.queryByText("第一条待编辑")).toBeNull();
      expect(
        screen.getByRole("button", { name: "话题 · 1" }),
      ).toBeTruthy();
    } finally {
      pageEnv.chat.messages = original;
    }
  }, 10_000);
});

describe("RoomPage 房间设置抽屉", () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    vi.unstubAllGlobals();
  });

  it("保存名称后刷新房间，并从归档区复用清理历史", async () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    render(<RoomPage />);

    fireEvent.click(
      await screen.findByRole("button", { name: "房间设置" }),
    );
    const dialog = await screen.findByRole("dialog", { name: "房间设置" });
    const name = within(dialog).getByRole("textbox", { name: "名称" });
    expect((name as HTMLInputElement).value).toBe("测试房间");
    fireEvent.change(name, { target: { value: "改名房" } });
    fireEvent.click(
      within(dialog).getByRole("button", { name: "保存修改" }),
    );

    await waitFor(() =>
      expect(pageEnv.updateRoom).toHaveBeenCalledWith(
        1,
        expect.objectContaining({ name: "改名房" }),
      ),
    );
    await within(dialog).findByDisplayValue("改名房");

    fireEvent.click(within(dialog).getByRole("tab", { name: "归档" }));
    fireEvent.click(
      within(dialog).getByRole("button", { name: "清理历史…" }),
    );
    expect(
      screen.queryByRole("dialog", { name: "房间设置" }),
    ).toBeNull();
    expect(
      screen.getByRole("heading", { name: "清理历史消息" }),
    ).toBeTruthy();
  }, 10_000);

  it("归档区确认删除后调用删除接口并返回房间列表", async () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    vi.stubGlobal("confirm", vi.fn(() => true));
    render(<RoomPage />);

    fireEvent.click(
      await screen.findByRole("button", { name: "房间设置" }),
    );
    const dialog = await screen.findByRole("dialog", { name: "房间设置" });
    fireEvent.click(within(dialog).getByRole("tab", { name: "归档" }));
    fireEvent.click(within(dialog).getByRole("button", { name: "删除房间" }));

    await waitFor(() => expect(pageEnv.removeRoom).toHaveBeenCalledWith(1));
    expect(pageEnv.navigate).toHaveBeenCalledWith("/rooms");
  }, 10_000);
});

describe("RoomPage 搜索与定位", () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    vi.unstubAllGlobals();
    pageEnv.searchParams = new URLSearchParams();
    pageEnv.search.mockReset();
    window.localStorage.clear();
  });

  async function renderRoomPage() {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    render(<RoomPage />);
    await waitFor(() =>
      expect(document.getElementById("message-10")).not.toBeNull(),
    );
  }

  it("?messageId= 在历史加载后定位并高亮，随后清理参数", async () => {
    pageEnv.searchParams = new URLSearchParams("messageId=10");
    await renderRoomPage();

    await waitFor(() =>
      expect(
        document.getElementById("message-10")?.className,
      ).toContain("is-flash"),
    );
    expect(pageEnv.searchParams.get("messageId")).toBeNull();
  });

  it("房间内搜索命中后跳转并高亮目标消息", async () => {
    pageEnv.search.mockResolvedValue({
      query: "部署",
      messages: [
        {
          messageId: 11,
          roomId: 1,
          roomName: "测试房间",
          roomType: "group",
          senderType: "user",
          senderName: null,
          snippet: "先\u0001部署\u0002再验证",
          createdAt: 2,
        },
      ],
      tasks: [],
      sessions: [],
    });
    await renderRoomPage();

    fireEvent.click(screen.getByRole("button", { name: "搜索消息" }));
    const input = await screen.findByRole("searchbox", {
      name: "搜索房间消息",
    });
    fireEvent.change(input, { target: { value: "部署" } });

    await waitFor(() =>
      expect(pageEnv.search).toHaveBeenCalledWith(
        "部署",
        expect.objectContaining({ kind: "messages", roomId: 1 }),
      ),
    );
    const option = await screen.findByRole("option", { name: /部署/ });
    fireEvent.click(option);

    await waitFor(() =>
      expect(
        document.getElementById("message-11")?.className,
      ).toContain("is-flash"),
    );
    // 搜索面板保持打开，主时间线筛选未被改写。
    expect(screen.getByRole("searchbox", { name: "搜索房间消息" })).toBeTruthy();
  });
});

describe("RoomPage 运行活动组", () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    vi.unstubAllGlobals();
    pageEnv.chat.activitiesByRun = {};
    pageEnv.chat.messages.pop();
  });

  it("activitiesByRun 非空时房间时间线展示活动组", async () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    pageEnv.chat.messages.push({
      id: 99,
      roomId: 1,
      seq: 99,
      senderType: "agent",
      senderAgentId: 2,
      status: "final",
      kind: "reply",
      runId: 41,
      content: "回复",
      taskId: null,
      createdAt: 99,
    });
    pageEnv.chat.activitiesByRun = {
      41: [
        {
          runId: 41,
          seq: 1,
          kind: "tool",
          title: "调用 shell",
          detail: "ls",
          toolCallId: "t1",
          toolName: "shell",
          input: '{"command":"ls"}',
          at: 10,
        },
        {
          runId: 41,
          seq: 2,
          kind: "tool",
          title: "shell 完成",
          detail: "ok",
          toolCallId: "t1",
          ok: true,
          at: 20,
        },
      ],
    };

    render(<RoomPage />);

    expect(pageEnv.chatOptions?.collectActivities).toBe(true);
    expect(
      await screen.findByRole("region", { name: "运行活动" }),
    ).toBeTruthy();
    const head = document.querySelector(
      "button.activity-tool-head",
    ) as HTMLButtonElement;
    expect(head.textContent).toContain("已执行");
    expect(head.textContent).toContain("ls");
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
    pageEnv.chat.messages.push({
      id: 100,
      roomId: 1,
      seq: 100,
      senderType: "agent",
      senderAgentId: 2,
      status: "streaming",
      kind: "reply",
      runId: 41,
      content: "",
      taskId: null,
      createdAt: 5,
    });
    pageEnv.chat.activitiesByRun = {
      41: [
        {
          runId: 41,
          seq: 1,
          kind: "tool",
          title: "调用 shell",
          detail: "ls",
          toolCallId: "t1",
          toolName: "shell",
          input: '{"command":"ls"}',
          at: 10,
        },
      ],
    };

    render(<RoomPage />);

    expect(
      await screen.findByRole("region", { name: "运行活动" }),
    ).toBeTruthy();
    expect(document.getElementById("message-100")).toBeNull();
    expect(screen.queryByText("正在思考…")).toBeNull();
  });
});
