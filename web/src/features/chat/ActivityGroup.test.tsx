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
    detail: null,
    at: seq * 1000,
    ...overrides,
  };
}

function reasoning(seq: number, detail: string): RunActivity {
  return activity(seq, { kind: "reasoning", title: "思考", detail });
}

function toolStart(seq = 1, overrides: Partial<RunActivity> = {}): RunActivity {
  return activity(seq, {
    title: "调用 shell",
    detail: "cargo test",
    toolCallId: "t1",
    toolName: "shell",
    input: '{"command":"cargo test"}',
    ...overrides,
  });
}

function toolEnd(
  seq = 2,
  ok = true,
  detail = ok ? "全部通过" : "boom",
): RunActivity {
  return activity(seq, {
    title: ok ? "shell 完成" : "shell 失败",
    detail,
    toolCallId: "t1",
    ok,
  });
}

afterEach(() => cleanup());

describe("ActivityGroup", () => {
  it("没有活动时不渲染", () => {
    const { container } = render(
      <ActivityGroup activities={[]} running={false} />,
    );
    expect(container.firstChild).toBeNull();
  });

  it("单条工具渲染无边框单行摘要，点击展开命令与输出", () => {
    const { container } = render(
      <ActivityGroup
        activities={[
          toolStart(1, {
            toolName: "Bash",
            input:
              '{"command":"cargo test","description":"跑测试","kind":"execute","status":"in_progress"}',
            detail: "cargo test",
          }),
          toolEnd(2, true, "全部通过"),
        ]}
        running={false}
      />,
    );

    expect(screen.getByRole("region", { name: "运行活动" })).toBeTruthy();
    expect(container.querySelector(".activity-group-head")).toBeNull();
    expect(container.querySelector(".activity-group-statistics")).toBeNull();
    const head = container.querySelector(
      "button.activity-tool-head",
    ) as HTMLButtonElement;
    expect(head.getAttribute("aria-expanded")).toBe("false");
    expect(head.textContent).toContain("已执行");
    expect(head.textContent).toContain("cargo test");
    expect(container.querySelector(".activity-tool-detail")).toBeNull();

    fireEvent.click(head);
    expect(head.getAttribute("aria-expanded")).toBe("true");
    expect(
      container.querySelector(".activity-tool-command")?.textContent,
    ).toBe("cargo test");
    expect(
      container.querySelector(".activity-tool-output")?.textContent,
    ).toBe("全部通过");

    fireEvent.click(head);
    expect(head.getAttribute("aria-expanded")).toBe("false");
  });

  it("展开面板完整展示长参数 JSON 与长输出，不省略末尾内容", () => {
    const longContent = `${"参数".repeat(1200)}TAIL_INPUT`;
    const longOutput = `${"输出".repeat(700)}TAIL_OUTPUT`;
    const { container } = render(
      <ActivityGroup
        activities={[
          toolStart(1, {
            toolName: "Write",
            detail: "写入 big.txt",
            input: JSON.stringify({
              path: "big.txt",
              content: longContent,
              kind: "edit",
              status: "pending",
            }),
          }),
          toolEnd(2, true, longOutput),
        ]}
        running={false}
      />,
    );

    fireEvent.click(
      container.querySelector("button.activity-tool-head") as HTMLButtonElement,
    );
    const args = container.querySelector(".activity-tool-args")?.textContent ?? "";
    const output =
      container.querySelector(".activity-tool-output")?.textContent ?? "";
    expect(args).toContain("TAIL_INPUT");
    expect(args.length).toBeGreaterThan(2400);
    expect(output).toBe(longOutput);
    expect(output).toContain("TAIL_OUTPUT");
    expect(output).not.toContain("…");
  });

  it("运行中工具标签扫光，完成后切换为已执行", () => {
    const { container, rerender } = render(
      <ActivityGroup activities={[toolStart()]} running />,
    );
    const label = () =>
      container.querySelector(".activity-tool-head .activity-label");
    expect(label()?.textContent).toBe("正在执行");
    expect(label()?.className).toContain("activity-shimmer");

    rerender(
      <ActivityGroup activities={[toolStart(), toolEnd()]} running={false} />,
    );
    expect(label()?.textContent).toBe("已执行");
    expect(label()?.className).not.toContain("activity-shimmer");
  });

  it("失败工具显示危险标签与结果提示，展开可见失败输出", () => {
    const { container } = render(
      <ActivityGroup
        activities={[toolStart(), toolEnd(2, false, "boom")]}
        running={false}
      />,
    );
    const head = container.querySelector(
      "button.activity-tool-head",
    ) as HTMLButtonElement;
    const label = head.querySelector(".activity-label");
    expect(label?.textContent).toBe("执行失败");
    expect(label?.className).toContain("is-failed");
    expect(head.getAttribute("title")).toBe("boom");

    fireEvent.click(head);
    expect(
      container.querySelector(".activity-tool-output.is-failed")?.textContent,
    ).toBe("boom");
  });

  it("成功但没有输出时展开显示没有输出提示", () => {
    const { container } = render(
      <ActivityGroup activities={[toolStart(), toolEnd(2, true, "")]} running={false} />,
    );
    const head = container.querySelector(
      "button.activity-tool-head",
    ) as HTMLButtonElement;
    fireEvent.click(head);
    expect(container.querySelector(".activity-tool-empty")?.textContent).toBe(
      "没有输出。",
    );
    expect(container.querySelector(".activity-tool-output")).toBeNull();
  });

  it("思考行运行中显示正在思考与最后一行摘要，完成后只显示思考", () => {
    const { container, rerender } = render(
      <ActivityGroup
        activities={[reasoning(1, "先看文件\n最后一行摘要")]}
        running
      />,
    );
    const label = () =>
      container.querySelector(".activity-reasoning-head .activity-label");
    expect(label()?.textContent).toBe("正在思考");
    expect(label()?.className).toContain("activity-shimmer");
    expect(
      container.querySelector(".activity-reasoning-preview")?.textContent,
    ).toBe("最后一行摘要");

    rerender(
      <ActivityGroup
        activities={[reasoning(1, "先看文件\n最后一行摘要")]}
        running={false}
      />,
    );
    expect(label()?.textContent).toBe("思考");
    expect(label()?.className).not.toContain("activity-shimmer");
    expect(container.querySelector(".activity-reasoning-preview")).toBeNull();

    fireEvent.click(
      container.querySelector("button.activity-reasoning-head")!,
    );
    expect(
      container.querySelector(".activity-reasoning-text")?.textContent,
    ).toBe("先看文件\n最后一行摘要");
  });

  it("连续摘要条目成组显示统计，展开后左导线子行隐藏前导图标", () => {
    const { container } = render(
      <ActivityGroup
        activities={[
          reasoning(1, "先看目录"),
          activity(2, {
            title: "调用 Bash",
            detail: "ls",
            toolCallId: "r1",
            toolName: "Bash",
            input:
              '{"command":"ls","kind":"execute","status":"in_progress"}',
          }),
          activity(3, {
            title: "Bash 完成",
            detail: "a.txt",
            toolCallId: "r1",
            ok: true,
          }),
          activity(4, {
            title: "调用 Read",
            detail: "a.txt",
            toolCallId: "x1",
            toolName: "Read",
            input:
              '{"file_path":"a.txt","kind":"read","status":"in_progress"}',
          }),
          activity(5, {
            title: "Read 完成",
            detail: "内容",
            toolCallId: "x1",
            ok: true,
          }),
        ]}
        running={false}
      />,
    );

    const head = container.querySelector(
      "button.activity-group-head",
    ) as HTMLButtonElement;
    expect(head.getAttribute("aria-expanded")).toBe("false");
    expect(
      container.querySelector(".activity-group-statistics")?.textContent,
    ).toBe("已查阅 1 项，已执行 1 命令");
    expect(container.querySelector(".activity-group-rail")).toBeNull();

    fireEvent.click(head);
    expect(head.getAttribute("aria-expanded")).toBe("true");
    expect(
      container.querySelectorAll(".activity-group-rail .activity-collapsible"),
    ).toHaveLength(3);
    expect(
      container.querySelectorAll(".activity-group-rail .activity-icon"),
    ).toHaveLength(0);

    const railToolHead = container.querySelector(
      ".activity-group-rail button.activity-tool-head",
    ) as HTMLButtonElement;
    expect(railToolHead.textContent).toContain("已执行");
    expect(railToolHead.textContent).toContain("ls");
    fireEvent.click(railToolHead);
    expect(
      container.querySelector(".activity-group-rail .activity-tool-command")
        ?.textContent,
    ).toBe("ls");
  });

  it("运行尾组收起时头部显示当前活动摘要，完成后切换统计", () => {
    const { container, rerender } = render(
      <ActivityGroup
        activities={[
          reasoning(1, "先分析"),
          activity(2, {
            title: "调用 Bash",
            detail: "ls",
            toolCallId: "r1",
            toolName: "Bash",
            input:
              '{"command":"ls","kind":"execute","status":"in_progress"}',
          }),
        ]}
        running
      />,
    );

    const head = () =>
      container.querySelector("button.activity-group-head") as HTMLButtonElement;
    expect(head().textContent).toContain("正在执行");
    expect(head().textContent).toContain("ls");
    expect(container.querySelector(".activity-group-statistics")).toBeNull();
    expect(
      container.querySelector(".activity-group-preview .activity-shimmer"),
    ).not.toBeNull();

    rerender(
      <ActivityGroup
        activities={[
          reasoning(1, "先分析"),
          activity(2, {
            title: "调用 Bash",
            detail: "ls",
            toolCallId: "r1",
            toolName: "Bash",
            input:
              '{"command":"ls","kind":"execute","status":"in_progress"}',
          }),
          activity(3, {
            title: "Bash 完成",
            detail: "a.txt",
            toolCallId: "r1",
            ok: true,
          }),
        ]}
        running={false}
      />,
    );
    expect(
      container.querySelector(".activity-group-statistics")?.textContent,
    ).toBe("已执行 1 命令");
    expect(container.querySelector(".activity-group-preview")).toBeNull();
  });

  it("运行尾组展开且无活动项时统计文本带扫光", () => {
    const { container } = render(
      <ActivityGroup
        activities={[reasoning(1, "先分析"), toolStart(2), toolEnd(3)]}
        running
      />,
    );
    const head = () =>
      container.querySelector(
        "button.activity-group-head",
      ) as HTMLButtonElement;
    expect(
      container.querySelector(".activity-group-preview")?.textContent,
    ).toContain("cargo test");
    fireEvent.click(head());
    expect(head().getAttribute("aria-expanded")).toBe("true");
    expect(container.querySelector(".activity-group-preview")).toBeNull();
    const statistics = container.querySelector(".activity-group-statistics");
    expect(statistics?.textContent).toBe("执行 1 命令");
    expect(statistics?.className).toContain("activity-shimmer");
  });

  it("非尾分组在运行中仍按完成态显示统计", () => {
    const { container } = render(
      <ActivityGroup
        activities={[
          reasoning(1, "先分析"),
          toolStart(2),
          toolEnd(3),
          activity(4, { kind: "status", title: "阶段提示", detail: "继续" }),
        ]}
        running
      />,
    );
    expect(
      container.querySelector(".activity-group-statistics")?.textContent,
    ).toBe("已执行 1 命令");
    expect(container.querySelector(".activity-group-preview")).toBeNull();
  });

  it("other 工具作为分组边界单独成行并保留工具名", () => {
    const { container } = render(
      <ActivityGroup
        activities={[
          activity(1, {
            title: "调用 TaskOutput",
            detail: '{"task_id":"bash-1"}',
            toolCallId: "o1",
            toolName: "TaskOutput",
            input:
              '{"task_id":"bash-1","kind":"other","status":"in_progress"}',
          }),
          activity(2, {
            title: "TaskOutput 完成",
            detail: "输出",
            toolCallId: "o1",
            ok: true,
          }),
        ]}
        running={false}
      />,
    );
    expect(container.querySelector(".activity-group-head")).toBeNull();
    const head = container.querySelector("button.activity-tool-head");
    expect(head?.textContent).toContain("已调用");
    expect(head?.textContent).toContain("TaskOutput bash-1");
  });

  it("兼容旧数据：content 数组 JSON 输出、元数据输入与 legacy/meta 行", () => {
    const legacyContent = JSON.stringify([
      { type: "content", content: { type: "text", text: "旧结果正文" } },
    ]);
    const { container } = render(
      <ActivityGroup
        activities={[
          activity(1, {
            title: "调用 shell",
            detail: '{"kind":"execute","status":"pending"}',
            toolCallId: "old1",
            toolName: "Bash",
            input: '{"kind":"execute","status":"pending"}',
          }),
          activity(2, {
            title: "shell 完成",
            detail: legacyContent,
            toolCallId: "old1",
            ok: true,
          }),
          activity(3, { title: "旧工具", detail: "旧明细" }),
          activity(4, {
            kind: "usage",
            title: "本轮用量",
            detail: "tokens 120",
          }),
        ]}
        running={false}
      />,
    );
    const head = container.querySelector(
      "button.activity-tool-head",
    ) as HTMLButtonElement;
    fireEvent.click(head);
    expect(container.querySelector(".activity-tool-args")).toBeNull();
    expect(
      container.querySelector(".activity-tool-output")?.textContent,
    ).toBe("旧结果正文");
    const legacy = container.querySelector(".activity-legacy");
    expect(legacy?.textContent).toContain("旧工具");
    expect(legacy?.textContent).toContain("旧明细");
    const meta = container.querySelector(".activity-meta");
    expect(meta?.textContent).toContain("用量");
    expect(meta?.textContent).toContain("本轮用量");
    expect(meta?.textContent).toContain("tokens 120");
  });
});
