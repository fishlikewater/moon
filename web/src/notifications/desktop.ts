import { isDesktopShell } from "../desktopShell";

/**
 * 桌面通知：桌面端走 Tauri notification 插件，浏览器预览降级为 Web Notification。
 *
 * 插件缺失、权限拒绝或环境不支持时静默返回，不影响页面与应用内 toast。
 */
export async function showDesktopNotification(
  title: string,
  body: string,
): Promise<void> {
  try {
    if (isDesktopShell()) {
      const {
        isPermissionGranted,
        requestPermission,
        sendNotification,
      } = await import("@tauri-apps/plugin-notification");
      let granted = await isPermissionGranted();
      if (!granted) {
        granted = (await requestPermission()) === "granted";
      }
      if (granted) {
        sendNotification({ title, body });
      }
      return;
    }

    if (typeof window === "undefined" || !("Notification" in window)) {
      return;
    }
    if (Notification.permission === "granted") {
      new Notification(title, { body });
      return;
    }
    if (Notification.permission === "default") {
      const permission = await Notification.requestPermission();
      if (permission === "granted") {
        new Notification(title, { body });
      }
    }
  } catch {
    // 通知失败不阻断页面。
  }
}
