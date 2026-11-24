// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api, fetchAuthorized } from "./client";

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
