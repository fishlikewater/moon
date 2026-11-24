/**
 * 运行时 API 地址与访问令牌解析。
 *
 * 浏览器开发由 Vite 代理（base 为空，请求走相对路径）；桌面端由 Rust
 * 初始化脚本注入 `window.__MOON_API_BASE__` 与 `window.__MOON_API_TOKEN__`，
 * 前者指向同进程启动的本机 HTTP 服务，后者是本机访问令牌。
 *
 * 远程浏览器没有初始化脚本，配对成功后拿到设备令牌，只保存在当前标签页的
 * sessionStorage：关闭标签页即失效，不写入 localStorage。
 */
declare global {
  interface Window {
    __MOON_API_BASE__?: string;
    __MOON_API_TOKEN__?: string;
  }
}

/** sessionStorage 中设备令牌的键。 */
export const DEVICE_TOKEN_KEY = "moon.device.token";

/**
 * 本机或设备访问令牌；未注入或为空白时返回 null。
 *
 * 令牌只从页面全局与 sessionStorage 读取，不进入 React 状态。
 */
export function apiToken(): string | null {
  const raw = window.__MOON_API_TOKEN__;
  if (typeof raw === "string") {
    const trimmed = raw.trim();
    if (trimmed !== "") {
      return trimmed;
    }
  }
  return deviceToken();
}

/** 当前标签页的远程设备令牌。 */
export function deviceToken(): string | null {
  try {
    const raw = window.sessionStorage.getItem(DEVICE_TOKEN_KEY);
    if (raw === null) {
      return null;
    }
    const trimmed = raw.trim();
    return trimmed === "" ? null : trimmed;
  } catch {
    // 隐私模式等场景 sessionStorage 不可用，按未配对处理。
    return null;
  }
}

/** 保存设备令牌；只写入当前标签页。 */
export function setDeviceToken(token: string): void {
  window.sessionStorage.setItem(DEVICE_TOKEN_KEY, token);
}

/** 清除设备令牌；令牌失效或用户主动解除配对时调用。 */
export function clearDeviceToken(): void {
  try {
    window.sessionStorage.removeItem(DEVICE_TOKEN_KEY);
  } catch {
    // 无 sessionStorage 时无需清理。
  }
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
