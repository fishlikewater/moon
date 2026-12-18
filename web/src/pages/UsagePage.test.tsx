// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ModelPrice, UsageSummary } from "@moon/shared";
import { api } from "../api/client";
import UsagePage, {
  formatCost,
  formatTokens,
  parsePriceInput,
  rangeStart,
} from "./UsagePage";

vi.mock("../api/client", () => ({
  api: {
    usage: {
      summary: vi.fn(),
      prices: {
        list: vi.fn(),
        save: vi.fn(),
        remove: vi.fn(),
      },
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

const summary: UsageSummary = {
  from: 0,
  to: 1,
  totals: {
    runs: 2,
    runsWithUsage: 1,
    tokens: 1000,
    costMicros: 150_000,
    unpricedRuns: 1,
  },
  byModel: [
    {
      key: "m1",
      label: "m1",
      runs: 2,
      tokens: 1000,
      costMicros: 150_000,
      unpricedRuns: 1,
    },
  ],
  byAgent: [
    {
      key: "9",
      label: "用量成员",
      runs: 2,
      tokens: 1000,
      costMicros: 150_000,
      unpricedRuns: 1,
    },
  ],
  byRoom: [
    {
      key: "19",
      label: "用量房间",
      runs: 2,
      tokens: 1000,
      costMicros: 150_000,
      unpricedRuns: 1,
    },
  ],
  byDay: [
    { day: "2026-11-26", runs: 2, tokens: 1000, costMicros: 150_000 },
  ],
};

const price: ModelPrice = {
  modelId: "m1",
  pricePerMillionMicros: 150_000,
  updatedAt: 1,
};

const summaryMock = vi.mocked(api.usage.summary);
const listMock = vi.mocked(api.usage.prices.list);
const saveMock = vi.mocked(api.usage.prices.save);
const removeMock = vi.mocked(api.usage.prices.remove);

beforeEach(() => {
  vi.clearAllMocks();
  summaryMock.mockResolvedValue(summary);
  listMock.mockResolvedValue([]);
  saveMock.mockResolvedValue(price);
  removeMock.mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

function renderPage() {
  render(
    <MemoryRouter>
      <UsagePage />
    </MemoryRouter>,
  );
}

describe("UsagePage 纯函数", () => {
  it("格式化 micros 成本与 token", () => {
    expect(formatCost(0)).toBe("$0");
    expect(formatCost(150)).toBe("$0.00015");
    expect(formatCost(150_000)).toBe("$0.15");
    expect(formatCost(1_000_000)).toBe("$1");
    expect(formatTokens(1234567)).toBe("1.23M");
  });

  it("解析美元输入为 micros", () => {
    expect(parsePriceInput("0.15")).toBe(150_000);
    expect(parsePriceInput(" 1 ")).toBe(1_000_000);
    expect(parsePriceInput("0.000001")).toBe(1);
    expect(parsePriceInput("0")).toBeNull();
    expect(parsePriceInput("-1")).toBeNull();
    expect(parsePriceInput("1.2345678")).toBeNull();
    expect(parsePriceInput("abc")).toBeNull();
  });

  it("范围起点为 0 表示全部", () => {
    expect(rangeStart(0, 1_000)).toBe(0);
    expect(rangeStart(7, 10 * 86_400_000)).toBe(3 * 86_400_000);
  });
});

describe("UsagePage 聚合展示", () => {
  it("渲染总量、未定价提示与分组表格", async () => {
    renderPage();

    await screen.findByText("总 token");
    const tokenCounts = screen.getAllByText("1K");
    expect(tokenCounts).toHaveLength(5);
    expect(tokenCounts.every((element) => element.title === "1,000")).toBe(true);
    expect(screen.getAllByText("$0.15").length).toBeGreaterThan(0);
    screen.getByText(/没有单价快照/);
    screen.getByText("用量成员");
    screen.getByText("用量房间");
    screen.getByText("2026-11-26");
  });

  it("时间范围为 0 时显示空态", async () => {
    summaryMock.mockResolvedValue({
      ...summary,
      totals: { ...summary.totals, runs: 0, runsWithUsage: 0, tokens: 0, costMicros: 0, unpricedRuns: 0 },
      byModel: [],
      byAgent: [],
      byRoom: [],
      byDay: [],
    });
    renderPage();

    await screen.findByText("所选时间范围内没有用量记录");
  });

  it("切换范围后重新拉取", async () => {
    renderPage();
    await waitFor(() => expect(summaryMock).toHaveBeenCalledTimes(1));
    expect(summaryMock.mock.calls[0][0]).toBeGreaterThan(0);

    fireEvent.click(screen.getByRole("button", { name: "全部" }));
    await waitFor(() => expect(summaryMock).toHaveBeenCalledTimes(2));
    expect(summaryMock.mock.calls[1][0]).toBe(0);
  });

  it("较早的统计晚到时保留当前范围的总量", async () => {
    let finish!: (value: UsageSummary) => void;
    summaryMock.mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    renderPage();
    fireEvent.click(screen.getByRole("button", { name: "全部" }));
    await screen.findByText("用量成员");
    await act(async () => { finish({ ...summary, byAgent: [] }); });
    expect(screen.getByText("用量成员")).toBeTruthy();
  });

  it("加载失败显示错误横幅", async () => {
    summaryMock.mockRejectedValue(new Error("统计失败"));
    renderPage();

    expect((await screen.findByRole("alert")).textContent).toContain("统计失败");
    summaryMock.mockResolvedValue(summary);
    fireEvent.click(screen.getByRole("button", { name: "重试" }));
    await screen.findByText("用量成员");
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("UsagePage 单价维护", () => {
  it("新增单价调用保存并刷新列表", async () => {
    renderPage();
    await screen.findByText("还没有配置模型单价。");

    fireEvent.change(screen.getByLabelText("模型 id"), {
      target: { value: "m1" },
    });
    fireEvent.change(screen.getByLabelText("每百万 token 价格"), {
      target: { value: "0.15" },
    });
    fireEvent.click(screen.getByRole("button", { name: "保存价格" }));

    await waitFor(() => expect(saveMock).toHaveBeenCalledWith("m1", 150_000));
    await waitFor(() => expect(listMock).toHaveBeenCalledTimes(2));
  });

  it("编辑回填表单，删除调用删除接口", async () => {
    listMock.mockResolvedValue([price]);
    vi.spyOn(window, "confirm").mockReturnValue(true);
    renderPage();

    fireEvent.click(await screen.findByRole("button", { name: "编辑 m1" }));
    expect((screen.getByLabelText("模型 id") as HTMLInputElement).value).toBe("m1");
    expect(
      (screen.getByLabelText("每百万 token 价格") as HTMLInputElement).value,
    ).toBe("0.15");

    fireEvent.click(screen.getByRole("button", { name: "删除 m1" }));
    await waitFor(() => expect(removeMock).toHaveBeenCalledWith("m1"));
  });

  it("非法价格不调用接口", async () => {
    renderPage();
    await screen.findByText("还没有配置模型单价。");

    fireEvent.change(screen.getByLabelText("模型 id"), {
      target: { value: "m1" },
    });
    fireEvent.change(screen.getByLabelText("每百万 token 价格"), {
      target: { value: "0" },
    });
    fireEvent.click(screen.getByRole("button", { name: "保存价格" }));

    await screen.findByText(/价格必须是大于 0/);
    expect(saveMock).not.toHaveBeenCalled();
  });
});
