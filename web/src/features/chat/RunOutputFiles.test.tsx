// @vitest-environment jsdom
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RunChangeFile, RunChanges } from "@moon/shared";
import { api } from "../../api/client";
import { RunOutputFiles } from "./RunOutputFiles";

/** 观察即相交，驱动组件在挂载后立即请求。 */
class ImmediateIntersectionObserver implements IntersectionObserver {
  static lastOptions: IntersectionObserverInit | null = null;
  readonly root = null;
  readonly rootMargin = "200px";
  readonly thresholds: readonly number[] = [0];
  private readonly callback: IntersectionObserverCallback;

  constructor(
    callback: IntersectionObserverCallback,
    options?: IntersectionObserverInit,
  ) {
    this.callback = callback;
    ImmediateIntersectionObserver.lastOptions = options ?? null;
  }

  observe(target: Element): void {
    this.callback(
      [{ isIntersecting: true, target } as IntersectionObserverEntry],
      this,
    );
  }

  unobserve(): void {}

  disconnect(): void {}

  takeRecords(): IntersectionObserverEntry[] {
    return [];
  }
}

function file(overrides: Partial<RunChangeFile> = {}): RunChangeFile {
  return {
    path: "src/out.ts",
    status: "A",
    insertions: 3,
    deletions: 0,
    binary: false,
    size: 42,
    ...overrides,
  };
}

function makeChanges(
  files: RunChangeFile[],
  availability: RunChanges["availability"] = "available",
): RunChanges {
  return {
    availability,
    reason: availability === "available" ? null : "没有检查点。",
    before: null,
    after: null,
    files,
  };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

beforeEach(() => {
  ImmediateIntersectionObserver.lastOptions = null;
  vi.stubGlobal("IntersectionObserver", ImmediateIntersectionObserver);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("RunOutputFiles", () => {
  it("可见后加载并显示 A/M 产出与总数", async () => {
    const changesMock = vi.spyOn(api.runs, "changes").mockResolvedValue(
      makeChanges([
        file({ path: "src/out.ts", size: 42 }),
        file({ path: "src/app.tsx", status: "M", size: 2048 }),
      ]),
    );

    render(<RunOutputFiles roomId={1} runId={77} />);

    await screen.findByText("本轮产出");
    expect(ImmediateIntersectionObserver.lastOptions?.rootMargin).toBe("200px");
    expect(changesMock).toHaveBeenCalledTimes(1);
    expect(changesMock).toHaveBeenCalledWith(1, 77);
    expect(screen.getByText("2 个文件")).not.toBeNull();
    expect(screen.getByText("out.ts")).not.toBeNull();
    expect(screen.getByText("app.tsx")).not.toBeNull();
    expect(screen.getByText("42 B")).not.toBeNull();
    expect(screen.getByText("2 KB")).not.toBeNull();
    expect(screen.getByText("新增")).not.toBeNull();
    expect(screen.getByText("修改")).not.toBeNull();
    expect(screen.queryByText(/仅显示前/)).toBeNull();
  });

  it.each([
    ["空列表", makeChanges([])],
    ["不可用", makeChanges([file()], "unavailable")],
  ])("%s 时不渲染卡片", async (_label, payload) => {
    const changesMock = vi
      .spyOn(api.runs, "changes")
      .mockResolvedValue(payload);
    const { container } = render(<RunOutputFiles roomId={1} runId={77} />);

    await waitFor(() => {
      expect(changesMock).toHaveBeenCalledTimes(1);
    });
    await act(async () => {});
    expect(container.querySelector(".run-outputs-sentinel")).toBeNull();
    expect(container.querySelector(".run-outputs")).toBeNull();
  });

  it("读取失败时不渲染卡片", async () => {
    const changesMock = vi
      .spyOn(api.runs, "changes")
      .mockRejectedValue(new Error("boom"));
    const { container } = render(<RunOutputFiles roomId={1} runId={77} />);

    await waitFor(() => {
      expect(changesMock).toHaveBeenCalledTimes(1);
    });
    await act(async () => {});
    expect(container.querySelector(".run-outputs-sentinel")).toBeNull();
    expect(container.querySelector(".run-outputs")).toBeNull();
  });

  it("点击文件打开预览并命中运行文件地址", async () => {
    vi.spyOn(api.runs, "changes").mockResolvedValue(
      makeChanges([file({ path: "src/out.ts", size: 12 })]),
    );
    const fetchMock = vi
      .fn()
      .mockResolvedValue(new Response("输出内容", { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);

    render(<RunOutputFiles roomId={1} runId={77} />);
    fireEvent.click(await screen.findByText("out.ts"));

    await screen.findByText("输出内容");
    expect(fetchMock.mock.calls[0]?.[0]).toBe(
      "/api/rooms/1/runs/77/outputs/download?path=src%2Fout.ts",
    );
  });

  it("切换房间后忽略旧请求结果", async () => {
    const first = deferred<RunChanges>();
    const second = deferred<RunChanges>();
    const changesMock = vi
      .spyOn(api.runs, "changes")
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(second.promise);

    const { rerender } = render(<RunOutputFiles roomId={1} runId={77} />);
    await waitFor(() => {
      expect(changesMock).toHaveBeenCalledTimes(1);
    });

    rerender(<RunOutputFiles roomId={2} runId={78} />);
    await waitFor(() => {
      expect(changesMock).toHaveBeenCalledTimes(2);
    });

    await act(async () => {
      second.resolve(makeChanges([file({ path: "src/new.ts" })]));
    });
    expect(screen.getByText("new.ts")).not.toBeNull();

    await act(async () => {
      first.resolve(makeChanges([file({ path: "src/old.ts" })]));
    });
    expect(screen.queryByText("old.ts")).toBeNull();
    expect(screen.getByText("new.ts")).not.toBeNull();
  });

  it("超过 8 个只显示前 8 个并保留总数", async () => {
    const files = Array.from({ length: 9 }, (_, index) =>
      file({ path: `src/file-${index}.ts`, size: 10 }),
    );
    vi.spyOn(api.runs, "changes").mockResolvedValue(makeChanges(files));

    const { container } = render(<RunOutputFiles roomId={1} runId={77} />);

    await screen.findByText("9 个文件");
    expect(container.querySelectorAll(".run-outputs-file")).toHaveLength(8);
    expect(screen.getByText("仅显示前 8 个")).not.toBeNull();
  });

  it("没有 IntersectionObserver 时不发起请求", () => {
    vi.unstubAllGlobals();
    const changesMock = vi.spyOn(api.runs, "changes");

    const { container } = render(<RunOutputFiles roomId={1} runId={77} />);

    expect(container.querySelector(".run-outputs-sentinel")).not.toBeNull();
    expect(changesMock).not.toHaveBeenCalled();
  });
});
