import { useCallback, useState } from "react";
import type {
  CollaborationBatch,
  Discussion,
  RoomState,
} from "@moon/shared";
import { api, errorMessage } from "../api/client";
import {
  assignmentsForRound,
  collaborationStopReasonLabel,
  countAssignments,
} from "../components/collaborationView";
import {
  discussionStopReasonLabel,
  formatParticipantNames,
  isResumableDiscussion,
} from "../components/discussionView";

export interface UseRoomDiscussionOptions {
  roomId: number | null;
  agentNameById: Map<number, string>;
  onError: (message: string) => void;
}

type CollaborationAction = "continue" | "skip" | "rework";

/** 讨论与委派快照：REST 与实时事件共用 updatedAt 单调合并。 */
export function useRoomDiscussion({
  roomId,
  agentNameById,
  onError,
}: UseRoomDiscussionOptions) {
  const [discussion, setDiscussion] = useState<Discussion | null>(null);
  const [stoppingDiscussion, setStoppingDiscussion] = useState(false);
  const [resumingDiscussion, setResumingDiscussion] = useState(false);
  const [discussionError, setDiscussionError] = useState<string | null>(null);
  const [collaboration, setCollaboration] =
    useState<CollaborationBatch | null>(null);
  const [stoppingCollaboration, setStoppingCollaboration] = useState(false);
  const [collaborationAction, setCollaborationAction] =
    useState<CollaborationAction | null>(null);
  const [collaborationError, setCollaborationError] = useState<string | null>(
    null,
  );

  const acceptCollaboration = useCallback((next: CollaborationBatch) => {
    setCollaboration((previous) =>
      previous === null || next.updatedAt >= previous.updatedAt
        ? next
        : previous,
    );
  }, []);

  /** 房间重载：清空快照与错误，协作停止态复位。 */
  const reset = useCallback(() => {
    setDiscussion(null);
    setDiscussionError(null);
    setCollaboration(null);
    setCollaborationError(null);
    setStoppingCollaboration(false);
    setCollaborationAction(null);
  }, []);

  /** 房间加载完成：讨论无条件覆盖，委派按 updatedAt 单调接受。 */
  const initialize = useCallback(
    (
      nextDiscussion: Discussion | null,
      nextCollaboration: CollaborationBatch | null,
    ) => {
      setDiscussion(nextDiscussion);
      setCollaboration((previous) =>
        nextCollaboration === null
          ? previous
          : previous === null ||
              nextCollaboration.updatedAt >= previous.updatedAt
            ? nextCollaboration
            : previous,
      );
    },
    [],
  );

  // 重同步后只重拉讨论/委派快照，避免整页 loading 闪烁。
  const refreshSnapshots = useCallback(async () => {
    if (roomId === null) {
      return;
    }
    try {
      const [latestDiscussion, latestCollaboration] = await Promise.all([
        api.discussions.latest(roomId),
        api.collaborations.latest(roomId),
      ]);
      setDiscussion((previous) =>
        latestDiscussion === null ||
        (previous !== null && latestDiscussion.updatedAt < previous.updatedAt)
          ? previous
          : latestDiscussion,
      );
      setCollaboration((previous) =>
        latestCollaboration === null ||
        (previous !== null && latestCollaboration.updatedAt < previous.updatedAt)
          ? previous
          : latestCollaboration,
      );
    } catch (cause) {
      onError(errorMessage(cause));
    }
  }, [roomId, onError]);

  /** 实时事件：讨论/委派快照按 updatedAt 丢弃迟到广播。 */
  const applyState = useCallback((state: RoomState) => {
    if (state.unit === "discussion") {
      const snapshot = state.snapshot;
      setDiscussion((previous) =>
        previous === null || snapshot.updatedAt >= previous.updatedAt
          ? snapshot
          : previous,
      );
      return;
    }
    if (state.unit === "collaboration") {
      const snapshot = state.snapshot;
      setCollaboration((previous) =>
        previous === null || snapshot.updatedAt >= previous.updatedAt
          ? snapshot
          : previous,
      );
    }
  }, []);

  /** 停止是检查点语义：服务端在本次发言结束后不再派发下一轮。 */
  const stopDiscussion = async (): Promise<void> => {
    if (
      roomId === null ||
      discussion === null ||
      discussion.status !== "running" ||
      stoppingDiscussion
    ) {
      return;
    }

    setStoppingDiscussion(true);
    setDiscussionError(null);
    try {
      const updated = await api.discussions.stop(roomId, discussion.id);
      setDiscussion(updated);
    } catch (cause) {
      setDiscussionError(errorMessage(cause));
    } finally {
      setStoppingDiscussion(false);
    }
  };

  /** 续跑失败讨论：复用同一讨论从断点继续，不新建讨论。 */
  const resumeDiscussion = async (): Promise<void> => {
    if (
      roomId === null ||
      discussion === null ||
      !isResumableDiscussion(discussion.status) ||
      resumingDiscussion
    ) {
      return;
    }

    setResumingDiscussion(true);
    setDiscussionError(null);
    try {
      const updated = await api.discussions.resume(roomId, discussion.id);
      setDiscussion(updated);
    } catch (cause) {
      setDiscussionError(errorMessage(cause));
    } finally {
      setResumingDiscussion(false);
    }
  };

  /** 停止委派：当前成员与汇总运行结束后不再派发下一轮。 */
  const stopCollaboration = async (): Promise<void> => {
    if (
      roomId === null ||
      collaboration === null ||
      collaboration.status !== "running" ||
      collaboration.stopRequested ||
      stoppingCollaboration
    ) {
      return;
    }

    setStoppingCollaboration(true);
    setCollaborationError(null);
    try {
      const updated = await api.collaborations.stop(roomId, collaboration.id);
      acceptCollaboration(updated);
    } catch (cause) {
      setCollaborationError(errorMessage(cause));
    } finally {
      setStoppingCollaboration(false);
    }
  };

  const runCollaborationAction = useCallback(
    async (
      action: CollaborationAction,
      request: (
        roomId: number,
        batchId: number,
        note?: string,
      ) => Promise<CollaborationBatch>,
      note?: string,
    ): Promise<void> => {
      if (
        roomId === null ||
        collaboration === null ||
        collaboration.status !== "running" ||
        collaborationAction !== null
      ) {
        return;
      }
      setCollaborationAction(action);
      setCollaborationError(null);
      try {
        const updated =
          note === undefined
            ? await request(roomId, collaboration.id)
            : await request(roomId, collaboration.id, note);
        acceptCollaboration(updated);
      } catch (cause) {
        setCollaborationError(errorMessage(cause));
      } finally {
        setCollaborationAction(null);
      }
    },
    [roomId, collaboration, collaborationAction, acceptCollaboration],
  );

  const continueCollaboration = useCallback(
    (): Promise<void> =>
      runCollaborationAction("continue", api.collaborations.continueBatch),
    [runCollaborationAction],
  );

  const skipCollaborationStep = useCallback(
    (): Promise<void> =>
      runCollaborationAction("skip", api.collaborations.skipStep),
    [runCollaborationAction],
  );

  const reworkCollaborationStep = useCallback(
    (note?: string): Promise<void> =>
      runCollaborationAction(
        "rework",
        api.collaborations.reworkStep,
        note,
      ),
    [runCollaborationAction],
  );

  const discussionRunning = discussion?.status === "running";
  const discussionParticipantNames =
    discussion === null
      ? ""
      : formatParticipantNames(discussion.participantIds, (agentId) =>
          agentNameById.get(agentId),
        );
  const discussionStopReason =
    discussion === null ? null : discussionStopReasonLabel(discussion.stopReason);
  const collaborationRunning = collaboration?.status === "running";
  const collaborationRoundAssignments =
    collaboration === null
      ? []
      : assignmentsForRound(collaboration.assignments, collaboration.currentRound);
  const collaborationCounts = countAssignments(collaborationRoundAssignments);
  const collaborationStopReason =
    collaboration === null
      ? null
      : collaborationStopReasonLabel(collaboration.stopReason);
  const collaborationSummary = collaboration?.summary?.trim() ?? "";
  const collaborationActionBusy = collaborationAction !== null;

  return {
    discussion,
    collaboration,
    discussionError,
    collaborationError,
    stoppingDiscussion,
    resumingDiscussion,
    stoppingCollaboration,
    collaborationAction,
    collaborationActionBusy,
    discussionRunning,
    discussionParticipantNames,
    discussionStopReason,
    collaborationRunning,
    collaborationRoundAssignments,
    collaborationCounts,
    collaborationStopReason,
    collaborationSummary,
    reset,
    initialize,
    refreshSnapshots,
    applyState,
    stopDiscussion,
    resumeDiscussion,
    stopCollaboration,
    continueCollaboration,
    skipCollaborationStep,
    reworkCollaborationStep,
  };
}
