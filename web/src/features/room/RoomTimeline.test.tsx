// @vitest-environment jsdom
import { createRef } from "react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Message, Room, RunActivity } from "@moon/shared";
import { groupMessages } from "../../components/messageView";
import { RoomTimeline, type RoomTimelineProps } from "./RoomTimeline";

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

function message(overrides: Partial<Message> = {}): Message {
  return {
    id: 1,
    roomId: 1,
    seq: 1,
    senderType: "agent",
    senderAgentId: 2,
    status: "final",
    kind: "reply",
    runId: null,
    content: "第一条回复",
    taskId: null,
    createdAt: 1,
    ...overrides,
  };
}

function renderTimeline(
  overrides: Partial<RoomTimelineProps> = {},
  messages: Message[] = [message()],
) {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  const props: RoomTimelineProps = {
    room,
    messages,
    groupedMessages: groupMessages(messages),
    messageById: new Map(messages.map((item) => [item.id, item])),
    agentNameById: new Map([[2, "成员2"]]),
    builtinModeratorId: 3,
    mentionNames: ["成员2"],
    runDurations: {},
    runIdByMessageId: {},
    activitiesByRun: {},
    activeRuns: {},
    senderName: (item) => (item.senderType === "user" ? "我" : "成员2"),
    messageFilter: "all",
    agentFilter: null,
    members: [{ id: 2, name: "成员2" }],
    onMessageFilterChange: vi.fn(),
    onAgentFilterChange: vi.fn(),
    listRef: createRef<HTMLDivElement>(),
    onScroll: vi.fn(),
    onLayoutChange: vi.fn(),
    stickToBottom: true,
    unseenCount: 0,
    onJumpToLatest: vi.fn(),
    copiedMessageId: null,
    copiedLinkMessageId: null,
    reactionBusyId: null,
    flashMessageId: null,
    onInspectRun: vi.fn(),
    onReply: vi.fn(),
    onSideChat: vi.fn(),
    onCopy: vi.fn(),
    onCopyLink: vi.fn(),
    onToggleReaction: vi.fn(),
    onJumpToMessage: vi.fn(),
    onOpenSearch: vi.fn(),
    searchOpen: false,
    ...overrides,
  };
  render(<RoomTimeline {...props} />);
  return props;
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("RoomTimeline", () => {
  it("点击筛选按钮只把目标筛选交给页面，由页面负责清除成员筛选", () => {
    const props = renderTimeline();
    fireEvent.click(screen.getByRole("button", { name: "主持人" }));
    expect(props.onMessageFilterChange).toHaveBeenCalledWith("moderator");
    expect(props.onAgentFilterChange).not.toHaveBeenCalled();
  });

  it("选择成员时只把成员交给页面，由页面负责清空消息筛选", () => {
    const props = renderTimeline();
    fireEvent.change(screen.getByLabelText("按成员筛选"), {
      target: { value: "2" },
    });
    expect(props.onAgentFilterChange).toHaveBeenCalledWith(2);
    expect(props.onMessageFilterChange).not.toHaveBeenCalled();
  });

  it("没有消息时展示房间引导文案", () => {
    renderTimeline({}, []);
    expect(screen.getByText(/还没有消息/)).toBeTruthy();
  });

  it("全部伙伴响应模式给出对应空态文案", () => {
    renderTimeline({ room: { ...room, noMentionMode: "all" } }, []);
    expect(screen.getByText(/所有伙伴会按顺序依次回复/)).toBeTruthy();
  });

  it("主持人接管模式给出对应空态文案", () => {
    renderTimeline({ room: { ...room, noMentionMode: "moderator" } }, []);
    expect(screen.getByText(/内置主持人会判断直接回答/)).toBeTruthy();
  });

  it("筛选后没有可见消息时给出清除筛选入口", () => {
    const props = renderTimeline({
      groupedMessages: [],
      messages: [message()],
    });
    fireEvent.click(screen.getByRole("button", { name: "清除筛选" }));
    expect(props.onMessageFilterChange).toHaveBeenCalledWith("all");
    expect(props.onAgentFilterChange).toHaveBeenCalledWith(null);
  });

  it("委派轮次变化时插入轮次分隔", () => {
    const first = message({
      id: 1,
      collaboration: { batchId: 5, round: 1, role: "assignment" },
    });
    const second = message({
      id: 2,
      seq: 2,
      content: "第二轮回复",
      collaboration: { batchId: 5, round: 2, role: "assignment" },
    });
    renderTimeline({}, [first, second]);
    expect(screen.getByText("第 2 轮")).toBeTruthy();
  });

  it("消息卡的边聊与表情反应回调透传给页面", () => {
    const props = renderTimeline();
    fireEvent.click(screen.getByRole("button", { name: "与 成员2 边聊" }));
    expect(props.onSideChat).toHaveBeenCalledWith(
      expect.objectContaining({ id: 1 }),
    );

    fireEvent.click(screen.getByRole("button", { name: "添加表情反应" }));
    fireEvent.click(screen.getByRole("button", { name: "添加 👍 反应" }));
    expect(props.onToggleReaction).toHaveBeenCalledWith(1, "👍");
  });

  it("离开底部时显示回到最新并按未读数标注", () => {
    const props = renderTimeline({
      stickToBottom: false,
      unseenCount: 120,
    });
    const button = screen.getByRole("button", { name: /回到最新/ });
    expect(button.getAttribute("aria-label")).toBe("回到最新，120 条未读");
    expect(screen.getByText("99+")).toBeTruthy();
    fireEvent.click(button);
    expect(props.onJumpToLatest).toHaveBeenCalledTimes(1);
  });

  it("消息卡携带持久化 runId 时右键菜单可进入执行详情", () => {
    const props = renderTimeline({}, [message({ runId: 77 })]);
    expect(screen.queryByRole("button", { name: "执行详情" })).toBeNull();
    fireEvent.contextMenu(document.querySelector(".msg") as HTMLElement);
    fireEvent.click(screen.getByRole("menuitem", { name: "执行详情" }));
    expect(props.onInspectRun).toHaveBeenCalledWith(77);
  });

  it("可见消息充足时渲染导航轨并跳转", () => {
    const messages = [
      ...Array.from({ length: 10 }, (_, index) =>
        message({ id: 100 + index, seq: 100 + index }),
      ),
      message({ id: 1, seq: 1, senderType: "user", senderAgentId: null }),
      message({ id: 2, seq: 2, senderType: "user", senderAgentId: null }),
    ];
    const props = renderTimeline({}, messages);

    const rail = screen.getByRole("navigation", { name: "消息导航" });
    fireEvent.click(rail.querySelectorAll(".message-rail-dot")[0]!);
    expect(props.onJumpToMessage).toHaveBeenCalledWith(1);
  });

  it("短会话不渲染导航轨", () => {
    renderTimeline();
    expect(
      screen.queryByRole("navigation", { name: "消息导航" }),
    ).toBeNull();
  });

  it("滚动消息列表时通知页面", () => {
    const props = renderTimeline();
    fireEvent.scroll(document.querySelector(".message-list")!);
    expect(props.onScroll).toHaveBeenCalledTimes(1);
  });

  it("空失败智能体回复不渲染空行，系统失败提示保留", () => {
    const messages = [
      message({
        id: 1,
        seq: 1,
        senderType: "user",
        senderAgentId: null,
        content: "跑一下",
      }),
      message({
        id: 2,
        seq: 2,
        status: "failed",
        content: "",
        runId: 41,
      }),
      message({
        id: 3,
        seq: 3,
        senderType: "system",
        senderAgentId: null,
        content: "智能体「成员2」运行失败：boom",
      }),
    ];
    renderTimeline({}, messages);

    expect(document.getElementById("message-2")).toBeNull();
    expect(document.querySelector(".msg-failed")).toBeNull();
    expect(document.querySelector(".status-pill.blocked")).toBeNull();
    expect(screen.getByText("智能体「成员2」运行失败：boom")).toBeTruthy();
    expect(document.querySelectorAll(".msg")).toHaveLength(2);
  });
});

describe("RoomTimeline 运行活动组", () => {
  // 活动时间与消息 createdAt 使用同一毫秒尺度，验证时序交错。
  function runActivities(): RunActivity[] {
    return [
      { runId: 41, seq: 1, kind: "reasoning", title: "思考", detail: "先看日志", at: 1500 },
      {
        runId: 41,
        seq: 2,
        kind: "tool",
        title: "调用 shell",
        detail: "ls",
        toolCallId: "t1",
        toolName: "shell",
        input: '{"command":"ls"}',
        at: 2000,
      },
      {
        runId: 41,
        seq: 3,
        kind: "tool",
        title: "shell 完成",
        detail: "ok",
        toolCallId: "t1",
        ok: true,
        at: 2500,
      },
      { runId: 41, seq: 4, kind: "reasoning", title: "思考", detail: "再确认", at: 4000 },
      {
        runId: 41,
        seq: 5,
        kind: "tool",
        title: "调用 grep",
        detail: "阶段二",
        toolCallId: "t2",
        toolName: "grep",
        input: '{"pattern":"x"}',
        at: 4500,
      },
    ];
  }

  const runMessages: Message[] = [
    message({ id: 10, seq: 1, senderType: "user", content: "开始", createdAt: 1000 }),
    message({ id: 13, seq: 3, runId: 41, kind: "progress", content: "阶段总结", createdAt: 3000 }),
    message({ id: 15, seq: 5, runId: 41, content: "最终回复", createdAt: 5000 }),
    message({ id: 16, seq: 6, senderType: "user", content: "追问", createdAt: 7000 }),
  ];

  function activityGroups(): HTMLElement[] {
    return [...document.querySelectorAll(".message-list > .activity-group")] as HTMLElement[];
  }

  it("步骤组按发生时间与消息交错分段，不集中锚定到首个回复之前", () => {
    renderTimeline(
      {
        activitiesByRun: { 41: runActivities() },
        runDurations: { 41: 61_000 },
      },
      runMessages,
    );

    expect(screen.queryByText(/已工作/)).toBeNull();
    expect(screen.queryByText(/执行工具/)).toBeNull();

    const groups = activityGroups();
    expect(groups).toHaveLength(2);
    // 段 1（1500-2500）位于触发消息之后、阶段总结之前。
    expect(groups[0]!.previousElementSibling?.id).toBe("message-10");
    expect(groups[0]!.nextElementSibling?.id).toBe("message-13");
    // 段 2（4000-4500）位于阶段总结之后、最终回复之前。
    expect(groups[1]!.previousElementSibling?.id).toBe("message-13");
    expect(groups[1]!.nextElementSibling?.id).toBe("message-15");
    const heads = groups.map(
      (group) =>
        group.querySelector(
          "button.activity-group-head",
        ) as HTMLButtonElement,
    );
    expect(heads[0]?.getAttribute("aria-expanded")).toBe("false");
    expect(heads[1]?.getAttribute("aria-expanded")).toBe("false");
    expect(
      groups[0]!.querySelector(".activity-group-statistics")?.textContent,
    ).toBe("已执行 1 命令");
    expect(
      groups[1]!.querySelector(".activity-group-statistics")?.textContent,
    ).toBe("已查阅 1 项");

    fireEvent.click(heads[0]!);
    expect(
      groups[0]!.querySelector(".activity-group-rail .activity-reasoning-head")
        ?.textContent,
    ).toContain("思考");
    const toolHead = groups[0]!.querySelector(
      ".activity-group-rail .activity-tool-head",
    );
    expect(toolHead?.textContent).toContain("已执行");
    expect(toolHead?.textContent).toContain("ls");
  });

  it("runIdByMessageId 回填运行时按可见消息时间分段", () => {
    renderTimeline(
      {
        activitiesByRun: {
          41: [
            { runId: 41, seq: 1, kind: "reasoning", title: "思考", detail: "前半", at: 1500 },
            { runId: 41, seq: 2, kind: "reasoning", title: "思考", detail: "后半", at: 4000 },
          ],
        },
        runIdByMessageId: { 13: 41 },
      },
      [
        message({ id: 10, seq: 1, senderType: "user", content: "开始", createdAt: 1000 }),
        message({ id: 13, seq: 3, content: "回复", createdAt: 3000 }),
      ],
    );

    const groups = activityGroups();
    expect(groups).toHaveLength(2);
    expect(groups[0]!.previousElementSibling?.id).toBe("message-10");
    expect(groups[0]!.nextElementSibling?.id).toBe("message-13");
    expect(groups[1]!.previousElementSibling?.id).toBe("message-13");
  });

  it("运行中只有最后一个活动段显示活动摘要，已完成段仍显示统计", () => {
    renderTimeline(
      {
        activitiesByRun: { 41: runActivities() },
        activeRuns: { 41: { runId: 41, agentId: 2 } },
      },
      runMessages,
    );

    expect(screen.queryByText("运行中")).toBeNull();
    const groups = activityGroups();
    expect(groups).toHaveLength(2);
    expect(
      groups[0]!.querySelector(".activity-group-statistics")?.textContent,
    ).toBe("已执行 1 命令");
    expect(groups[0]!.querySelector(".activity-group-preview")).toBeNull();
    const runningPreview = groups[1]!.querySelector(".activity-group-preview");
    expect(runningPreview?.textContent).toContain("正在查看");
    expect(runningPreview?.textContent).toContain("x");
    expect(
      runningPreview?.querySelector(".activity-shimmer"),
    ).not.toBeNull();
    expect(groups[1]!.querySelector(".activity-group-statistics")).toBeNull();
  });

  it("活动早于首条可见消息时渲染在列表最前", () => {
    renderTimeline(
      {
        activitiesByRun: {
          41: [
            { runId: 41, seq: 1, kind: "reasoning", title: "思考", detail: "最早", at: 500 },
          ],
        },
      },
      [
        message({ id: 13, seq: 3, runId: 41, kind: "progress", content: "阶段总结", createdAt: 3000 }),
        message({ id: 16, seq: 6, senderType: "user", content: "追问", createdAt: 7000 }),
      ],
    );

    const groups = activityGroups();
    expect(groups).toHaveLength(1);
    expect(groups[0]!.previousElementSibling).toBeNull();
    expect(groups[0]!.nextElementSibling?.id).toBe("message-13");
  });

  it("没有可见回复时活动仍按时间锚定在阶段消息之后", () => {
    const progress = message({
      id: 13,
      seq: 3,
      runId: 41,
      kind: "progress",
      content: "阶段总结",
      createdAt: 3000,
    });
    const nextUser = message({
      id: 16,
      seq: 5,
      senderType: "user",
      senderAgentId: null,
      content: "追问",
      createdAt: 7000,
    });

    renderTimeline(
      {
        activitiesByRun: {
          41: [
            { runId: 41, seq: 1, kind: "reasoning", title: "思考", detail: "追加", at: 4000 },
          ],
        },
      },
      [progress, nextUser],
    );

    const groups = activityGroups();
    expect(groups).toHaveLength(1);
    expect(groups[0]!.previousElementSibling?.id).toBe("message-13");
    expect(groups[0]!.nextElementSibling?.id).toBe("message-16");
  });

  it("筛选为空时不渲染活动组", () => {
    renderTimeline(
      {
        activitiesByRun: { 41: runActivities() },
        groupedMessages: [],
      },
      runMessages,
    );

    expect(screen.queryByRole("region", { name: "运行活动" })).toBeNull();
    expect(screen.getByText("当前筛选没有消息。")).toBeTruthy();
  });

  it("部分筛选隐藏运行消息时活动按可见消息时间定位", () => {
    const userA = message({ id: 10, seq: 1, senderType: "user", content: "开始", createdAt: 1000 });
    const runReply = message({ id: 13, seq: 3, runId: 41, content: "回复", createdAt: 3000 });
    const userB = message({ id: 16, seq: 5, senderType: "user", content: "追问", createdAt: 5000 });
    renderTimeline(
      {
        activitiesByRun: {
          41: [
            { runId: 41, seq: 1, kind: "reasoning", title: "思考", detail: "筛选", at: 2000 },
          ],
        },
        // 运行消息被筛掉，但其他可见消息仍在；活动按可见消息时间轴定位。
        groupedMessages: groupMessages([userA, userB]),
      },
      [userA, runReply, userB],
    );

    const groups = activityGroups();
    expect(groups).toHaveLength(1);
    expect(groups[0]!.previousElementSibling?.id).toBe("message-10");
    expect(groups[0]!.nextElementSibling?.id).toBe("message-16");
    expect(screen.getByText("开始")).toBeTruthy();
    expect(screen.getByText("追问")).toBeTruthy();
  });
});
