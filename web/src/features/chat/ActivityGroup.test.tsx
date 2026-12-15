// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { RunActivity } from "@moon/shared";
import { ActivityGroup } from "./ActivityGroup";

function activity(
  seq: number,
  overrides: Partial<RunActivity> = {},
): RunActivity {
  return {
    runId: 41,
    seq,
    kind: "tool",
    title: `动作 ${seq}`,
    detail: seq % 2 === 0 ? `细节 ${seq}` : null,
    at: seq * 1000,
    ...overrides,
  };
}

function reasoning(seq: number, detail: string): RunActivity {
  return activity(seq, { kind: "reasoning", title: "思考", detail });
}

function toolStart(seq = 1): RunActivity {
  return activity(seq, {
    title: "调用 shell",
    detail: "cargo test",
    toolCallId: "t1",
    toolName: "shell",
    input: '{"command":"cargo test"}',
  });
}

function toolEnd(ok: boolean): RunActivity {
  return activity(2, {
    title: ok ? "shell 完成" : "shell 失败",
    detail: ok ? "全部通过" : "boom",
    toolCallId: "t1",
    ok,
  });
}

function foldOf(container: HTMLElement): HTMLDetailsElement {
  const fold = container.querySelector("details.activity-fold");
  expect(fold).not.toBeNull();
  return fold as HTMLDetailsElement;
}

/** jsdom 不实现 details 点击切换：直接翻转 open 并派发原生 toggle 同步受控状态。 */
function toggleDetails(details: HTMLDetailsElement, open: boolean) {
  details.open = open;
  fireEvent(details, new Event("toggle"));
}

afterEach(() => cleanup());

describe("ActivityGroup", () => {
  it("没有活动时不渲染", () => {
    const { container } = render(
      <ActivityGroup activities={[]} running={false} />,
    );
    expect(container.firstChild).toBeNull();
  });

  it("运行中默认展开：组头显示执行工具次数与全部步骤", () => {
    const { container } = render(
      <ActivityGroup activities={[activity(1), activity(2)]} running />,
    );

    expect(foldOf(container).open).toBe(true);
    expect(screen.getByText("执行工具 2 次")).toBeTruthy();
    expect(screen.getByText("动作 1")).toBeTruthy();
    expect(screen.getByText("细节 2")).toBeTruthy();
  });

  it("非运行中默认收起，组头开关可切换展开与收起", () => {
    const { container } = render(
      <ActivityGroup activities={[activity(1)]} running={false} />,
    );
    const fold = foldOf(container);
    expect(fold.open).toBe(false);
    expect(screen.getByText("执行工具 1 次")).toBeTruthy();

    toggleDetails(fold, true);
    expect(fold.open).toBe(true);
    toggleDetails(fold, false);
    expect(fold.open).toBe(false);
  });

  it("阶段执行完自动收起", () => {
    const { container, rerender } = render(
      <ActivityGroup activities={[toolStart()]} running />,
    );
    expect(foldOf(container).open).toBe(true);

    rerender(
      <ActivityGroup activities={[toolStart(), toolEnd(true)]} running={false} />,
    );
    expect(foldOf(container).open).toBe(false);
  });

  it("工具开始/结束配对为卡片并显示状态点", () => {
    const { container } = render(
      <ActivityGroup activities={[toolStart(), toolEnd(true)]} running />,
    );

    expect(screen.getByText("shell")).toBeTruthy();
    expect(screen.getByText("成功")).toBeTruthy();
    const card = container.querySelector("details.activity-tool");
    expect(card).not.toBeNull();
    expect((card as HTMLDetailsElement).open).toBe(false);
    expect(card?.querySelector(".activity-tool-dot")).not.toBeNull();
    expect(
      container.querySelector(".activity-tool-input")?.textContent,
    ).toContain('"command": "cargo test"');
    expect(container.querySelector(".activity-tool-result")?.textContent).toBe(
      "全部通过",
    );
  });

  it("失败工具自动展开并标红", () => {
    const { container } = render(
      <ActivityGroup
        activities={[toolStart(), toolEnd(false)]}
        running={false}
      />,
    );

    const card = container.querySelector("details.activity-tool");
    expect(card?.className).toContain("is-failed");
    expect((card as HTMLDetailsElement).open).toBe(true);
    expect(screen.getByText("失败")).toBeTruthy();
    expect(container.querySelector(".activity-tool-result")?.textContent).toBe(
      "boom",
    );
  });

  it("运行中到达失败结果时卡片自动展开", () => {
    const { container, rerender } = render(
      <ActivityGroup activities={[toolStart()]} running />,
    );
    const runningCard = container.querySelector("details.activity-tool");
    expect((runningCard as HTMLDetailsElement).open).toBe(false);

    rerender(
      <ActivityGroup
        activities={[toolStart(), toolEnd(false)]}
        running={false}
      />,
    );

    const card = container.querySelector("details.activity-tool");
    expect(card?.className).toContain("is-failed");
    expect((card as HTMLDetailsElement).open).toBe(true);
  });

  it("运行中未结束的工具标记为运行中并显示脉冲点", () => {
    const { container } = render(
      <ActivityGroup activities={[toolStart()]} running />,
    );

    expect(screen.getByText("运行中")).toBeTruthy();
    const dot = container.querySelector(".activity-tool-dot");
    expect(dot?.className).toContain("pulse-dot");
  });

  it("连续思考合并为单行摘要收缩块", () => {
    const { container } = render(
      <ActivityGroup
        activities={[reasoning(1, "先看文件"), reasoning(2, "再跑测试")]}
        running={false}
      />,
    );

    expect(screen.getByText("思考 · 2 段")).toBeTruthy();
    const card = container.querySelector(
      "details.activity-reasoning",
    ) as HTMLDetailsElement;
    expect(card.open).toBe(false);
    expect(card.querySelector(".activity-reasoning-preview")?.textContent).toBe(
      "先看文件 再跑测试",
    );
    expect(card.querySelector(".activity-reasoning-text")?.textContent).toBe(
      "先看文件\n再跑测试",
    );
  });

  it("运行中最后思考块显示思考中", () => {
    const { container } = render(
      <ActivityGroup activities={[reasoning(1, "正在分析")]} running />,
    );

    expect(screen.getByText("思考中…")).toBeTruthy();
    expect(
      container.querySelector(".activity-reasoning-preview")?.textContent,
    ).toBe("正在分析");
  });

  it("运行中只有最后一个思考块显示思考中", () => {
    const { container } = render(
      <ActivityGroup
        activities={[
          reasoning(1, "先看文件"),
          toolStart(2),
          reasoning(3, "再跑测试"),
        ]}
        running
      />,
    );

    const heads = container.querySelectorAll(".activity-reasoning-head");
    expect(heads).toHaveLength(2);
    expect(heads[0]?.textContent).not.toContain("思考中");
    expect(heads[0]?.querySelector(".pulse-dot")).toBeNull();
    expect(heads[1]?.textContent).toContain("思考中…");
    expect(heads[1]?.querySelector(".pulse-dot")).not.toBeNull();
  });
});
