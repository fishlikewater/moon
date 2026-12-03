// @vitest-environment jsdom
import { createRef } from "react";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type {
  CollaborationBatch,
  Discussion,
  Message,
  QueueSnapshot,
  Room,
  RoomFiles,
} from "@moon/shared";
import { RoomSidebar, type RoomSidebarProps } from "./RoomSidebar";

const room: Room = {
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

const discussion: Discussion = {
  id: 7,
  roomId: 1,
  topic: "要不要继续",
  status: "running",
  currentRound: 1,
  maxRounds: 3,
  participantIds: [2],
  createdByAgentId: null,
  stopReason: null,
  summary: "先讨论一轮",
  createdAt: 1,
  updatedAt: 2,
};

const collaboration: CollaborationBatch = {
  id: 9,
  roomId: 1,
  moderatorAgentId: 3,
  userMessageId: 10,
  status: "running",
  currentRound: 1,
  maxRounds: 2,
  stopReason: null,
  stopRequested: false,
  awaitingStep: false,
  pendingAssignmentId: null,
  summary: "汇总草稿",
  reviewRunId: null,
  assignments: [
    {
      id: 1,
      batchId: 9,
      round: 1,
      agentId: 2,
      instruction: "写一段",
      status: "running",
      runId: 11,
      messageId: 12,
      error: null,
      startedAt: 1,
      attempt: 1,
      feedback: null,
      createdAt: 1,
      finishedAt: null,
    },
  ],
  createdAt: 1,
  updatedAt: 2,
};

const queue: QueueSnapshot = {
  roomId: 1,
  paused: false,
  busy: false,
  jobs: [
    {
      id: 3,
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
      messageId: 30,
      batchId: null,
      batchIndex: null,
      batchTotal: null,
    },
    {
      id: 4,
      roomId: 1,
      agentId: 2,
      label: "成员2·后续",
      kind: "chat",
      state: "waiting",
      position: 2,
      enqueuedAt: 2_000,
      startedAt: null,
      finishedAt: null,
      error: null,
      messageId: null,
      batchId: null,
      batchIndex: null,
      batchTotal: null,
    },
  ],
};

const queueMessage: Message = {
  id: 30,
  roomId: 1,
  seq: 1,
  senderType: "user",
  senderAgentId: null,
  status: "final",
  kind: "reply",
  runId: null,
  content: "原始消息",
  taskId: null,
  createdAt: 1,
};

const files: RoomFiles = {
  roomId: 1,
  roots: [
    {
      id: "room-0",
      label: "主工作区",
      kind: "room",
      agentId: null,
      path: "E:/workspace/room-1",
      files: [{ path: "src/app.ts", size: 2048, modifiedAt: 1 }],
      truncated: false,
    },
  ],
};

function renderSidebar(overrides: Partial<RoomSidebarProps> = {}) {
  const props: RoomSidebarProps = {
    room,
    connected: true,
    members: [
      { id: 2, name: "成员2", builtinRole: null },
      { id: 3, name: "主持人", builtinRole: "moderator" },
    ],
    builtinModerator: { id: 3, name: "主持人", builtinRole: "moderator" },
    sideTab: "overview",
    onSideTabChange: vi.fn(),
    onSideTabKeyDown: vi.fn(),
    closeButtonRef: createRef<HTMLButtonElement>(),
    onClose: vi.fn(),
    permissionSaving: false,
    onChangePermissionMode: vi.fn(),
    contextAgentId: 2,
    contextPreview: null,
    contextLoading: false,
    runningRuns: [],
    onOpenRun: vi.fn(),
    discussion: null,
    discussionRunning: false,
    discussionParticipantNames: "",
    discussionStopReason: null,
    stoppingDiscussion: false,
    resumingDiscussion: false,
    onStopDiscussion: vi.fn(),
    onResumeDiscussion: vi.fn(),
    collaboration: null,
    collaborationCounts: {
      total: 0,
      queued: 0,
      running: 0,
      succeeded: 0,
      failed: 0,
      skipped: 0,
    },
    collaborationRunning: false,
    collaborationSummary: "",
    agentNameById: new Map([[2, "成员2"]]),
    stoppingCollaboration: false,
    collaborationActionBusy: false,
    collaborationStopReason: null,
    onStopCollaboration: vi.fn(),
    onContinueCollaboration: vi.fn(),
    onSkipCollaborationStep: vi.fn(),
    onReworkCollaborationStep: vi.fn(),
    queue: null,
    queueNotice: null,
    queueError: false,
    queuePauseBusy: false,
    queueStepBusy: false,
    queueStopAllBusy: false,
    onToggleQueuePaused: vi.fn(),
    onStepQueue: vi.fn(),
    onStopAllQueue: vi.fn(),
    messages: [],
    now: 10_000,
    cancellingQueueJobId: null,
    promotingQueueJobId: null,
    movingQueueJobId: null,
    editingQueueJobId: null,
    queueEditSaving: false,
    onCancelJob: vi.fn(),
    onPromoteJob: vi.fn(),
    onMoveJob: vi.fn(),
    onEditJob: vi.fn(),
    roomId: 1,
    files: null,
    filesError: null,
    onRefreshFiles: vi.fn(),
    onFilesError: vi.fn(),
    onInsertMention: vi.fn(),
    ...overrides,
  };
  render(<RoomSidebar {...props} />);
  return props;
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("RoomSidebar", () => {
  it("点击标签把目标面板交给页面并切换当前选中态", () => {
    const props = renderSidebar();
    fireEvent.click(screen.getByRole("tab", { name: /^成员/ }));
    expect(props.onSideTabChange).toHaveBeenCalledWith("members");
  });

  it("当前标签对应的面板可见，其他面板隐藏", () => {
    renderSidebar({ sideTab: "files", files });
    expect(screen.getByRole("tab", { name: /^文件/ }).getAttribute("aria-selected")).toBe(
      "true",
    );
    expect(
      screen.getByRole("tab", { name: /^概览/ }).getAttribute("aria-selected"),
    ).toBe("false");
    const overview = document.getElementById("room-side-panel-overview");
    expect((overview as HTMLElement).hidden).toBe(true);
    const filesPanel = document.getElementById("room-side-panel-files");
    expect((filesPanel as HTMLElement).hidden).toBe(false);
  });

  it("讨论运行时展示停止入口，可续跑时展示继续入口", () => {
    const props = renderSidebar({
      discussion,
      discussionRunning: true,
      discussionParticipantNames: "成员2",
    });
    expect(screen.getByText("要不要继续")).toBeTruthy();
    expect(screen.getByText("参与者：成员2")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "停止讨论" }));
    expect(props.onStopDiscussion).toHaveBeenCalledTimes(1);

    cleanup();
    const resumable = renderSidebar({
      discussion: { ...discussion, status: "failed", stopReason: "internal_error" },
      discussionStopReason: "内部错误",
    });
    expect(screen.getByText("结束原因：内部错误")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "继续讨论" }));
    expect(resumable.onResumeDiscussion).toHaveBeenCalledTimes(1);
  });

  it("委派运行时展示成员状态并允许停止", () => {
    const props = renderSidebar({
      collaboration,
      collaborationRunning: true,
      collaborationCounts: {
        total: 1,
        queued: 0,
        running: 1,
        succeeded: 0,
        failed: 0,
        skipped: 0,
      },
      collaborationSummary: collaboration.summary ?? "",
    });
    expect(screen.getByText("委派进行中")).toBeTruthy();
    expect(screen.getByText("汇总草稿")).toBeTruthy();
    const roundMembers = screen.getByLabelText("当前轮分工步骤");
    expect(within(roundMembers).getByText("成员2")).toBeTruthy();
    expect(within(roundMembers).getByText("进行中")).toBeTruthy();
    expect(within(roundMembers).getByText("第 1/1 步")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "停止委派" }));
    expect(props.onStopCollaboration).toHaveBeenCalledTimes(1);
  });

  it("队列面板渲染任务并透传暂停、编辑、取消与插队操作", () => {
    const props = renderSidebar({
      sideTab: "queue",
      queue,
      messages: [queueMessage],
    });
    const panel = screen.getByRole("tabpanel", { name: /^队列/ });
    expect(within(panel).getByText("成员2")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "暂停队列" }));
    expect(props.onToggleQueuePaused).toHaveBeenCalledTimes(1);

    const items = within(panel).getAllByRole("listitem");
    expect(items).toHaveLength(2);
    fireEvent.click(within(items[0]).getByRole("button", { name: "编辑" }));
    expect(props.onEditJob).toHaveBeenCalledWith(
      expect.objectContaining({ id: 3 }),
    );
    fireEvent.click(within(items[0]).getByRole("button", { name: "取消" }));
    expect(props.onCancelJob).toHaveBeenCalledWith(3);
    fireEvent.click(within(items[1]).getByRole("button", { name: "插队" }));
    expect(props.onPromoteJob).toHaveBeenCalledWith(4);
  });

  it("暂停且有等待任务时提供继续下一位与停止全部，并透传移动", () => {
    const props = renderSidebar({
      sideTab: "queue",
      queue: { ...queue, paused: true, busy: true },
    });
    const panel = screen.getByRole("tabpanel", { name: /^队列/ });
    expect(within(panel).getByText("2 个 · 已暂停")).toBeTruthy();
    fireEvent.click(
      within(panel).getByRole("button", { name: "继续下一位" }),
    );
    expect(props.onStepQueue).toHaveBeenCalledTimes(1);
    fireEvent.click(within(panel).getByRole("button", { name: "停止全部" }));
    expect(props.onStopAllQueue).toHaveBeenCalledTimes(1);

    const items = within(panel).getAllByRole("listitem");
    fireEvent.click(within(items[1]).getByRole("button", { name: "上移" }));
    expect(props.onMoveJob).toHaveBeenCalledWith(4, "up");
  });

  it("未暂停时不显示继续下一位，空队列按 busy 区分收尾", () => {
    renderSidebar({ sideTab: "queue", queue });
    const panel = screen.getByRole("tabpanel", { name: /^队列/ });
    expect(
      within(panel).queryByRole("button", { name: "继续下一位" }),
    ).toBeNull();
    expect(
      within(panel).getByRole("button", { name: "停止全部" }),
    ).toBeTruthy();

    cleanup();
    renderSidebar({
      sideTab: "queue",
      queue: { ...queue, jobs: [], busy: true },
    });
    expect(
      screen.getByText("正在收尾…", { selector: "p.muted.small" }),
    ).toBeTruthy();
    expect(screen.queryByText("队列空闲")).toBeNull();
    expect(screen.queryByRole("button", { name: "停止全部" })).toBeNull();
  });

  it("操作在途时显示进行中文案并禁用头部按钮", () => {
    renderSidebar({
      sideTab: "queue",
      queue: { ...queue, paused: true },
      queueStepBusy: true,
      queueStopAllBusy: true,
    });

    const step = screen.getByRole("button", { name: "放行中…" });
    const stopAll = screen.getByRole("button", { name: "停止中…" });
    expect((step as HTMLButtonElement).disabled).toBe(true);
    expect((stopAll as HTMLButtonElement).disabled).toBe(true);
  });

  it("移动在途时停止全部禁用，避免跨操作快照覆盖", () => {
    renderSidebar({ sideTab: "queue", queue, movingQueueJobId: 4 });

    const stopAll = screen.getByRole("button", { name: "停止全部" });
    expect((stopAll as HTMLButtonElement).disabled).toBe(true);
  });

  it("文件面板渲染文件并可刷新", () => {
    const props = renderSidebar({ sideTab: "files", files });
    expect(screen.getByText("src/app.ts")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "刷新" }));
    expect(props.onRefreshFiles).toHaveBeenCalledTimes(1);
  });

  it("成员面板点击成员时插入 mention", () => {
    const props = renderSidebar({ sideTab: "members" });
    fireEvent.click(screen.getByRole("button", { name: /成员2/ }));
    expect(props.onInsertMention).toHaveBeenCalledWith("成员2");
  });

  it("回复模式按三态显示对应文案", () => {
    renderSidebar({ room: { ...room, noMentionMode: "all" } });
    expect(screen.getByText("全部伙伴响应")).toBeTruthy();
    cleanup();

    renderSidebar({ room: { ...room, noMentionMode: "moderator" } });
    expect(screen.getByText("主持人自动接管")).toBeTruthy();
  });
});
