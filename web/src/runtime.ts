/**
 * 运行时 API 地址与访问令牌解析。
 *
 * 浏览器开发由 Vite 代理（base 为空，请求走相对路径）；桌面端由 Rust
 * 初始化脚本注入 `window.__MOON_API_BASE__` 与 `window.__MOON_API_TOKEN__`，
 * 前者指向同进程启动的本机 HTTP 服务，后者是本机访问令牌。
 *
 * 远程浏览器没有初始化脚本，配对成功后拿到设备令牌并持久化到
 * localStorage：刷新或重开浏览器仍保持登录，直到主动退出或设备被撤销。
 * localStorage 不可用（隐私模式等）时退回当前标签页 sessionStorage。
 */
import type { RemoteScope } from "@moon/shared";

declare global {
  interface Window {
    __MOON_API_BASE__?: string;
    __MOON_API_TOKEN__?: string;
  }
}

/** 设备令牌的存储键；localStorage 为主，sessionStorage 兼容旧标签页。 */
export const DEVICE_TOKEN_KEY = "moon.device.token";

/** 设备摘要的存储键；只保存名称、权限与配对时间。 */
export const DEVICE_INFO_KEY = "moon.device.info";

/** 持久化的设备身份摘要。 */
export interface DeviceSessionInfo {
  name: string;
  scope: RemoteScope;
  pairedAt: number;
}

function readStorage(kind: "local" | "session", key: string): string | null {
  try {
    const storage =
      kind === "local" ? window.localStorage : window.sessionStorage;
    return storage.getItem(key);
  } catch {
    // 隐私模式等场景 storage 不可用，按未配对处理。
    return null;
  }
}

function writeStorage(
  kind: "local" | "session",
  key: string,
  value: string,
): boolean {
  try {
    const storage =
      kind === "local" ? window.localStorage : window.sessionStorage;
    storage.setItem(key, value);
    return true;
  } catch {
    return false;
  }
}

function removeStorage(kind: "local" | "session", key: string): void {
  try {
    const storage =
      kind === "local" ? window.localStorage : window.sessionStorage;
    storage.removeItem(key);
  } catch {
    // 存储不可用时无需清理。
  }
}

function normalizeToken(raw: string | null): string | null {
  if (raw === null) {
    return null;
  }
  const trimmed = raw.trim();
  return trimmed === "" ? null : trimmed;
}

/**
 * 本机或设备访问令牌；未注入或为空白时返回 null。
 *
 * 令牌只从页面全局与 storage 读取，不进入 React 状态。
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

/** 远程设备令牌；优先持久存储，旧标签页令牌读取后自动迁移。 */
export function deviceToken(): string | null {
  const persisted = normalizeToken(readStorage("local", DEVICE_TOKEN_KEY));
  if (persisted !== null) {
    return persisted;
  }

  const legacy = normalizeToken(readStorage("session", DEVICE_TOKEN_KEY));
  if (legacy === null) {
    return null;
  }
  // 旧版只写当前标签页；读取时迁移到持久存储，写入失败则保留原值兜底。
  if (writeStorage("local", DEVICE_TOKEN_KEY, legacy)) {
    removeStorage("session", DEVICE_TOKEN_KEY);
  }
  return legacy;
}

/** 保存设备令牌与摘要；localStorage 不可用时退回当前标签页。 */
export function setDeviceSession(
  token: string,
  device: { name: string; scope: RemoteScope },
): void {
  const normalized = normalizeToken(token);
  if (normalized === null) {
    return;
  }
  if (writeStorage("local", DEVICE_TOKEN_KEY, normalized)) {
    const info: DeviceSessionInfo = {
      name: device.name,
      scope: device.scope,
      pairedAt: Date.now(),
    };
    writeStorage("local", DEVICE_INFO_KEY, JSON.stringify(info));
    removeStorage("session", DEVICE_TOKEN_KEY);
    return;
  }
  writeStorage("session", DEVICE_TOKEN_KEY, normalized);
}

/** 只保存令牌的兼容入口；新代码使用 {@link setDeviceSession}。 */
export function setDeviceToken(token: string): void {
  const normalized = normalizeToken(token);
  if (normalized === null) {
    return;
  }
  if (!writeStorage("local", DEVICE_TOKEN_KEY, normalized)) {
    writeStorage("session", DEVICE_TOKEN_KEY, normalized);
  }
}

/** 设备摘要；缺失、非法或解析失败时返回 null。 */
export function deviceInfo(): DeviceSessionInfo | null {
  const raw = readStorage("local", DEVICE_INFO_KEY);
  if (raw === null) {
    return null;
  }
  try {
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) {
      return null;
    }
    const candidate = parsed as {
      name?: unknown;
      scope?: unknown;
      pairedAt?: unknown;
    };
    const scope = candidate.scope;
    if (
      typeof candidate.name !== "string" ||
      typeof candidate.pairedAt !== "number" ||
      (scope !== "read_only" && scope !== "operable" && scope !== "full")
    ) {
      return null;
    }
    return { name: candidate.name, scope, pairedAt: candidate.pairedAt };
  } catch {
    return null;
  }
}

/** 当前设备权限；本机与摘要缺失时返回 null（不限制 UI，服务端兜底）。 */
export function deviceScope(): RemoteScope | null {
  return deviceInfo()?.scope ?? null;
}

/** 清除设备令牌与摘要；令牌失效或用户主动解除配对时调用。 */
export function clearDeviceToken(): void {
  removeStorage("local", DEVICE_TOKEN_KEY);
  removeStorage("local", DEVICE_INFO_KEY);
  removeStorage("session", DEVICE_TOKEN_KEY);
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
