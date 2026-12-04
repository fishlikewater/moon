import { useCallback, useEffect, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import type {
  AppSettings,
  NotificationItem,
  NotificationKind,
} from "@moon/shared";
import { api } from "./api/client";
import type { ToastItem } from "./components/ToastHost";
import { showDesktopNotification } from "./notifications/desktop";

const POLL_INTERVAL_MS = 15_000;
const MAX_TOASTS = 3;
/** 设置页保存成功后广播，通知 hook 据此重读开关。 */
export const SETTINGS_CHANGED_EVENT = "moon:settings-changed";

const KIND_TITLES: Record<NotificationKind, string> = {
  run_finished: "运行成功结束",
  run_failed: "运行失败",
  needs_you: "需要你",
};

function isEnabled(
  settings: AppSettings | null,
  kind: NotificationKind,
): boolean {
  if (settings === null) {
    return true;
  }
  switch (kind) {
    case "run_finished":
      return settings.notifyRunFinished;
    case "run_failed":
      return settings.notifyRunFailed;
    case "needs_you":
      return settings.notifyNeedsYou;
  }
}

/**
 * 跨房间通知轮询：按类型开关过滤后入 toast 队列，桌面端同时发系统通知。
 *
 * 水位初值取挂载时间，避免把历史事件重新提示；同一 key 只提示一次。
 */
export function useNotifications() {
  const navigate = useNavigate();
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const sinceRef = useRef(Date.now());
  const notifiedRef = useRef<Set<string>>(new Set());
  const settingsRef = useRef<AppSettings | null>(null);
  const pollingRef = useRef(false);

  const dismissToast = useCallback((key: string) => {
    setToasts((current) => current.filter((toast) => toast.key !== key));
  }, []);

  const openToast = useCallback(
    (toast: ToastItem) => {
      setToasts((current) =>
        current.filter((item) => item.key !== toast.key),
      );
      navigate(`/rooms/${toast.roomId}`);
    },
    [navigate],
  );

  const loadSettings = useCallback(async () => {
    try {
      settingsRef.current = (await api.settings.get()).settings;
    } catch {
      // 设置读取失败沿用上一次值；首次失败按全部开启处理。
    }
  }, []);

  const poll = useCallback(async () => {
    if (pollingRef.current) {
      return;
    }
    pollingRef.current = true;
    try {
      const response = await api.notifications.list(sinceRef.current);
      const reminders: NotificationItem[] = [];
      for (const item of response.items) {
        if (notifiedRef.current.has(item.key)) {
          continue;
        }
        notifiedRef.current.add(item.key);
        if (isEnabled(settingsRef.current, item.kind)) {
          reminders.push(item);
        }
      }
      if (reminders.length > 0) {
        const next = reminders.map((item) => ({
          key: item.key,
          kind: item.kind,
          title: KIND_TITLES[item.kind],
          roomId: item.roomId,
          roomName: item.roomName,
        }));
        setToasts((current) => [...current, ...next].slice(-MAX_TOASTS));
        if (settingsRef.current?.notifyDesktopEnabled !== false) {
          for (const item of reminders) {
            void showDesktopNotification(
              KIND_TITLES[item.kind],
              item.roomName,
            );
          }
        }
      }
      if (response.latestAt > sinceRef.current) {
        sinceRef.current = response.latestAt;
      }
    } catch {
      // 轮询失败静默保留旧水位，下一次继续。
    } finally {
      pollingRef.current = false;
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    // 先读设置再轮询，避免首次提示忽略已关闭的开关。
    void loadSettings().finally(() => {
      if (!cancelled) {
        void poll();
      }
    });
    const timer = window.setInterval(() => {
      if (!cancelled) {
        void poll();
      }
    }, POLL_INTERVAL_MS);
    const onSettingsChanged = () => {
      void loadSettings();
    };
    window.addEventListener(SETTINGS_CHANGED_EVENT, onSettingsChanged);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
      window.removeEventListener(SETTINGS_CHANGED_EVENT, onSettingsChanged);
    };
  }, [loadSettings, poll]);

  return { toasts, dismissToast, openToast };
}
