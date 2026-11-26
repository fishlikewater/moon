import messages from "./messages.en.json";

export type Locale = "zh" | "en";

/** 语言偏好的 localStorage 键；与主题偏好并列，仅保存在本机浏览器。 */
export const LOCALE_STORAGE_KEY = "moon.locale";

let cachedLocale: Locale | null = null;

function browserStorage(): Storage | null {
  if (typeof window === "undefined") {
    return null;
  }
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

/** 读取持久化语言；缺失或非法值按中文处理。 */
export function readLocale(): Locale {
  try {
    return browserStorage()?.getItem(LOCALE_STORAGE_KEY) === "en" ? "en" : "zh";
  } catch {
    return "zh";
  }
}

/** 当前语言；模块加载后缓存，切换由整页 reload 重新求值。 */
export function locale(): Locale {
  if (cachedLocale === null) {
    cachedLocale = readLocale();
  }
  return cachedLocale;
}

/**
 * 写入语言偏好并触发重新加载。
 *
 * 重新加载而不是原地重渲染，是因为模块级标签常量在 import 时求值；
 * 整页 reload 让它们按新语言重新计算。测试可注入 `reload` 避免导航。
 */
export function setLocale(
  next: Locale,
  options: { reload?: () => void } = {},
): void {
  cachedLocale = next;
  try {
    browserStorage()?.setItem(LOCALE_STORAGE_KEY, next);
  } catch {
    // 隐私模式等场景写入失败时仍按本次选择渲染。
  }
  const reload =
    options.reload ??
    (() => {
      if (typeof window !== "undefined") {
        window.location.reload();
      }
    });
  reload();
}

/**
 * 翻译中文源码键。
 *
 * 中文是源码事实来源；英文目录缺失时回退中文。`{0}` 等占位符按参数
 * 顺序替换，参数缺失时保留原占位符，便于暴露未传参的调用。
 */
export function t(key: string, ...values: Array<string | number>): string {
  const template = locale() === "en" ? messages[key as keyof typeof messages] ?? key : key;
  return template.replace(/\{(\d+)\}/g, (match, index: string) => {
    const value = values[Number(index)];
    return value === undefined ? match : String(value);
  });
}

const DOCUMENT_TITLES: Record<Locale, string> = {
  zh: "Moon 开发工作台",
  en: "Moon developer workbench",
};

/** 同步浏览器标签标题与语言标记，首屏渲染前调用。 */
export function applyLocaleToDocument(): void {
  if (typeof document === "undefined") {
    return;
  }
  const current = locale();
  document.documentElement.lang = current === "en" ? "en" : "zh-CN";
  document.title = DOCUMENT_TITLES[current];
}
