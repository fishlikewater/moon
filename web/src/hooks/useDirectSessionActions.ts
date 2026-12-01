import { useEffect, useRef, useState, type Dispatch, type SetStateAction } from "react";
import type { Room } from "@moon/shared";
import type { NavigateFunction } from "react-router-dom";
import { api, errorMessage } from "../api/client";
import { changeDirectPermissionMode } from "../pages/directChatPermission";

export interface UseDirectSessionActionsOptions {
  roomId: number | null;
  room: Room | null;
  setRoom: (room: Room | null) => void;
  setError: (error: string | null) => void;
  clearDraft: () => void;
  navigate: NavigateFunction;
  reloadMessages: () => Promise<void>;
  runningCount: number;
}

export interface DirectSessionActions {
  permissionSaving: boolean;
  sessionPanelOpen: boolean;
  setSessionPanelOpen: (open: boolean) => void;
  clearOpen: boolean;
  setClearOpen: (open: boolean) => void;
  clearing: boolean;
  clearError: string | null;
  setClearError: (error: string | null) => void;
  clearNotice: string | null;
  setClearNotice: (notice: string | null) => void;
  directSideOpen: boolean;
  setDirectSideOpen: Dispatch<SetStateAction<boolean>>;
  sideToggleRef: React.RefObject<HTMLButtonElement | null>;
  sideCloseRef: React.RefObject<HTMLButtonElement | null>;
  deleteOpen: boolean;
  setDeleteOpen: (open: boolean) => void;
  deleting: boolean;
  deleteError: string | null;
  setDeleteError: (error: string | null) => void;
  confirmDelete: () => Promise<void>;
  changePermissionMode: (mode: Room["permissionMode"]) => Promise<void>;
  submitClear: () => Promise<void>;
}

/**
 * 直聊会话操作：清屏、删除对话、权限切换与侧栏开合。
 *
 * 清屏提示 4 秒后自动消失；删除在有运行中的任务时拒绝；侧栏关闭时焦点归还 rail 开关。
 */
export function useDirectSessionActions({
  roomId,
  room,
  setRoom,
  setError,
  clearDraft,
  navigate,
  reloadMessages,
  runningCount,
}: UseDirectSessionActionsOptions): DirectSessionActions {
  const [permissionSaving, setPermissionSaving] = useState(false);
  const [sessionPanelOpen, setSessionPanelOpen] = useState(false);
  const [clearOpen, setClearOpen] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [clearError, setClearError] = useState<string | null>(null);
  const [clearNotice, setClearNotice] = useState<string | null>(null);
  const [directSideOpen, setDirectSideOpen] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [deleteError, setDeleteError] = useState<string | null>(null);

  const sideToggleRef = useRef<HTMLButtonElement | null>(null);
  const sideCloseRef = useRef<HTMLButtonElement | null>(null);
  const sidebarWasOpenRef = useRef(false);

  // 清屏统计只做短暂反馈；再次清屏会写入新提示并重置计时。
  useEffect(() => {
    if (clearNotice === null) {
      return;
    }
    const timer = window.setTimeout(() => setClearNotice(null), 4000);
    return () => window.clearTimeout(timer);
  }, [clearNotice]);

  // 侧栏默认收起；打开时焦点进入浮层，关闭时还给 rail 开关，Esc 关闭。
  useEffect(() => {
    if (directSideOpen) {
      sidebarWasOpenRef.current = true;
      sideCloseRef.current?.focus();
      const closeOnEscape = (event: globalThis.KeyboardEvent) => {
        if (event.key === "Escape") {
          setDirectSideOpen(false);
        }
      };
      window.addEventListener("keydown", closeOnEscape);
      return () => window.removeEventListener("keydown", closeOnEscape);
    }
    if (sidebarWasOpenRef.current) {
      sidebarWasOpenRef.current = false;
      sideToggleRef.current?.focus();
    }
  }, [directSideOpen]);

  const confirmDelete = async () => {
    if (roomId === null || deleting || runningCount > 0) {
      return;
    }
    setDeleting(true);
    setDeleteError(null);
    try {
      await api.rooms.remove(roomId);
      clearDraft();
      navigate("/agents");
    } catch (cause) {
      setDeleteError(errorMessage(cause));
    } finally {
      setDeleting(false);
    }
  };

  const changePermissionMode = async (mode: Room["permissionMode"]) => {
    if (room === null || permissionSaving) {
      return;
    }
    setPermissionSaving(true);
    setError(null);
    try {
      const updated = await changeDirectPermissionMode(room, mode, {
        update: api.rooms.update,
      });
      if (updated !== null) {
        setRoom(updated);
      }
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setPermissionSaving(false);
    }
  };

  const submitClear = async () => {
    if (roomId === null || clearing) {
      return;
    }
    setClearing(true);
    setClearError(null);
    try {
      const result = await api.messages.cleanup(roomId, 0);
      setClearOpen(false);
      setClearNotice(
        `已清屏：删除 ${result.deleted} 条，隐藏 ${result.hidden} 条`,
      );
      await reloadMessages();
    } catch (cause) {
      setClearError(errorMessage(cause));
    } finally {
      setClearing(false);
    }
  };

  return {
    permissionSaving,
    sessionPanelOpen,
    setSessionPanelOpen,
    clearOpen,
    setClearOpen,
    clearing,
    clearError,
    setClearError,
    clearNotice,
    setClearNotice,
    directSideOpen,
    setDirectSideOpen,
    sideToggleRef,
    sideCloseRef,
    deleteOpen,
    setDeleteOpen,
    deleting,
    deleteError,
    setDeleteError,
    confirmDelete,
    changePermissionMode,
    submitClear,
  };
}
