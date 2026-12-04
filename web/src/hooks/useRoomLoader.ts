import { useEffect, useState } from "react";
import type {
  Agent,
  CollaborationBatch,
  Discussion,
  Room,
} from "@moon/shared";
import { api, errorMessage } from "../api/client";
import {
  DEFAULT_ATTACHMENT_LIMITS,
  type AttachmentLimits,
} from "../components/attachmentView";

export interface RoomSnapshots {
  discussion: Discussion | null;
  collaboration: CollaborationBatch | null;
}

export interface UseRoomLoaderOptions {
  roomId: number | null;
  /** 页面错误条；加载失败也写入这里。 */
  setError: (message: string | null) => void;
}

/** 房间加载：房间/成员列表、附件限制与讨论/委派快照。 */
export function useRoomLoader({ roomId, setError }: UseRoomLoaderOptions) {
  const [room, setRoom] = useState<Room | null>(null);
  const [agents, setAgents] = useState<Agent[]>([]);
  const [loading, setLoading] = useState(true);
  const [attachmentLimits, setAttachmentLimits] = useState<AttachmentLimits>(
    DEFAULT_ATTACHMENT_LIMITS,
  );
  const [snapshots, setSnapshots] = useState<RoomSnapshots | null>(null);

  useEffect(() => {
    let cancelled = false;
    api.settings
      .get()
      .then((response) => {
        if (!cancelled) {
          setAttachmentLimits({
            maxFileBytes: response.settings.attachmentMaxFileBytes,
            maxFiles: response.settings.attachmentMaxFilesPerMessage,
          });
        }
      })
      .catch(() => {
        // 设置读取失败时沿用默认限制，服务端仍会再次校验。
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    if (roomId === null) {
      setLoading(false);
      setError("非法的房间地址");
      setRoom(null);
      return;
    }

    let cancelled = false;
    setLoading(true);
    setError(null);
    setRoom(null);
    setSnapshots(null);

    void (async () => {
      try {
        const [roomList, agentList, latestDiscussion, latestCollaboration] =
          await Promise.all([
            // 归档房间仍可直接打开详情，因此定位房间时取全部房间。
            api.rooms.list(undefined, "all"),
            api.agents.list(),
            api.discussions.latest(roomId),
            api.collaborations.latest(roomId),
          ]);
        if (cancelled) {
          return;
        }
        setAgents(agentList);
        setRoom(roomList.find((candidate) => candidate.id === roomId) ?? null);
        setSnapshots({
          discussion: latestDiscussion,
          collaboration: latestCollaboration,
        });
      } catch (cause) {
        if (!cancelled) {
          setError(errorMessage(cause));
        }
      } finally {
        if (!cancelled) {
          setLoading(false);
        }
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [roomId, setError]);

  return {
    room,
    agents,
    loading,
    attachmentLimits,
    snapshots,
    setRoom,
  };
}
