import { describe, expect, it } from "vitest";
import {
  IMAGE_ZOOM_MAX,
  IMAGE_ZOOM_MIN,
  MAX_TEXT_PREVIEW_CHARS,
  clampImageZoom,
  imageZoomPercent,
  nextPreviewIndex,
  previewKindOf,
  truncatePreviewText,
} from "./attachmentPreviewModel";

describe("previewKindOf", () => {
  it("识别图片、PDF、文本与未知类型", () => {
    expect(previewKindOf("image/png")).toBe("image");
    expect(previewKindOf("IMAGE/JPEG")).toBe("image");
    expect(previewKindOf("application/pdf")).toBe("pdf");
    expect(previewKindOf("text/plain")).toBe("text");
    expect(previewKindOf("text/markdown; charset=utf-8")).toBe("text");
    expect(previewKindOf("application/json")).toBe("text");
    expect(previewKindOf("application/xml")).toBe("text");
    expect(previewKindOf("application/zip")).toBe("unsupported");
    expect(previewKindOf("")).toBe("unsupported");
  });
});

describe("clampImageZoom", () => {
  it("夹在 50%–300% 并保留合法值", () => {
    expect(clampImageZoom(0.1)).toBe(IMAGE_ZOOM_MIN);
    expect(clampImageZoom(5)).toBe(IMAGE_ZOOM_MAX);
    expect(clampImageZoom(1.25)).toBe(1.25);
    expect(clampImageZoom(1.333)).toBe(1.33);
  });

  it("非法输入回退 100%", () => {
    expect(clampImageZoom(Number.NaN)).toBe(1);
    expect(clampImageZoom(Number.POSITIVE_INFINITY)).toBe(1);
  });

  it("百分比文本取自夹取后的值", () => {
    expect(imageZoomPercent(1)).toBe("100%");
    expect(imageZoomPercent(1.25)).toBe("125%");
    expect(imageZoomPercent(9)).toBe("300%");
  });
});

describe("nextPreviewIndex", () => {
  it("正向与反向循环", () => {
    expect(nextPreviewIndex(0, 1, 3)).toBe(1);
    expect(nextPreviewIndex(2, 1, 3)).toBe(0);
    expect(nextPreviewIndex(0, -1, 3)).toBe(2);
    expect(nextPreviewIndex(-1, 1, 3)).toBe(0);
    expect(nextPreviewIndex(-1, -1, 3)).toBe(2);
  });

  it("单附件固定为 0，空列表为 -1", () => {
    expect(nextPreviewIndex(0, 1, 1)).toBe(0);
    expect(nextPreviewIndex(0, -1, 1)).toBe(0);
    expect(nextPreviewIndex(0, 1, 0)).toBe(-1);
  });
});

describe("truncatePreviewText", () => {
  it("未超过上限时原样返回", () => {
    expect(truncatePreviewText("abc", 3)).toEqual({
      text: "abc",
      truncated: false,
    });
  });

  it("超过上限时截断并标记", () => {
    expect(truncatePreviewText("abcd", 3)).toEqual({
      text: "abc",
      truncated: true,
    });
  });

  it("默认上限为 200,000 字符", () => {
    expect(MAX_TEXT_PREVIEW_CHARS).toBe(200_000);
    const text = "x".repeat(MAX_TEXT_PREVIEW_CHARS + 1);
    const result = truncatePreviewText(text);
    expect(result.truncated).toBe(true);
    expect(result.text).toHaveLength(MAX_TEXT_PREVIEW_CHARS);
  });
});
