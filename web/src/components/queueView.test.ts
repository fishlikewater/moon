import { describe, expect, it } from "vitest";
import type { Message, QueueJob } from "@moon/shared";
import {
  activeQueueJobs,
  canCancelQueueJob,
  canEditQueueJob,
  canMoveQueueJob,
  canPromoteQueueJob,
  formatWait,
  queueBatchLabel,
  queueHeadline,
  queueJobElapsed,
  queueJobError,
  queueJobExcerpt,
  queueKindLabel,
  queueStateLabel,
  sortQueueJobs,
} from "./queueView";

function job(
  overrides: Partial<QueueJob> & Pick<QueueJob, "id" | "kind" | "state">,
): QueueJob {
  const base = {
    roomId: 1,
    agentId: 2,
    label: `任务${overrides.id}`,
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

function message(overrides: Partial<Message> & Pick<Message, "id">): Message {
  const base = {
    roomId: 1,
    seq: overrides.id,
    senderType: "user" as const,
    senderAgentId: null,
    status: "final" as const,
    kind: "reply" as const,
    runId: null,
    content: `消息${overrides.id}`,
    taskId: null,
    createdAt: 1_000,
  };
  return { ...base, ...overrides };
}

describe("queueView", () => {
  it("映射全部任务类型文案", () => {
    expect(queueKindLabel("chat")).toBe("聊天");
    expect(queueKindLabel("moderator")).toBe("主持人");
    expect(queueKindLabel("discussion")).toBe("讨论");
    expect(queueKindLabel("collaboration")).toBe("委派");
    expect(queueKindLabel("task")).toBe("任务");
  });

  it("映射六种队列状态文案", () => {
    expect(queueStateLabel("waiting")).toBe("排队中");
    expect(queueStateLabel("running")).toBe("运行中");
    expect(queueStateLabel("done")).toBe("已完成");
    expect(queueStateLabel("failed")).toBe("失败");
    expect(queueStateLabel("skipped")).toBe("已跳过");
    expect(queueStateLabel("cancelled")).toBe("已取消");
  });

  it("队列标题只统计活动任务并区分空闲、收尾与暂停", () => {
    const waitingJob = job({ id: 1, kind: "chat", state: "waiting" });
    const doneJob = job({ id: 2, kind: "chat", state: "done", finishedAt: 9_000 });

    expect(queueHeadline([], false, false)).toBe("空闲");
    expect(queueHeadline([doneJob], false, false)).toBe("空闲");
    expect(queueHeadline([], false, true)).toBe("正在收尾…");
    expect(queueHeadline([doneJob], false, true)).toBe("正在收尾…");
    expect(queueHeadline([waitingJob], false, true)).toBe("1 个");
    expect(queueHeadline([waitingJob, doneJob], false, true)).toBe("1 个");
    expect(queueHeadline([], true, false)).toBe("已暂停");
    expect(queueHeadline([waitingJob], true, true)).toBe("1 个 · 已暂停");
    expect(activeQueueJobs([waitingJob, doneJob]).map((item) => item.id)).toEqual([
      1,
    ]);
    expect(activeQueueJobs([doneJob])).toEqual([]);
  });

  it("批次定位只在同时具备索引与总数时显示", () => {
    expect(
      queueBatchLabel(
        job({
          id: 1,
          kind: "chat",
          state: "waiting",
          batchId: 7,
          batchIndex: 2,
          batchTotal: 3,
        }),
      ),
    ).toBe("2/3");
    expect(queueBatchLabel(job({ id: 2, kind: "chat", state: "waiting" }))).toBe(
      null,
    );
    expect(
      queueBatchLabel(
        job({ id: 3, kind: "chat", state: "waiting", batchIndex: 2 }),
      ),
    ).toBe(null);
  });

  it("失败摘要单行截断，空原因返回 null", () => {
    expect(
      queueJobError(
        job({ id: 1, kind: "chat", state: "failed", error: " 第一行\n第二行 " }),
      ),
    ).toBe("第一行 第二行");
    const longError = "错".repeat(61);
    expect(
      queueJobError(
        job({ id: 2, kind: "chat", state: "failed", error: longError }),
      ),
    ).toBe(`${"错".repeat(60)}…`);
    expect(
      queueJobError(job({ id: 3, kind: "chat", state: "failed", error: "  " })),
    ).toBe(null);
    expect(queueJobError(job({ id: 4, kind: "chat", state: "failed" }))).toBe(
      null,
    );
  });

  it("等待任务可上移/下移，端点与不可取消任务不可移动", () => {
    const first = job({ id: 1, kind: "chat", state: "waiting", position: 1 });
    const second = job({ id: 2, kind: "chat", state: "waiting", position: 2 });
    const third = job({ id: 3, kind: "moderator", state: "waiting", position: 3 });
    const discussion = job({
      id: 4,
      kind: "discussion",
      state: "waiting",
      position: 4,
    });
    const all = [first, second, third, discussion];

    expect(canMoveQueueJob(first, all, "up")).toBe(false);
    expect(canMoveQueueJob(first, all, "down")).toBe(true);
    expect(canMoveQueueJob(second, all, "up")).toBe(true);
    expect(canMoveQueueJob(second, all, "down")).toBe(true);
    // 相邻等待任务不要求可取消，后端只交换 ticket 顺序。
    expect(canMoveQueueJob(third, all, "down")).toBe(true);
    expect(canMoveQueueJob(discussion, all, "up")).toBe(false);
    expect(canMoveQueueJob(first, [first], "down")).toBe(false);
  });

  it("运行中置顶，等待按 position，终态按结束时间排在最后", () => {
    const input = [
      job({ id: 5, kind: "chat", state: "done", finishedAt: 9_000 }),
      job({ id: 3, kind: "chat", state: "waiting", position: 2 }),
      job({ id: 1, kind: "chat", state: "running", position: 0 }),
      job({ id: 6, kind: "chat", state: "failed", finishedAt: 8_000 }),
      job({ id: 2, kind: "chat", state: "waiting", position: 1 }),
      job({ id: 4, kind: "chat", state: "cancelled", finishedAt: 5_000 }),
    ];

    const sorted = sortQueueJobs(input);

    expect(sorted.map((item) => item.id)).toEqual([1, 2, 3, 4, 6, 5]);
    expect(input.map((item) => item.id)).toEqual([5, 3, 1, 6, 2, 4]);
    expect(sortQueueJobs([])).toEqual([]);
  });

  it("等待时长按秒与分钟格式化", () => {
    expect(formatWait(0)).toBe("0s");
    expect(formatWait(999)).toBe("0s");
    expect(formatWait(59_999)).toBe("59s");
    expect(formatWait(60_000)).toBe("1m");
    expect(formatWait(65_000)).toBe("1m5s");
    expect(formatWait(-5_000)).toBe("0s");
  });

  it("终态耗时从启动算到结束，无启动时间时从入队算起", () => {
    expect(
      queueJobElapsed(
        job({
          id: 1,
          kind: "chat",
          state: "done",
          startedAt: 2_000,
          finishedAt: 9_000,
        }),
      ),
    ).toBe(7_000);
    expect(
      queueJobElapsed(
        job({ id: 2, kind: "chat", state: "cancelled", finishedAt: 4_500 }),
      ),
    ).toBe(3_500);
  });

  it("只有等待中的聊天与主持人可取消", () => {
    const waitingChat = job({ id: 1, kind: "chat", state: "waiting" });
    const waitingModerator = job({ id: 2, kind: "moderator", state: "waiting" });
    const waitingDiscussion = job({ id: 3, kind: "discussion", state: "waiting" });
    const waitingTask = job({ id: 4, kind: "task", state: "waiting" });
    const runningChat = job({ id: 5, kind: "chat", state: "running" });
    const doneChat = job({ id: 6, kind: "chat", state: "done" });

    expect(canCancelQueueJob(waitingChat)).toBe(true);
    expect(canCancelQueueJob(waitingModerator)).toBe(true);
    expect(canCancelQueueJob(waitingDiscussion)).toBe(false);
    expect(canCancelQueueJob(waitingTask)).toBe(false);
    expect(canCancelQueueJob(runningChat)).toBe(false);
    expect(canCancelQueueJob(doneChat)).toBe(false);
  });

  it("只有等待中的纯文本用户消息可编辑", () => {
    const chat = job({ id: 1, kind: "chat", state: "waiting", messageId: 10 });
    const moderator = job({
      id: 2,
      kind: "moderator",
      state: "waiting",
      messageId: 11,
    });

    expect(canEditQueueJob(chat, message({ id: 10 }))).toBe(true);
    expect(canEditQueueJob(moderator, message({ id: 11 }))).toBe(true);
    expect(canEditQueueJob(chat, message({ id: 10, senderType: "agent" }))).toBe(
      false,
    );
    expect(canEditQueueJob(chat, message({ id: 10, status: "streaming" }))).toBe(
      false,
    );
    expect(
      canEditQueueJob(
        chat,
        message({
          id: 10,
          attachments: [
            { id: 1, name: "a.txt", mimeType: "text/plain", size: 1, createdAt: 1 },
          ],
        }),
      ),
    ).toBe(false);
    expect(
      canEditQueueJob(chat, message({ id: 10, replyToMessageId: 3 })),
    ).toBe(false);
    expect(canEditQueueJob(chat, undefined)).toBe(false);
    expect(
      canEditQueueJob(job({ id: 3, kind: "chat", state: "waiting" }), message({ id: 10 })),
    ).toBe(false);
    expect(
      canEditQueueJob(
        job({ id: 4, kind: "discussion", state: "waiting", messageId: 10 }),
        message({ id: 10 }),
      ),
    ).toBe(false);
    expect(
      canEditQueueJob(
        job({ id: 5, kind: "chat", state: "running", messageId: 10 }),
        message({ id: 10 }),
      ),
    ).toBe(false);
    expect(
      canEditQueueJob(
        job({ id: 6, kind: "chat", state: "failed", messageId: 10 }),
        message({ id: 10 }),
      ),
    ).toBe(false);
  });

  it("队首与不可取消任务不能插队", () => {
    const first = job({ id: 1, kind: "chat", state: "waiting", position: 1 });
    const second = job({ id: 2, kind: "chat", state: "waiting", position: 2 });
    const third = job({ id: 3, kind: "moderator", state: "waiting", position: 3 });
    const discussion = job({
      id: 4,
      kind: "discussion",
      state: "waiting",
      position: 4,
    });

    expect(canPromoteQueueJob(first, [first, second, third])).toBe(false);
    expect(canPromoteQueueJob(second, [first, second, third])).toBe(true);
    expect(canPromoteQueueJob(third, [first, second, third])).toBe(true);
    expect(canPromoteQueueJob(discussion, [first, discussion])).toBe(false);
  });

  it("队列摘要按关联消息生成并截断", () => {
    const chat = job({ id: 1, kind: "chat", state: "waiting", messageId: 10 });
    const longText = "一二三四五六七八九十一二三四五六七八九十一二三四五六七八九十一二三四五六七八九十一二三四五六七八九十";

    expect(
      queueJobExcerpt(chat, [message({ id: 10, content: "  第一行\n第二行  " })]),
    ).toBe("第一行 第二行");
    expect(queueJobExcerpt(chat, [message({ id: 10, content: longText })])).toBe(
      `${longText.slice(0, 40)}…`,
    );
    expect(queueJobExcerpt(chat, [message({ id: 10, content: "   " })])).toBe(null);
    expect(queueJobExcerpt(chat, [])).toBe(null);
    expect(
      queueJobExcerpt(job({ id: 2, kind: "chat", state: "waiting" }), [
        message({ id: 10 }),
      ]),
    ).toBe(null);
  });
});
