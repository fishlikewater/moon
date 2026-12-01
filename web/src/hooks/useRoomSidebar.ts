import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type KeyboardEvent,
} from "react";
import {
  nextRoomSideTab,
  persistRoomSideTab,
  readRoomSideTab,
  type RoomSideTab,
} from "../components/roomSidebarTabs";

export interface UseRoomSidebarOptions {
  roomId: number | null;
  navigate: (path: string) => void;
}

/** 房间侧栏：开合、tab 焦点/键盘、持久化与运行页导航。 */
export function useRoomSidebar({
  roomId,
  navigate,
}: UseRoomSidebarOptions) {
  const [sidebarOpen, setSidebarOpen] = useState(false);
  const [sideTab, setSideTab] = useState<RoomSideTab>(() => readRoomSideTab());
  const sideCloseRef = useRef<HTMLButtonElement | null>(null);
  const sideToggleRef = useRef<HTMLButtonElement | null>(null);
  const sidebarWasOpenRef = useRef(false);

  useEffect(() => {
    persistRoomSideTab(sideTab);
  }, [sideTab]);

  // 侧栏默认收起；打开时把焦点移入浮层，关闭时还给 rail 开关按钮，Esc 关闭。
  useEffect(() => {
    if (sidebarOpen) {
      sidebarWasOpenRef.current = true;
      sideCloseRef.current?.focus();
      const closeOnEscape = (event: globalThis.KeyboardEvent) => {
        if (event.key === "Escape") {
          setSidebarOpen(false);
        }
      };
      window.addEventListener("keydown", closeOnEscape);
      return () => window.removeEventListener("keydown", closeOnEscape);
    }
    if (sidebarWasOpenRef.current) {
      sidebarWasOpenRef.current = false;
      sideToggleRef.current?.focus();
    }
  }, [sidebarOpen]);

  const focusSideTab = (tab: RoomSideTab) => {
    setSideTab(tab);
    window.requestAnimationFrame(() => {
      document.getElementById(`room-side-tab-${tab}`)?.focus();
    });
  };

  const onSideTabKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    const next = nextRoomSideTab(sideTab, event.key);
    if (next !== null) {
      event.preventDefault();
      focusSideTab(next);
    }
  };

  /** 打开运行详情页；不带 runId 时进入运行列表。 */
  const openRunPage = useCallback(
    (runId?: number) => {
      if (roomId === null) {
        return;
      }
      navigate(
        runId === undefined
          ? `/rooms/${roomId}/runs`
          : `/rooms/${roomId}/runs/${runId}`,
      );
    },
    [navigate, roomId],
  );

  return {
    sidebarOpen,
    setSidebarOpen,
    sideTab,
    setSideTab,
    sideCloseRef,
    sideToggleRef,
    focusSideTab,
    onSideTabKeyDown,
    openRunPage,
  };
}
