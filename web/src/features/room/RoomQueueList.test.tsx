// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { QueueJob, QueueSnapshot } from "@moon/shared";
import { RoomQueueList, type RoomQueueListProps } from "./RoomQueueList";

function job(overrides: Partial<QueueJob> & Pick<QueueJob, "id" | "state">): QueueJob {
  return {
    roomId: 1,
    agentId: 2,
    label: `任务${overrides.id}`,
    kind: "chat",
    position: overrides.state === "waiting" ? 1 : 0,
    enqueuedAt: 1_000,
    startedAt: null,
    finishedAt: null,
    error: null,
    messageId: null,
    batchId: null,
    batchIndex: null,
    batchTotal: null,
    ...overrides,
  };
}

function renderList(overrides: Partial<RoomQueueListProps> = {}) {
  const props: RoomQueueListProps = {
    queue: { roomId: 1, paused: false, busy: false, jobs: [] },
    messages: [],
    now: 10_000,
    cancellingJobId: null,
    promotingJobId: null,
    movingJobId: null,
    editingJobId: null,
    editingBusy: false,
    onCancel: vi.fn(),
    onPromote: vi.fn(),
    onMove: vi.fn(),
    onEdit: vi.fn(),
    ...overrides,
  };
  render(<RoomQueueList {...props} />);
  return props;
}

afterEach(() => {
  cleanup();
});

describe("RoomQueueList", () => {
  it("显示批次定位，并在等待任务上透传上移/下移方向", () => {
    const props = renderList({
      queue: {
        roomId: 1,
        paused: false,
        busy: true,
        jobs: [
          job({
            id: 1,
            state: "waiting",
            position: 1,
            batchId: 7,
            batchIndex: 2,
            batchTotal: 3,
          }),
          job({ id: 2, state: "waiting", position: 2 }),
        ],
      },
    });

    expect(screen.getByText("2/3")).toBeTruthy();
    const items = screen.getAllByRole("listitem");
    expect(items).toHaveLength(2);

    const firstUp = items[0].querySelector<HTMLButtonElement>(".queue-move-up");
    const firstDown =
      items[0].querySelector<HTMLButtonElement>(".queue-move-down");
    expect(firstUp?.disabled).toBe(true);
    expect(firstDown?.disabled).toBe(false);
    fireEvent.click(firstDown as HTMLButtonElement);
    expect(props.onMove).toHaveBeenCalledWith(1, "down");

    const secondUp = items[1].querySelector<HTMLButtonElement>(".queue-move-up");
    const secondDown =
      items[1].querySelector<HTMLButtonElement>(".queue-move-down");
    expect(secondUp?.disabled).toBe(false);
    expect(secondDown?.disabled).toBe(true);
    fireEvent.click(secondUp as HTMLButtonElement);
    expect(props.onMove).toHaveBeenCalledWith(2, "up");
  });

  it("移动请求在途时禁用全部上移/下移", () => {
    renderList({
      movingJobId: 1,
      queue: {
        roomId: 1,
        paused: false,
        busy: true,
        jobs: [
          job({ id: 1, state: "waiting", position: 1 }),
          job({ id: 2, state: "waiting", position: 2 }),
        ],
      },
    });

    const items = screen.getAllByRole("listitem");
    expect(
      items[0].querySelector<HTMLButtonElement>(".queue-move-down")?.disabled,
    ).toBe(true);
    expect(
      items[1].querySelector<HTMLButtonElement>(".queue-move-up")?.disabled,
    ).toBe(true);
  });

  it("非 failed 终态即使带 error 也不显示错误行", () => {
    renderList({
      queue: {
        roomId: 1,
        paused: false,
        busy: false,
        jobs: [
          job({
            id: 4,
            state: "cancelled",
            finishedAt: 2_000,
            error: "运行已停止",
          }),
        ],
      },
    });

    expect(screen.queryByText("运行已停止")).toBeNull();
  });

  it("失败卡显示错误摘要与全文 title，不再提供排队操作", () => {
    const longError = "上游返回 500：".concat("错".repeat(60));
    renderList({
      queue: {
        roomId: 1,
        paused: false,
        busy: false,
        jobs: [
          job({
            id: 3,
            state: "failed",
            finishedAt: 2_000,
            error: longError,
          }),
        ],
      },
    });

    const error = screen.getByText(`${longError.slice(0, 60)}…`);
    expect(error.getAttribute("title")).toBe(longError);
    expect(screen.queryByRole("button", { name: "取消" })).toBeNull();
    expect(screen.queryByRole("button", { name: "插队" })).toBeNull();
    expect(screen.queryByRole("button", { name: "编辑" })).toBeNull();
    expect(screen.queryByRole("button", { name: "上移" })).toBeNull();
    expect(screen.queryByRole("button", { name: "下移" })).toBeNull();
  });

  it("空队列按 busy 区分收尾与空闲", () => {
    renderList({
      queue: { roomId: 1, paused: false, busy: true, jobs: [] },
    });
    expect(screen.getByText("正在收尾…")).toBeTruthy();
    cleanup();

    renderList({ queue: { roomId: 1, paused: false, busy: false, jobs: [] } });
    expect(screen.getByText("队列空闲")).toBeTruthy();
  });
});
