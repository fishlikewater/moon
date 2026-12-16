// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api, fetchAuthorized, UNAUTHORIZED_EVENT } from "./client";

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

const fetchMock = vi.fn();

beforeEach(() => {
  fetchMock.mockReset();
  vi.stubGlobal("fetch", fetchMock);
});

afterEach(() => {
  vi.unstubAllGlobals();
  delete window.__MOON_API_TOKEN__;
  delete window.__MOON_API_BASE__;
  window.localStorage.clear();
  window.sessionStorage.clear();
});

describe("requestJson 的凭据附加", () => {
  it("运行时提供令牌时附带 Authorization 头", async () => {
    window.__MOON_API_TOKEN__ = "token-123";
    fetchMock.mockResolvedValue(jsonResponse([]));

    await api.agents.list();

    const [, init] = fetchMock.mock.calls[0];
    expect((init.headers as Headers).get("Authorization")).toBe(
      "Bearer token-123",
    );
  });

  it("没有令牌时不附带 Authorization 头", async () => {
    fetchMock.mockResolvedValue(jsonResponse([]));

    await api.agents.list();

    const [, init] = fetchMock.mock.calls[0];
    expect((init.headers as Headers).get("Authorization")).toBeNull();
  });
});

describe("fetchAuthorized", () => {
  it("带令牌取资源，非 2xx 响应原样返回不抛错", async () => {
    window.__MOON_API_TOKEN__ = "token-123";
    fetchMock.mockResolvedValue(new Response("denied", { status: 401 }));

    const response = await fetchAuthorized("/api/attachments/1");

    expect(response.status).toBe(401);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe("/api/attachments/1");
    expect((init.headers as Headers).get("Authorization")).toBe(
      "Bearer token-123",
    );
  });

  it("桌面端注入 base 后，绝对地址只解析一次", async () => {
    window.__MOON_API_BASE__ = "http://127.0.0.1:39001";
    window.__MOON_API_TOKEN__ = "token-123";
    fetchMock.mockResolvedValue(new Response("png", { status: 200 }));

    await fetchAuthorized(api.attachments.url(7));

    const [url] = fetchMock.mock.calls[0];
    expect(url).toBe("http://127.0.0.1:39001/api/attachments/7");
  });
});

describe("api.harnesses.capabilities", () => {
  it("读取 harness 能力声明接口", async () => {
    fetchMock.mockResolvedValue(jsonResponse({ builtin: [], custom: [] }));

    const result = await api.harnesses.capabilities();

    expect(result.builtin).toEqual([]);
    const [url] = fetchMock.mock.calls[0];
    expect(url).toBe("/api/harnesses/capabilities");
  });
});

describe("api.access.wsTicket", () => {
  it("以 POST 请求票据端点", async () => {
    fetchMock.mockResolvedValue(jsonResponse({ ticket: "t1" }));

    const result = await api.access.wsTicket();

    expect(result.ticket).toBe("t1");
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe("/api/ws-ticket");
    expect(init.method).toBe("POST");
  });
});

describe("api.runs.activities", () => {
  it("读取房间主线可见消息关联运行的历史活动", async () => {
    const activities = [
      {
        runId: 7,
        seq: 1,
        kind: "tool",
        title: "调用 shell",
        detail: null,
        at: 1,
      },
    ];
    fetchMock.mockResolvedValue(jsonResponse(activities));

    const result = await api.runs.activities(3);

    expect(result).toEqual(activities);
    const [url] = fetchMock.mock.calls[0];
    expect(url).toBe("/api/rooms/3/run-activities");
  });
});

describe("api.remote.server", () => {
  it("读取远程监听状态", async () => {
    fetchMock.mockResolvedValue(
      jsonResponse({
        running: false,
        port: null,
        addresses: [],
        fingerprint: null,
        notAfter: null,
        error: null,
      }),
    );

    const result = await api.remote.server();

    expect(result.running).toBe(false);
    const [url] = fetchMock.mock.calls[0];
    expect(url).toBe("/api/remote/server");
  });
});

describe("401 处理", () => {
  it("普通请求 401 清除设备令牌并派发未授权事件", async () => {
    window.localStorage.setItem("moon.device.token", "device-token");
    window.localStorage.setItem(
      "moon.device.info",
      JSON.stringify({ name: "手机", scope: "full", pairedAt: 1 }),
    );
    const listener = vi.fn();
    window.addEventListener(UNAUTHORIZED_EVENT, listener);
    fetchMock.mockResolvedValue(
      jsonResponse(
        { error: { code: "UNAUTHORIZED", message: "缺少或无效的访问令牌" } },
        401,
      ),
    );

    await expect(api.agents.list()).rejects.toThrow("缺少或无效的访问令牌");

    expect(window.localStorage.getItem("moon.device.token")).toBeNull();
    expect(window.localStorage.getItem("moon.device.info")).toBeNull();
    expect(listener).toHaveBeenCalledTimes(1);
    window.removeEventListener(UNAUTHORIZED_EVENT, listener);
  });

  it("配对请求自身 401 不清令牌也不派发事件", async () => {
    window.localStorage.setItem("moon.device.token", "device-token");
    const listener = vi.fn();
    window.addEventListener(UNAUTHORIZED_EVENT, listener);
    fetchMock.mockResolvedValue(
      jsonResponse(
        { error: { code: "UNAUTHORIZED", message: "配对码无效或已过期" } },
        401,
      ),
    );

    await expect(api.remote.pair("123456", "手机")).rejects.toThrow(
      "配对码无效或已过期",
    );

    expect(window.localStorage.getItem("moon.device.token")).toBe(
      "device-token",
    );
    expect(listener).not.toHaveBeenCalled();
    window.removeEventListener(UNAUTHORIZED_EVENT, listener);
  });
});
