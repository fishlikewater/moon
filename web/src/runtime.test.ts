// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { apiToken, apiUrl } from "./runtime";

afterEach(() => {
  delete window.__MOON_API_TOKEN__;
  delete window.__MOON_API_BASE__;
});

describe("apiToken", () => {
  it("未注入令牌时返回 null", () => {
    expect(apiToken()).toBeNull();
  });

  it("空白串视为没有令牌", () => {
    window.__MOON_API_TOKEN__ = "   ";
    expect(apiToken()).toBeNull();
  });

  it("返回去空白后的令牌", () => {
    window.__MOON_API_TOKEN__ = "  abc123  ";
    expect(apiToken()).toBe("abc123");
  });
});

describe("apiUrl", () => {
  it("已解析的绝对地址原样返回，不再拼接注入的 base", () => {
    // 桌面端的附件与下载地址本身就是 apiUrl 的结果；再解析一次会得到
    // http://host/http://host/api/...，请求必然 404。
    window.__MOON_API_BASE__ = "http://127.0.0.1:39001";

    expect(apiUrl("http://127.0.0.1:39001/api/attachments/7")).toBe(
      "http://127.0.0.1:39001/api/attachments/7",
    );
    expect(apiUrl("/api/attachments/7")).toBe(
      "http://127.0.0.1:39001/api/attachments/7",
    );
  });

  it("没有 base 时保持相对路径", () => {
    expect(apiUrl("/api/agents")).toBe("/api/agents");
  });
});
