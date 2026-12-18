// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type {
  CollaborationAssignment,
  CollaborationBatch,
} from "@moon/shared";
import { CollaborationStepCards } from "./CollaborationStepCards";

afterEach(cleanup);

function assignment(
  overrides: Partial<CollaborationAssignment> = {},
): CollaborationAssignment {
  return {
    id: 1,
    batchId: 1,
    round: 1,
    agentId: 2,
    instruction: "完成工作",
    status: "queued",
    runId: null,
    messageId: null,
    error: null,
    startedAt: null,
    attempt: 1,
    feedback: null,
    createdAt: 1,
    finishedAt: null,
    ...overrides,
  };
}

function batch(
  overrides: Partial<CollaborationBatch> = {},
): CollaborationBatch {
  return {
    id: 1,
    roomId: 1,
    moderatorAgentId: 9,
    userMessageId: 1,
    status: "running",
    currentRound: 1,
    maxRounds: 3,
    stopReason: null,
    stopRequested: false,
    awaitingStep: true,
    pendingAssignmentId: null,
    summary: null,
    reviewRunId: null,
    assignments: [],
    createdAt: 1,
    updatedAt: 1,
    ...overrides,
  };
}

function renderCards(
  batchValue: CollaborationBatch,
  overrides: Partial<Parameters<typeof CollaborationStepCards>[0]> = {},
) {
  const onContinue = vi.fn();
  const onSkip = vi.fn();
  const onRework = vi.fn();
  render(
    <CollaborationStepCards
      batch={batchValue}
      agentNameById={new Map([
        [2, "执行甲"],
        [3, "执行乙"],
      ])}
      now={10_000}
      actionBusy={false}
      onContinue={onContinue}
      onSkip={onSkip}
      onRework={onRework}
      {...overrides}
    />,
  );
  return { onContinue, onSkip, onRework };
}

describe("CollaborationStepCards", () => {
  it("显示 k/n、归属、状态与不计等待的用时", () => {
    renderCards(
      batch({
        pendingAssignmentId: 2,
        assignments: [
          assignment({
            id: 1,
            status: "succeeded",
            startedAt: 1_000,
            finishedAt: 3_000,
          }),
          assignment({ id: 2, agentId: 3, status: "queued" }),
        ],
      }),
    );

    expect(screen.getByText("第 1/2 步")).toBeTruthy();
    expect(screen.getByText("第 2/2 步")).toBeTruthy();
    expect(screen.getByText("执行甲")).toBeTruthy();
    expect(screen.getByText("执行乙")).toBeTruthy();
    expect(screen.getByText("用时 00:02")).toBeTruthy();
    expect(screen.getByText("等待继续（不计时）")).toBeTruthy();
    expect(screen.getByRole("button", { name: "继续第 2 步" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "跳过第 2 步" })).toBeTruthy();
  });

  it("等待复核时只提供复核入口", () => {
    const { onContinue, onSkip } = renderCards(
      batch({
        pendingAssignmentId: null,
        assignments: [
          assignment({
            id: 1,
            status: "succeeded",
            startedAt: 1_000,
            finishedAt: 2_000,
          }),
        ],
      }),
    );
    expect(screen.getByText("本轮已结束，等待启动复核")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "开始轮次复核" }));
    expect(onContinue).toHaveBeenCalledTimes(1);
    expect(onSkip).not.toHaveBeenCalled();
    expect(
      screen.queryByRole("button", { name: "跳过第 1 步" }),
    ).toBeNull();
  });

  it("指针丢失但仍有排队成员时不误导用户启动复核", () => {
    renderCards(batch({ pendingAssignmentId: null, assignments: [assignment({ status: "queued" })] }));
    expect(screen.queryByRole("button", { name: "开始轮次复核" })).toBeNull();
  });

  it("运行中不显示继续、跳过与返工", () => {
    renderCards(
      batch({
        awaitingStep: false,
        assignments: [
          assignment({ id: 1, status: "running", startedAt: 1_000 }),
          assignment({ id: 2, status: "queued" }),
        ],
      }),
    );
    expect(
      screen.queryByRole("button", { name: /继续第/ }),
    ).toBeNull();
    expect(screen.queryByRole("button", { name: /跳过第/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "返工上一步" })).toBeNull();
  });

  it("运行中但尚未开始的步骤不伪造计时", () => {
    renderCards(
      batch({
        awaitingStep: false,
        assignments: [
          assignment({ id: 1, status: "running", startedAt: null }),
        ],
      }),
    );
    expect(screen.getByText("进行中（完成后显示用时）")).toBeTruthy();
    expect(screen.queryByText(/用时 \d{2}:\d{2}/)).toBeNull();
  });

  it("返工输入为空时提交 undefined，并展示返工次数与要求", () => {
    const { onRework } = renderCards(
      batch({
        assignments: [
          assignment({
            id: 1,
            status: "succeeded",
            startedAt: 1_000,
            finishedAt: 2_000,
            attempt: 2,
            feedback: "补充测试",
          }),
        ],
      }),
    );
    expect(screen.getByText("已返工 1 次")).toBeTruthy();
    expect(screen.getByText("返工要求：补充测试")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "返工上一步" }));
    const input = screen.getByLabelText("返工要求（可选）") as HTMLTextAreaElement;
    expect(input.maxLength).toBe(500);
    fireEvent.click(screen.getByRole("button", { name: "确认返工" }));
    expect(onRework).toHaveBeenCalledWith(undefined);

    fireEvent.click(screen.getByRole("button", { name: "返工上一步" }));
    fireEvent.change(screen.getByLabelText("返工要求（可选）"), {
      target: { value: "  修正边界  " },
    });
    fireEvent.click(screen.getByRole("button", { name: "确认返工" }));
    expect(onRework).toHaveBeenLastCalledWith("修正边界");
  });

  it("取消返工不提交", () => {
    const { onRework } = renderCards(
      batch({
        assignments: [
          assignment({
            id: 1,
            status: "succeeded",
            startedAt: 1_000,
            finishedAt: 2_000,
          }),
        ],
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: "返工上一步" }));
    fireEvent.change(screen.getByLabelText("返工要求（可选）"), {
      target: { value: "不应提交" },
    });
    fireEvent.click(screen.getByRole("button", { name: "取消" }));
    expect(onRework).not.toHaveBeenCalled();
    expect(screen.queryByLabelText("返工要求（可选）")).toBeNull();
  });

  it("操作中禁用继续、跳过与返工", () => {
    renderCards(
      batch({
        pendingAssignmentId: 2,
        assignments: [
          assignment({
            id: 1,
            status: "succeeded",
            startedAt: 1_000,
            finishedAt: 2_000,
          }),
          assignment({ id: 2, status: "queued" }),
        ],
      }),
      { actionBusy: true },
    );
    expect(
      (screen.getByRole("button", { name: "继续第 2 步" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(
      (screen.getByRole("button", { name: "跳过第 2 步" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(
      (screen.getByRole("button", { name: "返工上一步" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
  });
});
