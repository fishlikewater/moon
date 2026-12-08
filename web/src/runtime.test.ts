// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  DEVICE_INFO_KEY,
  DEVICE_TOKEN_KEY,
  apiToken,
  apiUrl,
  clearDeviceToken,
  deviceInfo,
  deviceScope,
  deviceToken,
  setDeviceSession,
  setDeviceToken,
} from "./runtime";

beforeEach(() => {
  window.localStorage.clear();
  window.sessionStorage.clear();
});

afterEach(() => {
  delete window.__MOON_API_TOKEN__;
  delete window.__MOON_API_BASE__;
  window.localStorage.clear();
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
  it("配对保存后持久化到 localStorage，重开浏览器仍可读取", () => {
    setDeviceSession("device-token", { name: "手机", scope: "operable" });
    expect(window.localStorage.getItem(DEVICE_TOKEN_KEY)).toBe("device-token");
    expect(window.localStorage.getItem(DEVICE_INFO_KEY)).not.toBeNull();
    expect(deviceToken()).toBe("device-token");
    expect(apiToken()).toBe("device-token");
  });

  it("兼容入口 setDeviceToken 同样写入 localStorage", () => {
    setDeviceToken("device-token");
    expect(window.localStorage.getItem(DEVICE_TOKEN_KEY)).toBe("device-token");
    expect(deviceToken()).toBe("device-token");
  });

  it("旧 sessionStorage 令牌读取后迁移到 localStorage", () => {
    window.sessionStorage.setItem(DEVICE_TOKEN_KEY, "legacy-token");

    expect(deviceToken()).toBe("legacy-token");
    expect(window.localStorage.getItem(DEVICE_TOKEN_KEY)).toBe("legacy-token");
    expect(window.sessionStorage.getItem(DEVICE_TOKEN_KEY)).toBeNull();
  });

  it("localStorage 写入失败时退回当前标签页", () => {
    const spy = vi
      .spyOn(Storage.prototype, "setItem")
      .mockImplementationOnce(() => {
        throw new Error("quota");
      });
    try {
      setDeviceSession("device-token", { name: "手机", scope: "operable" });
    } finally {
      spy.mockRestore();
    }
    expect(window.sessionStorage.getItem(DEVICE_TOKEN_KEY)).toBe("device-token");
    expect(deviceToken()).toBe("device-token");
  });

  it("桌面注入的本机令牌优先于设备令牌", () => {
    setDeviceToken("device-token");
    window.__MOON_API_TOKEN__ = "host-token";
    expect(apiToken()).toBe("host-token");
  });

  it("清除后不再提供令牌并清空摘要", () => {
    setDeviceSession("device-token", { name: "手机", scope: "operable" });
    clearDeviceToken();
    expect(deviceToken()).toBeNull();
    expect(apiToken()).toBeNull();
    expect(deviceInfo()).toBeNull();
    expect(window.localStorage.getItem(DEVICE_TOKEN_KEY)).toBeNull();
    expect(window.localStorage.getItem(DEVICE_INFO_KEY)).toBeNull();
  });

  it("空白值按未配对处理", () => {
    window.localStorage.setItem(DEVICE_TOKEN_KEY, "   ");
    expect(deviceToken()).toBeNull();
  });
});

describe("设备摘要", () => {
  it("配对后保存名称、权限与时间", () => {
    setDeviceSession("device-token", { name: "客厅平板", scope: "read_only" });

    const info = deviceInfo();
    expect(info?.name).toBe("客厅平板");
    expect(info?.scope).toBe("read_only");
    expect(typeof info?.pairedAt).toBe("number");
    expect(deviceScope()).toBe("read_only");
  });

  it("非法 JSON 或非法权限返回 null", () => {
    window.localStorage.setItem(DEVICE_INFO_KEY, "{bad");
    expect(deviceInfo()).toBeNull();
    expect(deviceScope()).toBeNull();

    window.localStorage.setItem(
      DEVICE_INFO_KEY,
      JSON.stringify({ name: "手机", scope: "root", pairedAt: 1 }),
    );
    expect(deviceInfo()).toBeNull();
  });

  it("没有摘要时权限为 null，不限制本机 UI", () => {
    expect(deviceInfo()).toBeNull();
    expect(deviceScope()).toBeNull();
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
