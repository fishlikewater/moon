import { useCallback, useEffect, useState } from "react";

/** 草稿存储的最小接口；测试可注入内存实现。 */
export interface DraftStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

/** 直聊草稿键前缀；按房间 id 隔离。 */
export const DIRECT_DRAFT_PREFIX = "moon.direct.draft.";

export function directDraftKey(roomId: number): string {
  return `${DIRECT_DRAFT_PREFIX}${roomId}`;
}

/** 读取草稿；房间非法、存储不可用或读取抛错时都降级为空串。 */
export function readDirectDraft(
  storage: DraftStorage | null,
  roomId: number | null,
): string {
  if (storage === null || roomId === null || roomId <= 0) {
    return "";
  }
  try {
    return storage.getItem(directDraftKey(roomId)) ?? "";
  } catch {
    return "";
  }
}

function writeDirectDraft(
  storage: DraftStorage | null,
  roomId: number | null,
  text: string,
): void {
  if (storage === null || roomId === null || roomId <= 0) {
    return;
  }
  try {
    if (text === "") {
      storage.removeItem(directDraftKey(roomId));
    } else {
      storage.setItem(directDraftKey(roomId), text);
    }
  } catch {
    // 隐私模式或配额不足时草稿只能存在内存里，不阻断输入。
  }
}

function browserStorage(): DraftStorage | null {
  if (typeof window === "undefined") {
    return null;
  }
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

export interface DirectDraft {
  draft: string;
  setDraft: (text: string) => void;
  clearDraft: () => void;
}

/**
 * 直聊草稿：按房间读写 localStorage，切换房间时只加载目标房间。
 *
 * 页面渲染期间若 state 仍属于上一个房间，返回空串，避免切房瞬间把旧草稿
 * 写进新输入框；写入 effect 也只处理当前房间，不会覆盖目标房间已有文本。
 */
export function useDirectDraft(
  roomId: number | null,
  storage: DraftStorage | null = browserStorage(),
): DirectDraft {
  const [state, setState] = useState(() => ({
    roomId,
    text: readDirectDraft(storage, roomId),
  }));

  useEffect(() => {
    if (state.roomId === roomId) {
      return;
    }
    setState({ roomId, text: readDirectDraft(storage, roomId) });
  }, [roomId, storage, state.roomId]);

  useEffect(() => {
    if (state.roomId !== roomId) {
      return;
    }
    writeDirectDraft(storage, roomId, state.text);
  }, [roomId, storage, state.roomId, state.text]);

  const draft = state.roomId === roomId ? state.text : "";

  const setDraft = useCallback(
    (text: string) => {
      setState({ roomId, text });
    },
    [roomId],
  );

  const clearDraft = useCallback(() => {
    setState({ roomId, text: "" });
  }, [roomId]);

  return { draft, setDraft, clearDraft };
}
