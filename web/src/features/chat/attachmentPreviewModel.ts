/** 附件预览的纯逻辑：类型判定、缩放、翻页与文本截断。 */

export type AttachmentPreviewKind = "image" | "text" | "pdf" | "unsupported";

/** 图片缩放范围与步进；百分比只在展示层换算。 */
export const IMAGE_ZOOM_MIN = 0.5;
export const IMAGE_ZOOM_MAX = 3;
export const IMAGE_ZOOM_STEP = 0.25;

/** 文本预览最多渲染的字符数，避免超大文件拖慢页面。 */
export const MAX_TEXT_PREVIEW_CHARS = 200_000;

/** 按 MIME 判定预览类型；带参数的 MIME 只看分号前的部分。 */
export function previewKindOf(mimeType: string): AttachmentPreviewKind {
  const normalized = mimeType.split(";")[0]?.trim().toLowerCase() ?? "";
  if (normalized.startsWith("image/")) {
    return "image";
  }
  if (normalized === "application/pdf") {
    return "pdf";
  }
  if (
    normalized.startsWith("text/") ||
    normalized === "application/json" ||
    normalized === "application/xml"
  ) {
    return "text";
  }
  return "unsupported";
}

/** 缩放值夹在 50%–300%；非法输入回退 100%。 */
export function clampImageZoom(value: number): number {
  if (!Number.isFinite(value)) {
    return 1;
  }
  const clamped = Math.min(IMAGE_ZOOM_MAX, Math.max(IMAGE_ZOOM_MIN, value));
  return Math.round(clamped * 100) / 100;
}

/** 缩放百分比文本。 */
export function imageZoomPercent(zoom: number): string {
  return `${Math.round(clampImageZoom(zoom) * 100)}%`;
}

/** 循环翻页：越界与负索引都落到列表内，空列表返回 -1。 */
export function nextPreviewIndex(
  current: number,
  delta: number,
  count: number,
): number {
  if (count <= 0) {
    return -1;
  }
  if (count === 1) {
    return 0;
  }
  if (current < 0) {
    return delta > 0 ? 0 : count - 1;
  }
  return (((current + delta) % count) + count) % count;
}

export interface TruncatedPreviewText {
  text: string;
  truncated: boolean;
}

/** 截断文本预览；恰好等于上限不算截断。 */
export function truncatePreviewText(
  text: string,
  max = MAX_TEXT_PREVIEW_CHARS,
): TruncatedPreviewText {
  if (text.length <= max) {
    return { text, truncated: false };
  }
  return { text: text.slice(0, max), truncated: true };
}
