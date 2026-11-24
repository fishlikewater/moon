// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import {
  DEVICE_TOKEN_KEY,
  apiToken,
  apiUrl,
  clearDeviceToken,
  deviceToken,
  setDeviceToken,
} from "./runtime";

beforeEach(() => {
  window.sessionStorage.clear();
});

afterEach(() => {
  delete window.__MOON_API_TOKEN__;
  delete window.__MOON_API_BASE__;
  window.sessionStorage.clear();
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

describe("设备令牌", () => {
  it("只从 sessionStorage 读取，不写 localStorage", () => {
    setDeviceToken("device-token");
    expect(deviceToken()).toBe("device-token");
    expect(apiToken()).toBe("device-token");
    expect(window.localStorage.getItem(DEVICE_TOKEN_KEY)).toBeNull();
  });

  it("桌面注入的本机令牌优先于设备令牌", () => {
    setDeviceToken("device-token");
    window.__MOON_API_TOKEN__ = "host-token";
    expect(apiToken()).toBe("host-token");
  });

  it("清除后不再提供令牌", () => {
    setDeviceToken("device-token");
    clearDeviceToken();
    expect(deviceToken()).toBeNull();
    expect(apiToken()).toBeNull();
  });

  it("空白值按未配对处理", () => {
    window.sessionStorage.setItem(DEVICE_TOKEN_KEY, "   ");
    expect(deviceToken()).toBeNull();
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
