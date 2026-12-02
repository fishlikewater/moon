import type { Message, QueueJob, QueueJobKind } from "@moon/shared";

const KIND_LABELS: Record<QueueJobKind, string> = {
  chat: "聊天",
  moderator: "主持人",
  discussion: "讨论",
  collaboration: "委派",
  task: "任务",
};

const STATE_LABELS: Record<QueueJob["state"], string> = {
  waiting: "排队中",
  running: "运行中",
  done: "已完成",
  failed: "失败",
  skipped: "已跳过",
  cancelled: "已取消",
};

export function queueKindLabel(kind: QueueJobKind): string {
  return KIND_LABELS[kind];
}

export function queueStateLabel(state: QueueJob["state"]): string {
  return STATE_LABELS[state];
}

/** 队列标题后缀；读取中由调用方处理。 */
export function queueHeadline(jobs: QueueJob[], paused: boolean): string {
  if (paused && jobs.length === 0) {
    return "已暂停";
  }
  if (paused) {
    return `${jobs.length} 个 · 已暂停`;
  }
  return jobs.length === 0 ? "空闲" : `${jobs.length} 个`;
}

/** 运行中优先，等待按 position 升序，终态按结束时间升序；不改动入参数组。 */
export function sortQueueJobs(jobs: QueueJob[]): QueueJob[] {
  const rank = (state: QueueJob["state"]): number =>
    state === "running" ? 0 : state === "waiting" ? 1 : 2;
  return [...jobs].sort((left, right) => {
    const delta = rank(left.state) - rank(right.state);
    if (delta !== 0) {
      return delta;
    }
    if (left.state === "waiting") {
      return left.position - right.position;
    }
    if (left.state === "running") {
      return 0;
    }
    return (left.finishedAt ?? 0) - (right.finishedAt ?? 0);
  });
}

/** 等待/运行时长：不足 1 分钟显示 Ns，之后 Nm 或 NmSs；负数按 0。 */
export function formatWait(milliseconds: number): string {
  const seconds = Math.max(0, Math.floor(milliseconds / 1000));
  if (seconds < 60) {
    return `${seconds}s`;
  }
  const minutes = Math.floor(seconds / 60);
  const rest = seconds % 60;
  return rest === 0 ? `${minutes}m` : `${minutes}m${rest}s`;
}

/** 终态任务的实际耗时：从启动到结束；无启动时间时从入队算起。 */
export function queueJobElapsed(job: QueueJob): number {
  const start = job.startedAt ?? job.enqueuedAt;
  return (job.finishedAt ?? start) - start;
}

/** 只有排队中的普通聊天与主持人任务提供队列取消。 */
export function canCancelQueueJob(job: QueueJob): boolean {
  return (
    job.state === "waiting" &&
    (job.kind === "chat" || job.kind === "moderator")
  );
}

/** 排队中的纯文本用户消息可编辑；附件/回复引用与运行中任务不可编辑。 */
export function canEditQueueJob(
  job: QueueJob,
  message: Message | undefined,
): boolean {
  return (
    canCancelQueueJob(job) &&
    job.messageId !== null &&
    message !== undefined &&
    message.senderType === "user" &&
    message.status === "final" &&
    (message.attachments?.length ?? 0) === 0 &&
    (message.replyToMessageId ?? null) === null
  );
}

/** 排队中的聊天/主持人任务可插队；队首任务不需要插队。 */
export function canPromoteQueueJob(job: QueueJob, jobs: QueueJob[]): boolean {
  if (!canCancelQueueJob(job)) {
    return false;
  }
  const firstWaiting = sortQueueJobs(jobs).find(
    (item) => item.state === "waiting",
  );
  return firstWaiting !== undefined && firstWaiting.id !== job.id;
}

/** 队列项的消息摘要：单行、截断 40 字；无关联消息或正文为空时返回 null。 */
export function queueJobExcerpt(
  job: QueueJob,
  messages: Message[],
): string | null {
  if (job.messageId === null) {
    return null;
  }
  const message = messages.find((item) => item.id === job.messageId);
  if (message === undefined) {
    return null;
  }
  const text = message.content.replace(/\s+/g, " ").trim();
  if (text === "") {
    return null;
  }
  return text.length > 40 ? `${text.slice(0, 40)}…` : text;
}
