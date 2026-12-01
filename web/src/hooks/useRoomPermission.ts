import { useState } from "react";
import type { Room } from "@moon/shared";
import { api, errorMessage } from "../api/client";

export interface UseRoomPermissionOptions {
  room: Room | null;
  setRoom: (room: Room) => void;
  setError: (message: string | null) => void;
}

/** 房间权限模式：保存中状态与错误上报。 */
export function useRoomPermission({
  room,
  setRoom,
  setError,
}: UseRoomPermissionOptions) {
  const [permissionSaving, setPermissionSaving] = useState(false);

  /** 房间内直接切换权限模式；保存成功后用服务端结果回填。 */
  const changePermissionMode = async (mode: Room["permissionMode"]) => {
    if (room === null || room.permissionMode === mode || permissionSaving) {
      return;
    }
    setPermissionSaving(true);
    setError(null);
    try {
      setRoom(await api.rooms.update(room.id, { permissionMode: mode }));
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setPermissionSaving(false);
    }
  };

  return { permissionSaving, changePermissionMode };
}
