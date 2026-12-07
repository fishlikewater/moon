// @vitest-environment jsdom
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RichAnswerDocument } from "@moon/shared";
import { RichAnswerFence, RichAnswerView } from "./RichAnswer";

const writeText = vi.fn();

beforeEach(() => {
  writeText.mockReset();
  Object.defineProperty(navigator, "clipboard", {
    value: { writeText },
    configurable: true,
  });
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  Reflect.deleteProperty(navigator, "clipboard");
});

function documentWith(
  blocks: RichAnswerDocument["blocks"],
): RichAnswerDocument {
  return { version: 1, blocks };
}

describe("RichAnswerView 指标卡", () => {
  it("按 tone 应用 class 并显示提示", () => {
    const { container } = render(
      <RichAnswerView
        document={documentWith([
          {
            type: "stat",
            items: [
              { label: "总数", value: "12", hint: "本周", tone: "positive" },
              { label: "待办", value: "3", tone: "warning" },
              { label: "失败", value: "1", tone: "danger" },
              { label: "重点", value: "7", tone: "primary" },
              { label: "其他", value: "0" },
            ],
          },
        ])}
      />,
    );

    const items = [...container.querySelectorAll(".rich-answer-stat-item")];
    expect(items.map((item) => item.className)).toEqual([
      "rich-answer-stat-item is-positive",
      "rich-answer-stat-item is-warning",
      "rich-answer-stat-item is-danger",
      "rich-answer-stat-item is-primary",
      "rich-answer-stat-item is-neutral",
    ]);
    expect(items.map((item) => item.textContent)).toEqual([
      "总数12本周",
      "待办3",
      "失败1",
      "重点7",
      "其他0",
    ]);
  });
});

describe("RichAnswerView 条形图", () => {
  it("按最大值归一宽度并拼接单位", () => {
    const { container } = render(
      <RichAnswerView
        document={documentWith([
          {
            type: "chart",
            kind: "bar",
            title: "请求",
            unit: "次",
            items: [
              { label: "A", value: 0 },
              { label: "B", value: 5 },
              { label: "C", value: 10 },
            ],
          },
        ])}
      />,
    );

    expect(container.querySelector(".rich-answer-title")?.textContent).toBe(
      "请求",
    );
    const bars = [
      ...container.querySelectorAll<HTMLElement>(".rich-answer-chart-bar"),
    ];
    expect(bars.map((bar) => bar.style.width)).toEqual(["0%", "50%", "100%"]);
    expect(
      [...container.querySelectorAll(".rich-answer-chart-value")].map(
        (value) => value.textContent,
      ),
    ).toEqual(["0次", "5次", "10次"]);
  });

  it("全部为 0 时所有条宽为 0 且保留无障碍名称", () => {
    const { container } = render(
      <RichAnswerView
        document={documentWith([
          {
            type: "chart",
            kind: "bar",
            items: [
              { label: "A", value: 0 },
              { label: "B", value: 0 },
            ],
          },
        ])}
      />,
    );

    const bars = [
      ...container.querySelectorAll<HTMLElement>(".rich-answer-chart-bar"),
    ];
    expect(bars.map((bar) => bar.style.width)).toEqual(["0%", "0%"]);
    expect(screen.getByRole("figure", { name: "条形图" })).not.toBeNull();
  });
});

describe("RichAnswerView 清单", () => {
  it("按初始 done 勾选并允许切换", () => {
    render(
      <RichAnswerView
        document={documentWith([
          {
            type: "checklist",
            title: "步骤",
            items: [
              { text: "部署", done: true },
              { text: "验证" },
            ],
          },
        ])}
      />,
    );

    const boxes = screen.getAllByRole("checkbox") as HTMLInputElement[];
    expect(boxes.map((box) => box.checked)).toEqual([true, false]);
    const firstItem = boxes[0]?.closest("li");
    const secondItem = boxes[1]?.closest("li");
    expect(firstItem?.className).toBe(
      "rich-answer-checklist-item is-done",
    );
    expect(secondItem?.className).toBe("rich-answer-checklist-item");

    fireEvent.click(boxes[0] as HTMLInputElement);
    expect((boxes[0] as HTMLInputElement).checked).toBe(false);
    expect(firstItem?.className).toBe("rich-answer-checklist-item");

    fireEvent.click(boxes[1] as HTMLInputElement);
    expect((boxes[1] as HTMLInputElement).checked).toBe(true);
    expect(secondItem?.className).toBe(
      "rich-answer-checklist-item is-done",
    );
  });
});

describe("RichAnswerView 表格", () => {
  it("渲染表头与单元格，行复制写入 TSV 并在 1.5 秒后复位", async () => {
    vi.useFakeTimers();
    writeText.mockResolvedValue(undefined);
    render(
      <RichAnswerView
        document={documentWith([
          {
            type: "table",
            columns: ["名称", "数量"],
            rows: [
              ["甲", "1"],
              ["乙", "2"],
            ],
          },
        ])}
      />,
    );

    expect(
      screen.getAllByRole("columnheader").map((header) => header.textContent),
    ).toEqual(["名称", "数量", "操作"]);
    const buttons = screen.getAllByRole("button");
    expect(buttons.map((button) => button.getAttribute("aria-label"))).toEqual([
      "复制第 1 行",
      "复制第 2 行",
    ]);

    fireEvent.click(buttons[0] as HTMLButtonElement);
    await act(async () => {
      await Promise.resolve();
    });

    expect(writeText).toHaveBeenCalledWith("甲\t1");
    expect(buttons[0]?.textContent).toBe("已复制");
    expect(buttons[1]?.textContent).toBe("复制");

    act(() => {
      vi.advanceTimersByTime(1500);
    });
    expect(buttons[0]?.textContent).toBe("复制");
  });

  it("复制失败显示失败反馈", async () => {
    writeText.mockRejectedValue(new Error("denied"));
    render(
      <RichAnswerView
        document={documentWith([
          { type: "table", columns: ["名称"], rows: [["甲"]] },
        ])}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "复制第 1 行" }));
    expect(await screen.findByText("复制失败")).not.toBeNull();
  });
});

describe("RichAnswerFence", () => {
  it("合法文档渲染富回答", () => {
    const { container } = render(
      <RichAnswerFence
        code={JSON.stringify({
          version: 1,
          blocks: [
            { type: "stat", items: [{ label: "A", value: "1" }] },
          ],
        })}
      />,
    );

    expect(container.querySelectorAll(".rich-answer-stat-item")).toHaveLength(
      1,
    );
    expect(container.querySelector(".markdown-code-toolbar")).toBeNull();
  });

  it("解析失败回退原始代码块并保留原文", () => {
    const raw = '{"version":1,"blocks":[]}';
    const { container } = render(<RichAnswerFence code={raw} />);

    expect(container.querySelector(".rich-answer")).toBeNull();
    expect(container.querySelector(".markdown-code-toolbar")).not.toBeNull();
    expect(container.querySelector("code")?.textContent).toBe(raw);
  });
});
