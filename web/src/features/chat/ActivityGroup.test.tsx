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

afterEach(() => cleanup());

describe("ActivityGroup", () => {
  it("没有活动时不渲染", () => {
    const { container } = render(
      <ActivityGroup activities={[]} durationMs={0} running={false} />,
    );
    expect(container.firstChild).toBeNull();
  });

  it("默认折叠只显示摘要，展开后显示全部动作", () => {
    render(
      <ActivityGroup
        activities={[activity(1), activity(2)]}
        durationMs={61_000}
        running={false}
      />,
    );

    const summary = screen.getByRole("button", { name: /已工作 01:01 · 2 个动作/ });
    expect(summary.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByText("动作 1")).toBeNull();

    fireEvent.click(summary);
    expect(summary.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByText("动作 1")).toBeTruthy();
    expect(screen.getByText("细节 2")).toBeTruthy();
    expect(screen.getByRole("button", { name: /收起/ })).toBeTruthy();
  });

  it("运行中折叠时只露出最近 5 条，展开后显示全部", () => {
    const activities = Array.from({ length: 7 }, (_, index) => activity(index + 1));
    render(
      <ActivityGroup activities={activities} durationMs={5_000} running />,
    );

    expect(screen.getByText("动作 3")).toBeTruthy();
    expect(screen.getByText("动作 7")).toBeTruthy();
    expect(screen.queryByText("动作 1")).toBeNull();
    expect(screen.queryByText("动作 2")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: /展开全部/ }));
    expect(screen.getByText("动作 1")).toBeTruthy();
    expect(screen.getByText("动作 2")).toBeTruthy();
  });

  it("工具开始/结束配对为卡片，摘要含工具数", () => {
    const { container } = render(
      <ActivityGroup
        activities={[toolStart(), toolEnd(true)]}
        durationMs={61_000}
        running={false}
      />,
    );

    const summary = screen.getByRole("button", {
      name: /已工作 01:01 · 2 个动作 · 1 次工具/,
    });
    fireEvent.click(summary);

    expect(screen.getByText("shell")).toBeTruthy();
    expect(screen.getByText("成功")).toBeTruthy();
    const card = container.querySelector("details.activity-tool");
    expect(card).not.toBeNull();
    expect((card as HTMLDetailsElement).open).toBe(false);
    expect(container.querySelector(".activity-tool-input")?.textContent).toContain(
      '"command": "cargo test"',
    );
    expect(container.querySelector(".activity-tool-result")?.textContent).toBe(
      "全部通过",
    );
  });

  it("失败工具自动展开并标红", () => {
    const { container } = render(
      <ActivityGroup
        activities={[toolStart(), toolEnd(false)]}
        durationMs={61_000}
        running={false}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /展开全部/ }));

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
      <ActivityGroup activities={[toolStart()]} durationMs={5_000} running />,
    );
    fireEvent.click(screen.getByRole("button", { name: /展开全部/ }));
    const runningCard = container.querySelector("details.activity-tool");
    expect((runningCard as HTMLDetailsElement).open).toBe(false);

    rerender(
      <ActivityGroup
        activities={[toolStart(), toolEnd(false)]}
        durationMs={5_000}
        running={false}
      />,
    );

    const card = container.querySelector("details.activity-tool");
    expect(card?.className).toContain("is-failed");
    expect((card as HTMLDetailsElement).open).toBe(true);
  });

  it("运行中未结束的工具标记为运行中", () => {
    const { container } = render(
      <ActivityGroup activities={[toolStart()]} durationMs={5_000} running />,
    );

    expect(screen.getByText("运行中")).toBeTruthy();
    const card = container.querySelector("details.activity-tool");
    expect((card as HTMLDetailsElement).open).toBe(false);
  });

  it("连续思考合并为默认收起的折叠块", () => {
    const { container } = render(
      <ActivityGroup
        activities={[
          activity(1, { kind: "reasoning", title: "思考", detail: "先看文件" }),
          activity(2, { kind: "reasoning", title: "思考", detail: "再跑测试" }),
        ]}
        durationMs={2_000}
        running={false}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /展开全部/ }));

    const details = screen.getByText("思考 · 2 段").closest("details");
    expect(details).not.toBeNull();
    expect(details?.open).toBe(false);
    expect(container.querySelector(".activity-reasoning-text")?.textContent).toBe(
      "先看文件\n再跑测试",
    );
  });
});
