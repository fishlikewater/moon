// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  CONTENT_WIDTH_CHANGE_EVENT,
  CONTENT_WIDTH_DEFAULT,
  CONTENT_WIDTH_STORAGE_KEY,
  contentWidthMax,
  readContentWidth,
  useContentWidth,
  writeContentWidth,
} from "./useContentWidth";

function maxWidth(): string {
  return document.documentElement.style.getPropertyValue("--content-width-max");
}

beforeEach(() => {
  window.localStorage.clear();
  document.documentElement.style.removeProperty("--content-width-max");
});

afterEach(() => {
  cleanup();
});

describe("内容宽度偏好", () => {
  it("默认标准列 960px", () => {
    expect(readContentWidth(window.localStorage)).toEqual(CONTENT_WIDTH_DEFAULT);
    expect(readContentWidth(null)).toEqual(CONTENT_WIDTH_DEFAULT);
    expect(contentWidthMax(CONTENT_WIDTH_DEFAULT)).toBe("960px");
  });

  it("非法 JSON 回退默认，越界比例夹到 50%–100%", () => {
    window.localStorage.setItem(CONTENT_WIDTH_STORAGE_KEY, "not-json");
    expect(readContentWidth(window.localStorage)).toEqual(CONTENT_WIDTH_DEFAULT);

    window.localStorage.setItem(
      CONTENT_WIDTH_STORAGE_KEY,
      JSON.stringify({ mode: "wide", ratio: 3 }),
    );
    expect(readContentWidth(window.localStorage)).toEqual({
      mode: "wide",
      ratio: 1,
    });

    window.localStorage.setItem(
      CONTENT_WIDTH_STORAGE_KEY,
      JSON.stringify({ mode: "wide", ratio: 0.1 }),
    );
    expect(readContentWidth(window.localStorage)).toEqual({
      mode: "wide",
      ratio: 0.5,
    });

    window.localStorage.setItem(
      CONTENT_WIDTH_STORAGE_KEY,
      JSON.stringify({ mode: "unknown", ratio: 0.8 }),
    );
    expect(readContentWidth(window.localStorage)).toEqual({
      mode: "standard",
      ratio: 0.8,
    });
  });

  it("写入宽屏模式持久化并设置根变量", () => {
    const listener = vi.fn();
    window.addEventListener(CONTENT_WIDTH_CHANGE_EVENT, listener);

    const next = writeContentWidth({ mode: "wide", ratio: 0.8 });
    expect(next).toEqual({ mode: "wide", ratio: 0.8 });
    expect(
      JSON.parse(window.localStorage.getItem(CONTENT_WIDTH_STORAGE_KEY) ?? "null"),
    ).toEqual(next);
    expect(maxWidth()).toBe("clamp(960px, 80%, 1680px)");
    expect(listener).toHaveBeenCalledTimes(1);

    window.removeEventListener(CONTENT_WIDTH_CHANGE_EVENT, listener);
  });

  it("hook 切换模式、调整比例与恢复标准列", () => {
    const { result } = renderHook(() => useContentWidth());
    expect(result.current.preference).toEqual(CONTENT_WIDTH_DEFAULT);

    act(() => result.current.setMode("wide"));
    expect(result.current.preference.mode).toBe("wide");
    expect(maxWidth()).toBe("clamp(960px, 70%, 1680px)");

    act(() => result.current.setRatio(0.85));
    expect(result.current.preference.ratio).toBe(0.85);
    expect(maxWidth()).toBe("clamp(960px, 85%, 1680px)");

    act(() => result.current.reset());
    expect(result.current.preference).toEqual(CONTENT_WIDTH_DEFAULT);
    expect(maxWidth()).toBe("960px");
  });

  it("外部写入通过事件同步到 hook", () => {
    const { result } = renderHook(() => useContentWidth());

    act(() => {
      writeContentWidth({ mode: "wide", ratio: 0.9 });
    });

    expect(result.current.preference).toEqual({ mode: "wide", ratio: 0.9 });
    expect(maxWidth()).toBe("clamp(960px, 90%, 1680px)");
  });
});
