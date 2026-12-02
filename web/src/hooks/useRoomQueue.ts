import { useCallback, useEffect, useState } from "react";
import type { QueueSnapshot } from "@moon/shared";
import { api, errorMessage } from "../api/client";

export interface UseRoomQueueOptions {
  roomId: number | null;
  /** useRoomChat 的队列刷新键：发送/运行事件后递增，立即重拉。 */
  refreshKey: number;
  /** 取消成功后立即重拉（useRoomChat 的 refreshQueue）。 */
  onRefresh: () => void;
}

/** 队列快照轮询与取消/插队/暂停操作。 */
export function useRoomQueue({
  roomId,
  refreshKey,
  onRefresh,
}: UseRoomQueueOptions) {
  const [queue, setQueue] = useState<QueueSnapshot | null>(null);
  const [queueError, setQueueError] = useState(false);
  const [queueNotice, setQueueNotice] = useState<string | null>(null);
  const [cancellingQueueJobId, setCancellingQueueJobId] = useState<
    number | null
  >(null);
  const [promotingQueueJobId, setPromotingQueueJobId] = useState<number | null>(
    null,
  );
  const [queuePauseBusy, setQueuePauseBusy] = useState(false);
  const [queueStepBusy, setQueueStepBusy] = useState(false);
  const [queueStopAllBusy, setQueueStopAllBusy] = useState(false);
  const [movingQueueJobId, setMovingQueueJobId] = useState<number | null>(null);

  // 队列快照由服务端轮询；发送/运行事件后立即刷新。
  useEffect(() => {
    if (roomId === null) {
      setQueue(null);
      return;
    }
    let cancelled = false;
    const load = async () => {
      try {
        const snapshot = await api.rooms.queue(roomId);
        if (!cancelled) {
          setQueue(snapshot);
          setQueueError(false);
        }
      } catch {
        // 刷新失败保留上次快照，侧栏显示小字提示。
        if (!cancelled) {
          setQueueError(true);
        }
      }
    };
    void load();
    const timer = window.setInterval(() => {
      void load();
    }, 2500);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [roomId, refreshKey]);

  /** 房间重载：清空快照与操作反馈，切换房间时不残留上一房间的队列。 */
  const reset = useCallback(() => {
    setQueue(null);
    setQueueError(false);
    setQueueNotice(null);
    setCancellingQueueJobId(null);
    setPromotingQueueJobId(null);
    setQueuePauseBusy(false);
    setQueueStepBusy(false);
    setQueueStopAllBusy(false);
    setMovingQueueJobId(null);
  }, []);

  const cancelQueueJob = async (jobId: number) => {
    if (roomId === null || cancellingQueueJobId !== null) {
      return;
    }
    setCancellingQueueJobId(jobId);
    setQueueNotice(null);
    try {
      await api.rooms.cancelQueueJob(roomId, jobId);
      onRefresh();
    } catch (cause) {
      // 409：任务已开跑或类型不可取消；保留可见提示。
      setQueueNotice(errorMessage(cause));
    } finally {
      setCancellingQueueJobId(null);
    }
  };

  const toggleQueuePaused = async () => {
    if (roomId === null || queue === null || queuePauseBusy) {
      return;
    }
    setQueuePauseBusy(true);
    setQueueNotice(null);
    try {
      const snapshot = await api.rooms.setQueuePaused(roomId, !queue.paused);
      setQueue(snapshot);
      setQueueError(false);
    } catch (cause) {
      setQueueNotice(errorMessage(cause));
    } finally {
      setQueuePauseBusy(false);
    }
  };

  const promoteQueueJob = async (jobId: number) => {
    if (roomId === null || promotingQueueJobId !== null) {
      return;
    }
    setPromotingQueueJobId(jobId);
    setQueueNotice(null);
    try {
      const snapshot = await api.rooms.promoteQueueJob(roomId, jobId);
      setQueue(snapshot);
      setQueueError(false);
    } catch (cause) {
      setQueueNotice(errorMessage(cause));
    } finally {
      setPromotingQueueJobId(null);
    }
  };

  const stepQueue = async () => {
    if (roomId === null || queueStepBusy) {
      return;
    }
    setQueueStepBusy(true);
    setQueueNotice(null);
    try {
      const snapshot = await api.rooms.stepQueue(roomId);
      setQueue(snapshot);
      setQueueError(false);
    } catch (cause) {
      setQueueNotice(errorMessage(cause));
    } finally {
      setQueueStepBusy(false);
    }
  };

  const stopAllQueue = async () => {
    if (roomId === null || queueStopAllBusy) {
      return;
    }
    setQueueStopAllBusy(true);
    setQueueNotice(null);
    try {
      const snapshot = await api.rooms.stopAllQueue(roomId);
      setQueue(snapshot);
      setQueueError(false);
      onRefresh();
    } catch (cause) {
      setQueueNotice(errorMessage(cause));
    } finally {
      setQueueStopAllBusy(false);
    }
  };

  const moveQueueJob = async (jobId: number, direction: "up" | "down") => {
    if (roomId === null || movingQueueJobId !== null) {
      return;
    }
    setMovingQueueJobId(jobId);
    setQueueNotice(null);
    try {
      const snapshot = await api.rooms.moveQueueJob(roomId, jobId, direction);
      setQueue(snapshot);
      setQueueError(false);
    } catch (cause) {
      setQueueNotice(errorMessage(cause));
    } finally {
      setMovingQueueJobId(null);
    }
  };

  return {
    queue,
    queueError,
    queueNotice,
    cancellingQueueJobId,
    promotingQueueJobId,
    queuePauseBusy,
    queueStepBusy,
    queueStopAllBusy,
    movingQueueJobId,
    reset,
    cancelQueueJob,
    toggleQueuePaused,
    promoteQueueJob,
    stepQueue,
    stopAllQueue,
    moveQueueJob,
  };
}
