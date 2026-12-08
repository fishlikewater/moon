// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DiagnosticsResponse } from "@moon/shared";
import { api } from "../api/client";
import DiagnosticsPage, {
  formatBytes,
  formatDuration,
  formatStartedAt,
} from "./DiagnosticsPage";

vi.mock("../api/client", () => ({
  api: {
    diagnostics: {
      get: vi.fn(),
    },
  },
  errorMessage: (cause: unknown) =>
    cause instanceof Error ? cause.message : String(cause),
}));

const snapshot: DiagnosticsResponse = {
  version: "0.9.9",
  startedAt: Date.UTC(2026, 11, 7, 8, 30, 0),
  uptimeMs: 3_723_000,
  storageRoot: "/data/moon",
  dbPath: "/data/moon/moon.db",
  dbBytes: 1536,
  schemaVersion: 53,
  counts: {
    agents: 11,
    rooms: 22,
    archivedRooms: 3,
    messages: 4444,
    sessions: 55,
    tasks: 66,
    workflowRuns: 7,
    agentRuns: 88,
    queueJobs: 9,
    pendingInteractions: 10,
    orphanedInteractions: 2,
  },
  remoteServer: {
    running: true,
    port: 8443,
    addresses: ["192.168.1.5:8443"],
    fingerprint: "AA:BB",
    notAfter: "2027-01-01",
    error: null,
  },
};

const getMock = vi.mocked(api.diagnostics.get);

beforeEach(() => {
  vi.clearAllMocks();
  getMock.mockResolvedValue(snapshot);
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function renderPage() {
  render(
    <MemoryRouter>
      <DiagnosticsPage />
    </MemoryRouter>,
  );
}

describe("DiagnosticsPage 纯函数", () => {
  it("格式化字节与运行时长", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(1536)).toBe("1.5 KB");
    expect(formatBytes(5 * 1024 * 1024)).toBe("5 MB");
    expect(formatDuration(0)).toBe("0 秒");
    expect(formatDuration(59_000)).toBe("59 秒");
    expect(formatDuration(3_723_000)).toBe("1 小时 2 分");
    expect(formatDuration(2 * 86_400_000 + 3 * 3_600_000)).toBe("2 天 3 小时");
  });

  it("启动时间按本地日历时间格式化", () => {
    const date = new Date(snapshot.startedAt);
    const pad = (value: number) => String(value).padStart(2, "0");
    const expected =
      `${date.getFullYear()}/${date.getMonth() + 1}/${date.getDate()} ` +
      `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
    expect(formatStartedAt(snapshot.startedAt)).toBe(expected);
  });
});

describe("DiagnosticsPage 展示与刷新", () => {
  it("渲染运行时、数据库、计数与远程监听，并可手动刷新", async () => {
    renderPage();

    await screen.findByText("0.9.9");
    screen.getByText("1 小时 2 分");
    screen.getByText("/data/moon");
    screen.getByText("/data/moon/moon.db");
    screen.getByText("1.5 KB");
    screen.getByText("53");
    screen.getByText("4444");
    screen.getByText("10");
    screen.getByText("运行中");
    screen.getByText("8443");
    screen.getByText("192.168.1.5:8443");
    screen.getByText("无");

    expect(getMock).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: "刷新" }));
    await waitFor(() => expect(getMock).toHaveBeenCalledTimes(2));
  });

  it("远程监听未启用时显示提示", async () => {
    getMock.mockResolvedValue({ ...snapshot, remoteServer: null });
    renderPage();

    await screen.findByText("当前装配未启用远程监听。");
  });

  it("每 10 秒轮询，卸载后停止", async () => {
    vi.useFakeTimers();
    renderPage();

    expect(getMock).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(9_999);
    expect(getMock).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(getMock).toHaveBeenCalledTimes(2);

    cleanup();
    await vi.advanceTimersByTimeAsync(20_000);
    expect(getMock).toHaveBeenCalledTimes(2);
  });

  it("刷新失败时显示错误并保留上次数据", async () => {
    getMock.mockResolvedValueOnce(snapshot);
    getMock.mockRejectedValueOnce(new Error("诊断信息仅本机可访问"));
    renderPage();

    await screen.findByText("0.9.9");
    fireEvent.click(screen.getByRole("button", { name: "刷新" }));

    expect((await screen.findByRole("alert")).textContent).toContain(
      "诊断信息仅本机可访问",
    );
    screen.getByText("0.9.9");
    screen.getByText("4444");
  });
});
