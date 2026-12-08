/**
 * 桌面壳判定。
 *
 * 桌面端由 Rust 初始化脚本注入 `window.__MOON_API_BASE__`（本机 HTTP 地址），
 * 浏览器开发模式没有该值。窗口控制按钮只应在桌面壳内渲染。
 */
export function isDesktopShell(): boolean {
  return (
    typeof window !== "undefined" &&
    typeof window.__MOON_API_BASE__ === "string"
  );
}

/**
 * macOS 桌面壳判定。
 *
 * 窗口控制按平台切换外观：macOS 使用左上角红黄绿交通灯，Windows / Linux
 * 保持右侧最小化/最大化/关闭。桌面壳内 UA 稳定，不引入 Tauri OS 插件依赖；
 * iPhone/iPad 的 UA 也含 Mac 关键字，必须显式排除。
 */
export function isMacDesktop(userAgent?: string): boolean {
  if (!isDesktopShell()) {
    return false;
  }
  const ua =
    userAgent ??
    (typeof navigator === "undefined" ? "" : navigator.userAgent);
  if (/iPhone|iPad|iPod/i.test(ua)) {
    return false;
  }
  return /Macintosh|Mac OS X/i.test(ua);
}
