import { useEffect } from "react";
import type { NotificationKind } from "@moon/shared";

export interface ToastItem {
  key: string;
  kind: NotificationKind;
  title: string;
  roomId: number;
  roomName: string;
}

interface ToastHostProps {
  toasts: ToastItem[];
  onDismiss: (key: string) => void;
  onOpen: (toast: ToastItem) => void;
}

/** 应用内通知：最多保留 3 条，单条 4 秒后自动消失。 */
export function ToastHost({ toasts, onDismiss, onOpen }: ToastHostProps) {
  if (toasts.length === 0) {
    return null;
  }
  return (
    <div className="toast-host" aria-live="polite">
      {toasts.map((toast) => (
        <Toast
          key={toast.key}
          toast={toast}
          onDismiss={onDismiss}
          onOpen={onOpen}
        />
      ))}
    </div>
  );
}

interface ToastProps {
  toast: ToastItem;
  onDismiss: (key: string) => void;
  onOpen: (toast: ToastItem) => void;
}

function Toast({ toast, onDismiss, onOpen }: ToastProps) {
  useEffect(() => {
    const timer = window.setTimeout(() => onDismiss(toast.key), 4_000);
    return () => window.clearTimeout(timer);
  }, [toast.key, onDismiss]);

  return (
    <div className={`toast toast-${toast.kind}`}>
      <button
        type="button"
        className="toast-main"
        onClick={() => onOpen(toast)}
      >
        <span className="toast-title">{toast.title}</span>
        <span className="toast-room">{toast.roomName}</span>
      </button>
      <button
        type="button"
        className="toast-close"
        aria-label="关闭通知"
        onClick={() => onDismiss(toast.key)}
      >
        <svg
          viewBox="0 0 16 16"
          width="12"
          height="12"
          aria-hidden="true"
          focusable="false"
        >
          <path
            d="M4 4l8 8M12 4l-8 8"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.8"
            strokeLinecap="round"
          />
        </svg>
      </button>
    </div>
  );
}
