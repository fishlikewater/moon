import { describe, expect, it } from "vitest";
import type { Message, QueueJob } from "@moon/shared";
import {
  canCancelQueueJob,
  canEditQueueJob,
  canPromoteQueueJob,
  formatWait,
  queueHeadline,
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
    position: 1,
    enqueuedAt: 1_000,
    startedAt: overrides.state === "running" ? 2_000 : null,
    messageId: null,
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

  it("映射运行中与排队文案", () => {
    expect(queueStateLabel("running")).toBe("运行中");
    expect(queueStateLabel("queued")).toBe("排队中");
  });

  it("队列标题区分空闲、任务数与暂停状态", () => {
    const pausedJob = job({ id: 1, kind: "chat", state: "queued" });

    expect(queueHeadline([], false)).toBe("空闲");
    expect(queueHeadline([pausedJob], false)).toBe("1 个");
    expect(queueHeadline([], true)).toBe("已暂停");
    expect(queueHeadline([pausedJob], true)).toBe("1 个 · 已暂停");
  });

  it("运行中置顶，排队按 position 排序且不改入参", () => {
    const input = [
      job({ id: 3, kind: "chat", state: "queued", position: 2 }),
      job({ id: 1, kind: "chat", state: "running", position: 0 }),
      job({ id: 2, kind: "chat", state: "queued", position: 1 }),
    ];

    const sorted = sortQueueJobs(input);

    expect(sorted.map((item) => item.id)).toEqual([1, 2, 3]);
    expect(input.map((item) => item.id)).toEqual([3, 1, 2]);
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

  it("只有排队中的聊天与主持人可取消", () => {
    const queuedChat = job({ id: 1, kind: "chat", state: "queued" });
    const queuedModerator = job({ id: 2, kind: "moderator", state: "queued" });
    const queuedDiscussion = job({ id: 3, kind: "discussion", state: "queued" });
    const queuedTask = job({ id: 4, kind: "task", state: "queued" });
    const runningChat = job({ id: 5, kind: "chat", state: "running" });

    expect(canCancelQueueJob(queuedChat)).toBe(true);
    expect(canCancelQueueJob(queuedModerator)).toBe(true);
    expect(canCancelQueueJob(queuedDiscussion)).toBe(false);
    expect(canCancelQueueJob(queuedTask)).toBe(false);
    expect(canCancelQueueJob(runningChat)).toBe(false);
  });

  it("只有排队中的纯文本用户消息可编辑", () => {
    const chat = job({ id: 1, kind: "chat", state: "queued", messageId: 10 });
    const moderator = job({
      id: 2,
      kind: "moderator",
      state: "queued",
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
      canEditQueueJob(job({ id: 3, kind: "chat", state: "queued" }), message({ id: 10 })),
    ).toBe(false);
    expect(
      canEditQueueJob(
        job({ id: 4, kind: "discussion", state: "queued", messageId: 10 }),
        message({ id: 10 }),
      ),
    ).toBe(false);
    expect(
      canEditQueueJob(
        job({ id: 5, kind: "chat", state: "running", messageId: 10 }),
        message({ id: 10 }),
      ),
    ).toBe(false);
  });

  it("队首与不可取消任务不能插队", () => {
    const first = job({ id: 1, kind: "chat", state: "queued", position: 1 });
    const second = job({ id: 2, kind: "chat", state: "queued", position: 2 });
    const third = job({ id: 3, kind: "moderator", state: "queued", position: 3 });
    const discussion = job({
      id: 4,
      kind: "discussion",
      state: "queued",
      position: 4,
    });

    expect(canPromoteQueueJob(first, [first, second, third])).toBe(false);
    expect(canPromoteQueueJob(second, [first, second, third])).toBe(true);
    expect(canPromoteQueueJob(third, [first, second, third])).toBe(true);
    expect(canPromoteQueueJob(discussion, [first, discussion])).toBe(false);
  });

  it("队列摘要按关联消息生成并截断", () => {
    const chat = job({ id: 1, kind: "chat", state: "queued", messageId: 10 });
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
      queueJobExcerpt(job({ id: 2, kind: "chat", state: "queued" }), [
        message({ id: 10 }),
      ]),
    ).toBe(null);
  });
});
