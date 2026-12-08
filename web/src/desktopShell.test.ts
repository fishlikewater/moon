import { afterEach, describe, expect, it, vi } from "vitest";
import { isDesktopShell, isMacDesktop } from "./desktopShell";

/**
 * 桌面壳判定行为（node 环境，不依赖 jsdom）。
 *
 * 窗口控制按钮只在 Tauri 初始化脚本注入 `__MOON_API_BASE__` 后渲染，浏览器
 * 开发模式必须判定为非桌面壳。这里用受控 fake window 钉住「必须是字符串」
 * 这一契约：只判断 window 是否存在、或只判断值是否真值，都会在此失败。
 */
describe("isDesktopShell", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("没有 window 全局时返回 false", () => {
    vi.stubGlobal("window", undefined);
    expect(isDesktopShell()).toBe(false);
  });

  it("window.__MOON_API_BASE__ 为字符串时返回 true", () => {
    vi.stubGlobal("window", { __MOON_API_BASE__: "http://127.0.0.1:3000" });
    expect(isDesktopShell()).toBe(true);
  });

  it("__MOON_API_BASE__ 为 undefined 时返回 false", () => {
    vi.stubGlobal("window", { __MOON_API_BASE__: undefined });
    expect(isDesktopShell()).toBe(false);
  });

  it("__MOON_API_BASE__ 为数字时返回 false", () => {
    vi.stubGlobal("window", { __MOON_API_BASE__: 3000 });
    expect(isDesktopShell()).toBe(false);
  });

  it("__MOON_API_BASE__ 为对象时返回 false", () => {
    vi.stubGlobal("window", { __MOON_API_BASE__: {} });
    expect(isDesktopShell()).toBe(false);
  });
});

describe("isMacDesktop", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("桌面壳 + Macintosh UA 时返回 true", () => {
    vi.stubGlobal("window", { __MOON_API_BASE__: "http://127.0.0.1:3000" });
    expect(
      isMacDesktop(
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15",
      ),
    ).toBe(true);
  });

  it("Windows / Linux UA 或浏览器模式返回 false", () => {
    vi.stubGlobal("window", { __MOON_API_BASE__: "http://127.0.0.1:3000" });
    expect(
      isMacDesktop(
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
      ),
    ).toBe(false);
    expect(isMacDesktop("Mozilla/5.0 (X11; Linux x86_64)")).toBe(false);

    vi.stubGlobal("window", {});
    expect(isMacDesktop("Mozilla/5.0 (Macintosh; Intel Mac OS X)")).toBe(
      false,
    );
  });

  it("iPhone / iPad UA 即使含 Mac 关键字也不算 macOS", () => {
    vi.stubGlobal("window", { __MOON_API_BASE__: "http://127.0.0.1:3000" });
    expect(
      isMacDesktop(
        "Mozilla/5.0 (iPad; CPU OS 17_0 like Mac OS X) AppleWebKit/605.1.15",
      ),
    ).toBe(false);
  });

  it("未传 UA 时读取 navigator.userAgent", () => {
    vi.stubGlobal("window", { __MOON_API_BASE__: "http://127.0.0.1:3000" });
    vi.stubGlobal("navigator", {
      userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
    });
    expect(isMacDesktop()).toBe(true);

    vi.stubGlobal("navigator", {
      userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
    });
    expect(isMacDesktop()).toBe(false);
  });
});
