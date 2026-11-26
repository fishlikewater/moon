// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  LOCALE_STORAGE_KEY,
  applyLocaleToDocument,
  locale,
  readLocale,
  setLocale,
  t,
} from "./index";

const noReload = () => {};

beforeEach(() => {
  window.localStorage.clear();
  setLocale("zh", { reload: noReload });
});

afterEach(() => {
  window.localStorage.clear();
  setLocale("zh", { reload: noReload });
});

describe("i18n 运行时", () => {
  it("中文模式返回源码并按顺序替换占位符", () => {
    expect(t("共 {0} 个房间", 2)).toBe("共 2 个房间");
    expect(t("共 {0} 个房间")).toBe("共 {0} 个房间");
  });

  it("英文模式查目录并替换参数", () => {
    setLocale("en", { reload: noReload });
    expect(t("共 {0} 个房间", 2)).toBe("2 room(s) total");
    expect(t("设置")).toBe("Settings");
  });

  it("英文目录缺失时回退中文键", () => {
    setLocale("en", { reload: noReload });
    expect(t("未翻译的文案")).toBe("未翻译的文案");
  });

  it("非法存储值按中文处理", () => {
    window.localStorage.setItem(LOCALE_STORAGE_KEY, "fr");
    expect(readLocale()).toBe("zh");
  });

  it("setLocale 持久化并调用注入的 reload", () => {
    const reload = vi.fn();
    setLocale("en", { reload });
    expect(window.localStorage.getItem(LOCALE_STORAGE_KEY)).toBe("en");
    expect(locale()).toBe("en");
    expect(reload).toHaveBeenCalledTimes(1);
  });

  it("按语言同步文档标题与 lang", () => {
    applyLocaleToDocument();
    expect(document.documentElement.lang).toBe("zh-CN");
    expect(document.title).toBe("Moon 开发工作台");

    setLocale("en", { reload: noReload });
    applyLocaleToDocument();
    expect(document.documentElement.lang).toBe("en");
    expect(document.title).toBe("Moon developer workbench");
  });
});
