import { useCallback, useEffect, useRef } from "react";
import type { Message, ReadState } from "@moon/shared";
import { api } from "../api/client";

/** 贴底判定距离：与 useRoomChat 的滚动贴底一致。 */
export const READ_STATE_STICKY_DISTANCE = 80;
/** 条件持续满足多久才推进已读。 */
export const READ_STATE_DWELL_MS = 1000;

export interface UseRoomReadStateOptions {
  /** 消息滚动容器；读位只在贴底时推进。 */
  listRef: { current: HTMLDivElement | null };
  /** 最新可推进的主线消息 id；线程回复与软删消息不应传入。 */
  latestMessageId: number | null;
  /** 服务端读位初始化/校正；页面据此同步未读数。 */
  onServerState?: (state: ReadState) => void;
  /** 已读上报成功；页面据此清零未读。 */
  onRead?: (state: ReadState) => void;
  /** 关闭自动推进（例如页面未连接）。 */
  enabled?: boolean;
}

/** 最新一条可推进读位的主线 agent reply id；线程/软删消息不参与。 */
export function latestReadableMessageId(
  messages: readonly Message[],
): number | null {
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    const message = messages[index];
    if (
      message.senderType === "agent" &&
      message.kind === "reply" &&
      message.threadRootId == null &&
      message.deletedAt == null
    ) {
      return message.id;
    }
  }
  return null;
}

function visibleAndFocused(): boolean {
  if (typeof document === "undefined") {
    return false;
  }
  if (document.visibilityState !== "visible") {
    return false;
  }
  return typeof document.hasFocus !== "function" || document.hasFocus();
}

function listAtBottom(list: HTMLDivElement | null): boolean {
  if (list === null) {
    return false;
  }
  const distance = list.scrollHeight - list.scrollTop - list.clientHeight;
  return distance < READ_STATE_STICKY_DISTANCE;
}

/**
 * 读位推进：前台、窗口有焦点、贴底并持续 1 秒后才 PATCH。
 *
 * 失焦、切后台、上滚都会立即取消计时；上报失败静默，等待下一次
 * 滚动/焦点事件重新评估。所有已读判断以服务端返回的读位为准。
 */
export function useRoomReadState(
  roomId: number | null,
  options: UseRoomReadStateOptions,
): void {
  const optionsRef = useRef(options);
  optionsRef.current = options;
  const roomRef = useRef(roomId);
  roomRef.current = roomId;
  const lastReadIdRef = useRef(0);
  const timerRef = useRef<number | null>(null);
  const inflightRef = useRef(false);
  const hoveringRef = useRef(false);
  // 服务端读位返回前不允许推进，避免重连时用旧水位误清未读。
  const readyRef = useRef(false);
  const evaluateRef = useRef<() => void>(() => {});

  const clearTimer = useCallback(() => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  const evaluate = useCallback(() => {
    const current = optionsRef.current;
    const room = roomRef.current;
    if (room === null || current.enabled === false || !readyRef.current) {
      clearTimer();
      return;
    }
    const latest = current.latestMessageId;
    if (latest === null || latest <= lastReadIdRef.current) {
      clearTimer();
      return;
    }
    if (
      hoveringRef.current ||
      !visibleAndFocused() ||
      !listAtBottom(current.listRef.current)
    ) {
      clearTimer();
      return;
    }
    if (timerRef.current !== null || inflightRef.current) {
      return;
    }

    const targetRoom = room;
    const targetMessage = latest;
    timerRef.current = window.setTimeout(() => {
      timerRef.current = null;
      const still = optionsRef.current;
      if (
        roomRef.current !== targetRoom ||
        still.latestMessageId !== targetMessage ||
        hoveringRef.current ||
        !readyRef.current ||
        !visibleAndFocused() ||
        !listAtBottom(still.listRef.current)
      ) {
        evaluateRef.current();
        return;
      }
      inflightRef.current = true;
      void api.rooms
        .markRead(targetRoom, targetMessage)
        .then((state) => {
          inflightRef.current = false;
          lastReadIdRef.current = state.lastReadMessageId;
          optionsRef.current.onRead?.(state);
          // 上报期间可能又到了新消息，成功后再评估一次。
          evaluateRef.current();
        })
        .catch(() => {
          inflightRef.current = false;
        });
    }, READ_STATE_DWELL_MS);
  }, [clearTimer]);
  evaluateRef.current = evaluate;

  // 切房/重连时读取服务端读位，页面用 unreadCount 重新初始化。
  const enabled = options.enabled !== false;
  useEffect(() => {
    lastReadIdRef.current = 0;
    inflightRef.current = false;
    readyRef.current = false;
    if (roomId === null || !enabled) {
      return;
    }
    let cancelled = false;
    void api.rooms
      .readState(roomId)
      .then((state) => {
        if (cancelled) {
          return;
        }
        lastReadIdRef.current = state.lastReadMessageId;
        readyRef.current = true;
        optionsRef.current.onServerState?.(state);
        evaluateRef.current();
      })
      .catch(() => {
        // 读位初始化失败不阻塞聊天；保持不推进，等待下一次重连/切房。
      });
    return () => {
      cancelled = true;
    };
  }, [roomId, enabled]);

  // 滚动/焦点/可见性变化都会重新评估；条件失效立即取消计时。
  useEffect(() => {
    if (roomId === null) {
      return;
    }
    const list = optionsRef.current.listRef.current;
    const reevaluate = () => evaluateRef.current();
    const onMouseEnter = () => {
      hoveringRef.current = true;
      reevaluate();
    };
    const onMouseLeave = () => {
      hoveringRef.current = false;
      reevaluate();
    };
    list?.addEventListener("scroll", reevaluate, { passive: true });
    list?.addEventListener("mouseenter", onMouseEnter);
    list?.addEventListener("mouseleave", onMouseLeave);
    window.addEventListener("focus", reevaluate);
    window.addEventListener("blur", reevaluate);
    document.addEventListener("visibilitychange", reevaluate);
    evaluateRef.current();
    return () => {
      list?.removeEventListener("scroll", reevaluate);
      list?.removeEventListener("mouseenter", onMouseEnter);
      list?.removeEventListener("mouseleave", onMouseLeave);
      window.removeEventListener("focus", reevaluate);
      window.removeEventListener("blur", reevaluate);
      document.removeEventListener("visibilitychange", reevaluate);
      clearTimer();
    };
  }, [roomId, clearTimer]);

  // 新消息到达或开关变化时重新评估。
  useEffect(() => {
    evaluateRef.current();
  }, [options.latestMessageId, options.enabled]);
}
