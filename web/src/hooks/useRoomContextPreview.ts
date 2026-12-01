import { useCallback, useEffect, useState } from "react";
import type { ContextPreview } from "@moon/shared";
import { api } from "../api/client";

export interface UseRoomContextPreviewOptions {
  roomId: number | null;
  agentId: number | null;
  /** 运行完成后递增，重新估算上下文。 */
  refreshKey: number;
}

/** 房间上下文估算：加载失败静默隐藏，不打断聊天。 */
export function useRoomContextPreview({
  roomId,
  agentId,
  refreshKey,
}: UseRoomContextPreviewOptions) {
  const [contextPreview, setContextPreview] = useState<ContextPreview | null>(
    null,
  );
  const [contextLoading, setContextLoading] = useState(false);

  // 房间或成员变化时先清空旧预览；refreshKey 变化保留旧值直到新结果。
  useEffect(() => {
    setContextPreview(null);
  }, [roomId, agentId]);

  useEffect(() => {
    if (roomId === null || agentId === null) {
      setContextPreview(null);
      setContextLoading(false);
      return;
    }
    let cancelled = false;
    setContextLoading(true);
    api.rooms
      .contextPreview(roomId, agentId)
      .then((preview) => {
        if (!cancelled) {
          setContextPreview(preview);
        }
      })
      .catch(() => {
        // 预览失败静默隐藏，不打断聊天。
        if (!cancelled) {
          setContextPreview(null);
        }
      })
      .finally(() => {
        if (!cancelled) {
          setContextLoading(false);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [roomId, agentId, refreshKey]);

  /** 房间重载：同步清空旧预览。 */
  const reset = useCallback(() => {
    setContextPreview(null);
  }, []);

  return { contextPreview, contextLoading, reset };
}
