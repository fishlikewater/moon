import { useEffect, useRef, useState } from "react";
import type { Window as TauriWindow } from "@tauri-apps/api/window";

/**
 * macOS 窗口控制：左上角红黄绿交通灯。
 *
 * 窗口使用 `decorations(false)`，macOS 下需要自绘原生风格控件：
 * 红=关闭、黄=最小化、绿=切换全屏。符号默认隐藏，整组悬停或按钮
 * 聚焦时显示，与系统行为一致。平台判定由 App 传入，组件本身不读 UA。
 */
function CloseGlyph() {
  return (
    <svg
      viewBox="0 0 8 8"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.2"
      strokeLinecap="round"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M2 2l4 4" />
      <path d="M6 2l-4 4" />
    </svg>
  );
}

function MinimizeGlyph() {
  return (
    <svg
      viewBox="0 0 8 8"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.2"
      strokeLinecap="round"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M2 4h4" />
    </svg>
  );
}

function FullscreenGlyph() {
  return (
    <svg
      viewBox="0 0 8 8"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.1"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M1.8 3.2V1.8h1.4" />
      <path d="M4.8 1.8h1.4v1.4" />
      <path d="M6.2 4.8v1.4H4.8" />
      <path d="M3.2 6.2H1.8V4.8" />
    </svg>
  );
}

export function MacWindowControls({ enabled }: { enabled: boolean }) {
  const windowRef = useRef<TauriWindow | null>(null);
  const [fullscreen, setFullscreen] = useState(false);

  useEffect(() => {
    if (!enabled) {
      return;
    }

    let disposed = false;
    let unlisten: (() => void) | null = null;

    const syncFullscreen = (win: TauriWindow) => {
      void win.isFullscreen().then((value) => {
        if (!disposed) {
          setFullscreen(value);
        }
      });
    };

    void (async () => {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      if (disposed) {
        return;
      }
      const win = getCurrentWindow();
      windowRef.current = win;
      syncFullscreen(win);
      const stop = await win.onResized(() => syncFullscreen(win));
      if (disposed) {
        stop();
      } else {
        unlisten = stop;
      }
    })();

    return () => {
      disposed = true;
      windowRef.current = null;
      unlisten?.();
    };
  }, [enabled]);

  if (!enabled) {
    return null;
  }

  const fullscreenLabel = fullscreen ? "退出全屏" : "进入全屏";

  return (
    <div className="window-controls-mac" role="group" aria-label="窗口控制">
      <button
        type="button"
        className="window-control-dot close"
        onClick={() => void windowRef.current?.close()}
        aria-label="关闭"
        title="关闭"
      >
        <CloseGlyph />
      </button>
      <button
        type="button"
        className="window-control-dot minimize"
        onClick={() => void windowRef.current?.minimize()}
        aria-label="最小化"
        title="最小化"
      >
        <MinimizeGlyph />
      </button>
      <button
        type="button"
        className="window-control-dot fullscreen"
        onClick={() =>
          void windowRef.current?.setFullscreen(!fullscreen)
        }
        aria-label={fullscreenLabel}
        title={fullscreenLabel}
      >
        <FullscreenGlyph />
      </button>
    </div>
  );
}
