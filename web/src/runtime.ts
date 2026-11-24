/**
 * 运行时 API 地址与访问令牌解析。
 *
 * 浏览器开发由 Vite 代理（base 为空，请求走相对路径）；桌面端由 Rust
 * 初始化脚本注入 `window.__MOON_API_BASE__` 与 `window.__MOON_API_TOKEN__`，
 * 前者指向同进程启动的本机 HTTP 服务，后者是本机访问令牌。
 */
declare global {
  interface Window {
    __MOON_API_BASE__?: string;
    __MOON_API_TOKEN__?: string;
  }
}

/**
 * 本机访问令牌；未注入或为空白时返回 null。
 *
 * 令牌只从页面全局读取，不写入本地存储，也不进入 React 状态。
 */
export function apiToken(): string | null {
  const raw = window.__MOON_API_TOKEN__;
  if (typeof raw !== "string") {
    return null;
  }
  const trimmed = raw.trim();
  return trimmed === "" ? null : trimmed;
}

/** 规范化 base：去掉尾部斜杠；非 http(s) 值按空处理，避免拼出非法地址。 */
export function apiBase(): string {
  const raw = window.__MOON_API_BASE__;
  if (typeof raw !== "string") {
    return "";
  }
  const trimmed = raw.trim().replace(/\/+$/, "");
  if (trimmed === "") {
    return "";
  }
  return /^https?:\/\//i.test(trimmed) ? trimmed : "";
}

/** HTTP API 地址：base 为空时保持相对路径；已解析的绝对地址原样返回。 */
export function apiUrl(path: string): string {
  // 附件与下载地址本身就是本函数的产物；桌面端注入 base 后它们是绝对地址，
  // 再次拼接会得到 base + base + path，请求必然 404。
  if (/^https?:\/\//i.test(path)) {
    return path;
  }
  const base = apiBase();
  return base === "" ? path : `${base}${path.startsWith("/") ? path : `/${path}`}`;
}

/** WebSocket 地址：有 base 时沿用其 host 与协议，否则使用当前页面地址。 */
export function websocketUrl(path: string): string {
  const base = apiBase();
  if (base === "") {
    const protocol = window.location.protocol === "https:" ? "wss" : "ws";
    return `${protocol}://${window.location.host}${path}`;
  }
  try {
    const url = new URL(base);
    const protocol = url.protocol === "https:" ? "wss" : "ws";
    return `${protocol}://${url.host}${path}`;
  } catch {
    const protocol = window.location.protocol === "https:" ? "wss" : "ws";
    return `${protocol}://${window.location.host}${path}`;
  }
}
