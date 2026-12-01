// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { RunActivity } from "@moon/shared";
import { ActivityGroup } from "./ActivityGroup";

function activity(seq: number): RunActivity {
  return {
    runId: 41,
    seq,
    kind: "tool",
    title: `动作 ${seq}`,
    detail: seq % 2 === 0 ? `细节 ${seq}` : null,
    at: seq * 1000,
  };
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
});
