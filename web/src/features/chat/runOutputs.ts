/** 运行产出到消息卡展示数据的纯逻辑。 */

import type {
  MessageAttachment,
  RunChangeFile,
  RunChanges,
} from "@moon/shared";

/** 回复下方最多展示的产出文件数；更多文件在执行详情里查看。 */
export const MAX_RUN_OUTPUT_FILES = 8;

export interface RunOutputView {
  /** 截断后的展示列表。 */
  files: RunChangeFile[];
  /** 过滤后的总数；可能大于 `files.length`。 */
  total: number;
}

/** 可预览产出：仅 A/M 且当前仍存在的文件；不可用或未加载时为空。 */
export function runOutputView(changes: RunChanges | null): RunOutputView {
  const files =
    changes?.availability === "available" ? changes.files : [];
  const previewable = files.filter(
    (file) =>
      (file.status === "A" || file.status === "M") && file.size !== null,
  );
  return {
    files: previewable.slice(0, MAX_RUN_OUTPUT_FILES),
    total: previewable.length,
  };
}

/** 路径最后一段；服务端已统一为 `/` 分隔。 */
export function runOutputName(path: string): string {
  const segments = path.split("/");
  const name = segments[segments.length - 1];
  return name === undefined || name === "" ? path : name;
}

const MIME_BY_EXTENSION: Record<string, string> = {
  avif: "image/avif",
  bmp: "image/bmp",
  gif: "image/gif",
  ico: "image/x-icon",
  jpeg: "image/jpeg",
  jpg: "image/jpeg",
  png: "image/png",
  svg: "image/svg+xml",
  webp: "image/webp",
  pdf: "application/pdf",
  json: "application/json",
  xml: "application/xml",
  html: "text/html",
  htm: "text/html",
  css: "text/css",
  csv: "text/csv",
  md: "text/markdown",
  markdown: "text/markdown",
  yaml: "text/yaml",
  yml: "text/yaml",
  bash: "text/plain",
  c: "text/plain",
  cfg: "text/plain",
  cjs: "text/plain",
  conf: "text/plain",
  cpp: "text/plain",
  env: "text/plain",
  go: "text/plain",
  h: "text/plain",
  hpp: "text/plain",
  ini: "text/plain",
  java: "text/plain",
  js: "text/plain",
  jsx: "text/plain",
  log: "text/plain",
  mjs: "text/plain",
  ps1: "text/plain",
  py: "text/plain",
  rs: "text/plain",
  sh: "text/plain",
  sql: "text/plain",
  toml: "text/plain",
  ts: "text/plain",
  tsx: "text/plain",
  txt: "text/plain",
  zsh: "text/plain",
};

/** 按扩展名推断 MIME；未知类型按二进制处理。 */
export function runOutputMimeType(path: string): string {
  const dot = path.lastIndexOf(".");
  if (dot < 0 || dot === path.length - 1) {
    return "application/octet-stream";
  }
  const extension = path.slice(dot + 1).toLowerCase();
  return MIME_BY_EXTENSION[extension] ?? "application/octet-stream";
}

/** 产出文件转成预览浮层使用的附件形状；id 从 1 递增。 */
export function runOutputAttachments(
  files: readonly RunChangeFile[],
): MessageAttachment[] {
  return files.map((file, index) => ({
    id: index + 1,
    name: runOutputName(file.path),
    mimeType: runOutputMimeType(file.path),
    size: file.size ?? 0,
    createdAt: 0,
  }));
}
