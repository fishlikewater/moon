import { useEffect, useState } from "react";
import type { RoomFiles } from "@moon/shared";
import { api, errorMessage } from "../api/client";

export interface UseRoomFilesOptions {
  roomId: number | null;
  /** useRoomChat 的文件刷新键：进入房间、回复完成或手动刷新时递增。 */
  refreshKey: number;
}

/** 房间文件清单：按需加载，保留侧栏可回写的错误。 */
export function useRoomFiles({ roomId, refreshKey }: UseRoomFilesOptions) {
  const [files, setFiles] = useState<RoomFiles | null>(null);
  const [filesError, setFilesError] = useState<string | null>(null);

  // 文件清单按需刷新：进入房间、成员回复完成或点击刷新时重新读取。
  useEffect(() => {
    if (roomId === null) {
      setFiles(null);
      return;
    }
    let cancelled = false;
    const load = async () => {
      try {
        const snapshot = await api.rooms.files(roomId);
        if (!cancelled) {
          setFiles(snapshot);
          setFilesError(null);
        }
      } catch (cause) {
        if (!cancelled) {
          setFilesError(errorMessage(cause));
        }
      }
    };
    void load();
    return () => {
      cancelled = true;
    };
  }, [roomId, refreshKey]);

  return { files, filesError, setFilesError };
}
