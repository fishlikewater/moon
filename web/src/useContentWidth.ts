import { useCallback, useEffect, useState } from "react";

/**
 * 内容宽度偏好：标准列固定 960px；宽屏按容器比例展开，并限制上限。
 *
 * 偏好只保存在本机浏览器，与主题/语言一致；根元素暴露
 * `--content-width-max`，房间与直聊面板共同消费。
 */

export type ContentWidthMode = "standard" | "wide";

export interface ContentWidthPreference {
  mode: ContentWidthMode;
  /** 宽屏模式下的容器宽度比例；标准模式忽略。 */
  ratio: number;
}

export const CONTENT_WIDTH_STORAGE_KEY = "moon-content-width";
export const CONTENT_WIDTH_CHANGE_EVENT = "moon-content-width-change";
/** 标准列宽度，也是宽屏模式的下限。 */
export const CONTENT_WIDTH_STANDARD_PX = 960;
/** 宽屏模式的上限，避免超宽屏正文过长。 */
export const CONTENT_WIDTH_MAX_PX = 1680;
export const CONTENT_WIDTH_MIN_RATIO = 0.5;
export const CONTENT_WIDTH_MAX_RATIO = 1;
export const CONTENT_WIDTH_DEFAULT_RATIO = 0.7;

export const CONTENT_WIDTH_DEFAULT: ContentWidthPreference = {
  mode: "standard",
  ratio: CONTENT_WIDTH_DEFAULT_RATIO,
};

/** 存储读取的最小接口，避免测试依赖真实 localStorage。 */
type StorageLike = Pick<Storage, "getItem">;

/** 比例限制在 50%–100%，并归一到百分比整数步长。 */
export function clampContentRatio(value: unknown): number {
  const numeric = typeof value === "number" ? value : Number(value);
  if (!Number.isFinite(numeric)) {
    return CONTENT_WIDTH_DEFAULT_RATIO;
  }
  const clamped = Math.min(
    CONTENT_WIDTH_MAX_RATIO,
    Math.max(CONTENT_WIDTH_MIN_RATIO, numeric),
  );
  return Math.round(clamped * 100) / 100;
}

/** 读取持久化偏好；缺失、非法 JSON 或非法字段回退默认。 */
export function readContentWidth(
  storage: StorageLike | null,
): ContentWidthPreference {
  try {
    const raw = storage?.getItem(CONTENT_WIDTH_STORAGE_KEY);
    if (!raw) {
      return CONTENT_WIDTH_DEFAULT;
    }
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) {
      return CONTENT_WIDTH_DEFAULT;
    }
    const record = parsed as { mode?: unknown; ratio?: unknown };
    return {
      mode: record.mode === "wide" ? "wide" : "standard",
      ratio: clampContentRatio(record.ratio),
    };
  } catch {
    return CONTENT_WIDTH_DEFAULT;
  }
}

/** 偏好对应的 CSS 最大宽度；宽屏使用 clamp 保持标准列下限与上限。 */
export function contentWidthMax(preference: ContentWidthPreference): string {
  if (preference.mode === "standard") {
    return `${CONTENT_WIDTH_STANDARD_PX}px`;
  }
  const percent = Math.round(clampContentRatio(preference.ratio) * 100);
  return `clamp(${CONTENT_WIDTH_STANDARD_PX}px, ${percent}%, ${CONTENT_WIDTH_MAX_PX}px)`;
}

/** 写入根元素变量；测试环境无 document 时为空操作。 */
export function applyContentWidth(preference: ContentWidthPreference): void {
  if (typeof document === "undefined") {
    return;
  }
  document.documentElement.style.setProperty(
    "--content-width-max",
    contentWidthMax(preference),
  );
}

/**
 * 持久化偏好并立即应用；通过自定义事件同步同页其它实例。
 * 存储写入失败不阻塞本次应用。
 */
export function writeContentWidth(
  preference: ContentWidthPreference,
): ContentWidthPreference {
  const normalized: ContentWidthPreference = {
    mode: preference.mode === "wide" ? "wide" : "standard",
    ratio: clampContentRatio(preference.ratio),
  };
  try {
    window.localStorage.setItem(
      CONTENT_WIDTH_STORAGE_KEY,
      JSON.stringify(normalized),
    );
  } catch {
    // 隐私模式等场景写入失败时仍按本次选择渲染。
  }
  applyContentWidth(normalized);
  if (typeof window !== "undefined") {
    window.dispatchEvent(new Event(CONTENT_WIDTH_CHANGE_EVENT));
  }
  return normalized;
}

export function useContentWidth(): {
  preference: ContentWidthPreference;
  setMode: (mode: ContentWidthMode) => void;
  setRatio: (ratio: number) => void;
  reset: () => void;
} {
  const [preference, setPreference] = useState<ContentWidthPreference>(() =>
    readContentWidth(typeof window === "undefined" ? null : window.localStorage),
  );

  useEffect(() => {
    applyContentWidth(preference);
  }, [preference]);

  useEffect(() => {
    if (typeof window === "undefined") {
      return;
    }
    const sync = () =>
      setPreference(readContentWidth(window.localStorage));
    window.addEventListener(CONTENT_WIDTH_CHANGE_EVENT, sync);
    return () => window.removeEventListener(CONTENT_WIDTH_CHANGE_EVENT, sync);
  }, []);

  // 副作用不能放进 setState 更新器：严格模式下更新器会被重复调用。
  const setMode = useCallback(
    (mode: ContentWidthMode) => {
      setPreference(writeContentWidth({ ...preference, mode }));
    },
    [preference],
  );

  const setRatio = useCallback(
    (ratio: number) => {
      setPreference(writeContentWidth({ ...preference, ratio }));
    },
    [preference],
  );

  const reset = useCallback(() => {
    setPreference(writeContentWidth(CONTENT_WIDTH_DEFAULT));
  }, []);

  return { preference, setMode, setRatio, reset };
}
