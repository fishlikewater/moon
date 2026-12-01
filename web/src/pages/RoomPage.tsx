import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
} from "react";
import { Link, useNavigate, useParams } from "react-router-dom";
import type {
  Agent,
  CollaborationBatch,
  ContextPreview,
  Discussion,
  Message,
  QueueJob,
  QueueSnapshot,
  Room,
  RoomFiles,
} from "@moon/shared";
import { api, errorMessage } from "../api/client";
import ApprovalCard from "../components/ApprovalCard";
import {
  nextRoomSideTab,
  persistRoomSideTab,
  readRoomSideTab,
  type RoomSideTab,
} from "../components/roomSidebarTabs";
import { canEditQueueJob } from "../components/queueView";
import {
  DEFAULT_ATTACHMENT_LIMITS,
  type AttachmentLimits,
} from "../components/attachmentView";
import {
  applyReactionToggle,
  summarizeReply,
} from "../components/messageInteractions";
import { buildMessageLink } from "../components/messageContextMenu";
import SessionPanel from "../components/SessionPanel";
import { buildRoomChrome, useRoomChrome } from "../components/layout/roomChrome";
import {
  filterMessages,
  groupMessages,
  type MessageFilter,
} from "../components/messageView";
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
import { useRoomChat } from "../hooks/useRoomChat";
import { useRoomComposer } from "../hooks/useRoomComposer";
import {
  HistoryIcon,
  PanelIcon,
  SessionsIcon,
  TrashIcon,
} from "../features/room/roomIcons";
import { CleanupDialog } from "../features/room/CleanupDialog";
import { RoomSidebar } from "../features/room/RoomSidebar";
import { RoomTimeline } from "../features/room/RoomTimeline";
import { RoomComposer } from "../features/room/RoomComposer";
import { MessageCard } from "../features/room/MessageCard";
import { RoomQueueList } from "../features/room/RoomQueueList";
export { MessageCard };
export { RoomQueueList };
export type { RoomQueueListProps } from "../features/room/RoomQueueList";
import {
  cleanupPreview,
  parseKeepRecent,
} from "./roomCleanup";
import { formatCleanupResult } from "./roomCleanupResult";

interface MemberView {
  id: number;
  name: string;
  builtinRole: Agent["builtinRole"];
}

// 合并与房间过滤属于聊天状态机（useRoomChat），这里保留原导出位置。
export { isEventForRoom, mergeMessages } from "../hooks/useRoomChat";

/** 消息筛选分组：按钮只切换类别，成员下拉是更细的覆盖条件。 */
/**
 * 房间聊天页：历史消息 + 实时增量 + 发送框。
 *
 * 服务端状态（房间/成员/历史消息）通过 API client 获取；
 * 实时增量由 `useRoomEvents` 推入同一份本地消息列表，按 id 合并去重。
 */
export default function RoomPage() {
  const { id } = useParams<{ id: string }>();
  const navigate = useNavigate();
  const roomId =
    id !== undefined && /^\d+$/.test(id) && Number(id) > 0 ? Number(id) : null;
  const { setChrome } = useRoomChrome();

  const [room, setRoom] = useState<Room | null>(null);
  const [agents, setAgents] = useState<Agent[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [attachmentLimits, setAttachmentLimits] = useState<AttachmentLimits>(
    DEFAULT_ATTACHMENT_LIMITS,
  );
  const [discussion, setDiscussion] = useState<Discussion | null>(null);
  const [stoppingDiscussion, setStoppingDiscussion] = useState(false);
  const [resumingDiscussion, setResumingDiscussion] = useState(false);
  const [discussionError, setDiscussionError] = useState<string | null>(null);
  const [collaboration, setCollaboration] =
    useState<CollaborationBatch | null>(null);
  const [stoppingCollaboration, setStoppingCollaboration] = useState(false);
  const [collaborationError, setCollaborationError] = useState<string | null>(
    null,
  );
  const [messageFilter, setMessageFilter] = useState<MessageFilter>("all");
  const [agentFilter, setAgentFilter] = useState<number | null>(null);
  const [sidebarOpen, setSidebarOpen] = useState(false);
  const [permissionSaving, setPermissionSaving] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  const [cleanupOpen, setCleanupOpen] = useState(false);
  const [sessionPanelOpen, setSessionPanelOpen] = useState(false);
  const [keepRecentInput, setKeepRecentInput] = useState("0");
  const [cleaning, setCleaning] = useState(false);
  const [cleanupError, setCleanupError] = useState<string | null>(null);
  const [cleanupResult, setCleanupResult] = useState<string | null>(null);
  const [contextPreview, setContextPreview] = useState<ContextPreview | null>(
    null,
  );
  const [contextLoading, setContextLoading] = useState(false);
  const [queue, setQueue] = useState<QueueSnapshot | null>(null);
  const [queueError, setQueueError] = useState(false);
  const [queueNotice, setQueueNotice] = useState<string | null>(null);
  const [cancellingQueueJobId, setCancellingQueueJobId] = useState<
    number | null
  >(null);
  const [editingQueueJobId, setEditingQueueJobId] = useState<number | null>(
    null,
  );
  const [queueEditSaving, setQueueEditSaving] = useState(false);
  const [promotingQueueJobId, setPromotingQueueJobId] = useState<number | null>(
    null,
  );
  const [queuePauseBusy, setQueuePauseBusy] = useState(false);
  const [files, setFiles] = useState<RoomFiles | null>(null);
  const [filesError, setFilesError] = useState<string | null>(null);
  const [sideTab, setSideTab] = useState<RoomSideTab>(() => readRoomSideTab());
  const [copiedMessageId, setCopiedMessageId] = useState<number | null>(null);
  const [copiedLinkMessageId, setCopiedLinkMessageId] = useState<number | null>(
    null,
  );
  const [reactionBusyId, setReactionBusyId] = useState<number | null>(null);
  const [flashMessageId, setFlashMessageId] = useState<number | null>(null);
  const [messageNotice, setMessageNotice] = useState<string | null>(null);
  const [composerResetToken, setComposerResetToken] = useState(0);

  const cleanupInputRef = useRef<HTMLInputElement | null>(null);
  const sideCloseRef = useRef<HTMLButtonElement | null>(null);
  const sideToggleRef = useRef<HTMLButtonElement | null>(null);
  const sidebarWasOpenRef = useRef(false);
  const reactionBusyRef = useRef<number | null>(null);

  // 重同步后只重拉讨论/委派快照，避免整页 loading 闪烁；两者都按 updatedAt 单调接受。
  const refreshRoomState = useCallback(async () => {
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
      setError(errorMessage(cause));
    }
  }, [roomId]);

  // 聊天状态机（消息/运行/实时事件）由 hook 承担；讨论与委派快照仍由本页持有。
  const {
    messages,
    setMessages,
    messagesRef,
    activeRuns,
    runDurations,
    runIdByMessageId,
    announcement,
    unseenCount,
    pendingInteractions,
    suggestion,
    dismissSuggestion,
    resolveInteraction,
    stickToBottom,
    runningCount,
    contextRefreshKey,
    queueRefreshKey,
    filesRefreshKey,
    historyLoading,
    connected,
    refreshQueue,
    refreshFiles,
    listRef: messageListRef,
    onListScroll: handleMessageListScroll,
    onMessageLayout: handleMessageLayoutChange,
    jumpToLatest,
    resetStick,
    mergeMessage,
    reloadMessages,
  } = useRoomChat(roomId, {
    // 讨论/委派快照按 updatedAt 丢弃迟到广播，与重拉保持同一规则。
    // task 快照由任务页消费，房间页不保留副本。
    onState: (state) => {
      if (state.unit === "discussion") {
        const discussion = state.snapshot;
        setDiscussion((previous) =>
          previous === null || discussion.updatedAt >= previous.updatedAt
            ? discussion
            : previous,
        );
        return;
      }
      if (state.unit === "collaboration") {
        const collaboration = state.snapshot;
        setCollaboration((previous) =>
          previous === null || collaboration.updatedAt >= previous.updatedAt
            ? collaboration
            : previous,
        );
      }
    },
    onResync: refreshRoomState,
    onError: setError,
  });

  // 复制与跳转高亮都是短时反馈，计时器随状态清理。
  useEffect(() => {
    if (copiedMessageId === null) {
      return;
    }
    const timer = window.setTimeout(() => setCopiedMessageId(null), 1500);
    return () => window.clearTimeout(timer);
  }, [copiedMessageId]);

  useEffect(() => {
    if (copiedLinkMessageId === null) {
      return;
    }
    const timer = window.setTimeout(() => setCopiedLinkMessageId(null), 1500);
    return () => window.clearTimeout(timer);
  }, [copiedLinkMessageId]);

  useEffect(() => {
    if (flashMessageId === null) {
      return;
    }
    const timer = window.setTimeout(() => setFlashMessageId(null), 1200);
    return () => window.clearTimeout(timer);
  }, [flashMessageId]);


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

  // 房间名与返回入口收进应用顶栏，页内不再渲染大标题。
  useEffect(() => {
    setChrome(buildRoomChrome(room, roomId));
    return () => setChrome(null);
  }, [room, roomId, setChrome]);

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
    setCleanupOpen(false);
    setKeepRecentInput("0");
    setCleaning(false);
    setCleanupError(null);
    setCleanupResult(null);
    setContextPreview(null);
    setQueue(null);
    setQueueError(false);
    setQueueNotice(null);
    setCancellingQueueJobId(null);
    setEditingQueueJobId(null);
    setQueueEditSaving(false);
    setPromotingQueueJobId(null);
    setQueuePauseBusy(false);
    setComposerResetToken((token) => token + 1);
    setCopiedMessageId(null);
    setReactionBusyId(null);
    setFlashMessageId(null);
    setMessageNotice(null);
    setDiscussion(null);
    setDiscussionError(null);
    setCollaboration(null);
    setCollaborationError(null);
    setStoppingCollaboration(false);
    setMessageFilter("all");
    setAgentFilter(null);

    void (async () => {
      try {
        const [roomList, agentList, latestDiscussion, latestCollaboration] =
          await Promise.all([
            api.rooms.list(),
            api.agents.list(),
            api.discussions.latest(roomId),
            api.collaborations.latest(roomId),
          ]);
        if (cancelled) {
          return;
        }
        setAgents(agentList);
        setRoom(roomList.find((candidate) => candidate.id === roomId) ?? null);
        setDiscussion(latestDiscussion);
        // 快照可能晚于已到达的 WS 事件；只在它更新时覆盖，避免状态回退。
        setCollaboration((previous) =>
          latestCollaboration === null
            ? previous
            : previous === null ||
                latestCollaboration.updatedAt >= previous.updatedAt
              ? latestCollaboration
              : previous,
        );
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
  }, [roomId]);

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

  const openCleanup = useCallback(() => {
    setKeepRecentInput("0");
    setCleanupError(null);
    setCleanupResult(null);
    setCleanupOpen(true);
  }, []);

  const closeCleanup = useCallback(() => {
    if (cleaning) {
      return;
    }
    setCleanupOpen(false);
    setCleanupError(null);
  }, [cleaning]);

  const preview = useMemo(
    () => cleanupPreview(messages, parseKeepRecent(keepRecentInput) ?? 0),
    [messages, keepRecentInput],
  );

  // 模态框打开时聚焦输入并支持 Escape 关闭。
  useEffect(() => {
    if (!cleanupOpen) {
      return;
    }
    cleanupInputRef.current?.focus();
    const handleKeyDown = (event: globalThis.KeyboardEvent): void => {
      if (event.key === "Escape") {
        closeCleanup();
      }
    };
    document.addEventListener("keydown", handleKeyDown);
    return () => document.removeEventListener("keydown", handleKeyDown);
  }, [cleanupOpen, closeCleanup]);

  const submitCleanup = useCallback(async () => {
    if (roomId === null) {
      return;
    }
    const keepRecent = parseKeepRecent(keepRecentInput);
    if (keepRecent === null) {
      setCleanupError("请输入 0 到 5000 之间的整数");
      return;
    }
    setCleaning(true);
    setCleanupError(null);
    try {
      const result = await api.messages.cleanup(roomId, keepRecent);
      setCleanupResult(formatCleanupResult(result));
      setCleanupOpen(false);
      await reloadMessages();
    } catch (cause) {
      setCleanupError(errorMessage(cause));
    } finally {
      setCleaning(false);
    }
  }, [keepRecentInput, reloadMessages, roomId]);

  // 切换筛选后回到最新，避免停留在被过滤掉的旧位置。
  useEffect(() => {
    resetStick();
  }, [messageFilter, agentFilter, resetStick]);

  useEffect(() => {
    if (runningCount === 0) {
      return;
    }
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [runningCount]);

  const agentNameById = useMemo(() => {
    const map = new Map<number, string>();
    for (const agent of agents) {
      map.set(agent.id, agent.name);
    }
    return map;
  }, [agents]);

  const senderName = useCallback(
    (message: Message): string => {
      if (message.senderType === "user") {
        return "我";
      }
      if (message.senderType === "system") {
        return "系统";
      }
      if (message.senderAgentId === null) {
        return "智能体";
      }
      return (
        agentNameById.get(message.senderAgentId) ??
        `智能体#${message.senderAgentId}`
      );
    },
    [agentNameById],
  );

  const messageById = useMemo(() => {
    const map = new Map<number, Message>();
    for (const message of messages) {
      map.set(message.id, message);
    }
    return map;
  }, [messages]);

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

  /** 停止是检查点语义：当前成员与汇总运行结束后不再派发下一轮。 */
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
      setCollaboration(updated);
    } catch (cause) {
      setCollaborationError(errorMessage(cause));
    } finally {
      setStoppingCollaboration(false);
    }
  };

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

  const members = useMemo<MemberView[]>(    () =>
      (room?.memberIds ?? [])
        .map((agentId) => {
          const agent = agents.find((candidate) => candidate.id === agentId);
          return {
            id: agentId,
            name: agent?.name ?? agentNameById.get(agentId) ?? `#${agentId}`,
            builtinRole: agent?.builtinRole ?? null,
          };
        })
        .sort(
          (left, right) =>
            Number(right.builtinRole === "moderator") -
            Number(left.builtinRole === "moderator"),
        ),
    [room, agents, agentNameById],
  );
  const mentionNames = useMemo(
    () => members.map((member) => member.name),
    [members],
  );
  const builtinModerator =
    members.find((member) => member.builtinRole === "moderator") ?? null;
  // 上下文估算优先用内置主持人；没有主持人时用第一位成员。
  const contextAgentId = builtinModerator?.id ?? members[0]?.id ?? null;

  const composer = useRoomComposer({
    roomId,
    members,
    discussionRunning,
    editingQueueJobId,
    setEditingQueueJobId,
    queueEditSaving,
    setQueueEditSaving,
    attachmentLimits,
    dismissSuggestion,
    messages,
    mergeMessage,
    reloadMessages,
    refreshQueue,
    onNotice: setMessageNotice,
    resetToken: composerResetToken,
  });

  useEffect(() => {
    if (roomId === null || contextAgentId === null) {
      setContextPreview(null);
      setContextLoading(false);
      return;
    }
    let cancelled = false;
    setContextLoading(true);
    api.rooms
      .contextPreview(roomId, contextAgentId)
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
  }, [roomId, contextAgentId, contextRefreshKey]);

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
  }, [roomId, queueRefreshKey]);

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
  }, [roomId, filesRefreshKey]);

  useEffect(() => {
    persistRoomSideTab(sideTab);
  }, [sideTab]);

  const cancelQueueJob = async (jobId: number) => {
    if (roomId === null || cancellingQueueJobId !== null) {
      return;
    }
    setCancellingQueueJobId(jobId);
    setQueueNotice(null);
    try {
      await api.rooms.cancelQueueJob(roomId, jobId);
      refreshQueue();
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

  const messageForQueueJob = (job: QueueJob): Message | undefined => {
    if (job.messageId === null) {
      return undefined;
    }
    return messages.find((message) => message.id === job.messageId);
  };

  const startQueueJobEdit = (job: QueueJob) => {
    const message = messageForQueueJob(job);
    if (!canEditQueueJob(job, message) || message === undefined) {
      return;
    }
    setEditingQueueJobId(job.id);
    composer.beginQueueJobEdit(message);
  };

  const cancelQueueJobEdit = () => {
    setEditingQueueJobId(null);
    composer.restoreAfterQueueJobEdit();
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

  // 边聊：复用或创建成员直聊，把引用原文交给直聊 composer 预填。
  const startSideChat = useCallback(
    async (message: Message) => {
      if (message.senderAgentId === null) {
        return;
      }
      setMessageNotice(null);
      try {
        const directRoom = await api.agents.directChat.create(
          message.senderAgentId,
        );
        const excerpt = summarizeReply(message.content, 500);
        navigate(`/chat/room/${directRoom.id}`, {
          state: {
            sideChat: {
              roomId: directRoom.id,
              messageId: message.id,
              excerpt,
            },
          },
        });
      } catch (cause) {
        setMessageNotice(errorMessage(cause));
      }
    },
    [navigate],
  );

  const copyMessage = useCallback(async (message: Message) => {
    try {
      await navigator.clipboard.writeText(message.content);
      setCopiedMessageId(message.id);
      setMessageNotice(null);
    } catch {
      setMessageNotice("复制失败，请手动选择文本");
    }
  }, []);

  const copyMessageLink = useCallback(async (message: Message) => {
    try {
      await navigator.clipboard.writeText(
        buildMessageLink(
          window.location.origin,
          window.location.pathname,
          message.id,
        ),
      );
      setCopiedLinkMessageId(message.id);
      setMessageNotice(null);
    } catch {
      setMessageNotice("复制链接失败，请检查剪贴板权限");
    }
  }, []);

  const toggleReaction = useCallback(
    async (messageId: number, emoji: string) => {
      if (roomId === null || reactionBusyRef.current !== null) {
        return;
      }
      const previous =
        messagesRef.current.find((message) => message.id === messageId)
          ?.reactions ?? [];
      // 先本地切换保证点击即时反馈，失败时回滚到服务端旧值。
      setMessages((current) =>
        current.map((message) =>
          message.id === messageId
            ? { ...message, reactions: applyReactionToggle(previous, emoji) }
            : message,
        ),
      );
      reactionBusyRef.current = messageId;
      setReactionBusyId(messageId);
      setMessageNotice(null);
      try {
        const { reactions } = await api.messages.toggleReaction(
          roomId,
          messageId,
          emoji,
        );
        setMessages((current) =>
          current.map((message) =>
            message.id === messageId
              ? { ...message, reactions }
              : message,
          ),
        );
      } catch (cause) {
        setMessages((current) =>
          current.map((message) =>
            message.id === messageId
              ? { ...message, reactions: previous }
              : message,
          ),
        );
        setMessageNotice(errorMessage(cause));
      } finally {
        reactionBusyRef.current = null;
        setReactionBusyId(null);
      }
    },
    [roomId],
  );

  const jumpToMessage = useCallback((messageId: number) => {
    const target = document.getElementById(`message-${messageId}`);
    if (target === null) {
      setMessageNotice("原消息不在当前筛选结果中");
      return;
    }
    target.scrollIntoView({ behavior: "smooth", block: "center" });
    setFlashMessageId(messageId);
  }, []);


  const runningRuns = useMemo(
    () =>
      Object.values(activeRuns).map((run) => ({
        ...run,
        name: agentNameById.get(run.agentId) ?? `#${run.agentId}`,
        elapsedMs: Math.max(0, now - run.startedAt),
      })),
    [activeRuns, agentNameById, now],
  );

  const visibleMessages = useMemo(
    () =>
      filterMessages(messages, messageFilter, {
        moderatorId: builtinModerator?.id ?? null,
        agentId: agentFilter,
      }),
    [messages, messageFilter, agentFilter, builtinModerator],
  );
  const groupedMessages = useMemo(
    () => groupMessages(visibleMessages),
    [visibleMessages],
  );

  if (loading || historyLoading) {
    return (
      <section className="page">
        <p className="muted">加载中…</p>
      </section>
    );
  }

  if (error !== null || roomId === null) {
    return (
      <section className="page">
        <p className="banner error" role="alert">
          {error ?? "非法的房间地址"}
        </p>
        <Link className="back-link" to="/rooms">
          返回房间列表
        </Link>
      </section>
    );
  }

  return (
    <section className="page room-page page-fixed">
      <p className="sr-only" role="status" aria-live="polite">
        {announcement}
      </p>

      <div className={`room-layout${sidebarOpen ? " side-open" : ""}`}>
        <div className="room-main">
          <div
            className="room-rail"
            role="toolbar"
            aria-label="房间操作"
            aria-orientation="vertical"
          >
            <button
              type="button"
              className="room-rail-button"
              title="运行记录"
              aria-label="运行记录"
              onClick={() => openRunPage()}
            >
              <HistoryIcon />
            </button>
            <button
              type="button"
              className="room-rail-button"
              title="会话"
              aria-label="会话"
              onClick={() => setSessionPanelOpen(true)}
            >
              <SessionsIcon />
            </button>
            <button
              type="button"
              className="room-rail-button is-danger"
              title="清理历史"
              aria-label="清理历史"
              onClick={openCleanup}
            >
              <TrashIcon />
            </button>
            <button
              ref={sideToggleRef}
              type="button"
              className="room-rail-button"
              title={sidebarOpen ? "收起侧栏" : "展开侧栏"}
              aria-label={sidebarOpen ? "收起侧栏" : "展开侧栏"}
              aria-expanded={sidebarOpen}
              aria-controls="room-side"
              onClick={() => setSidebarOpen((open) => !open)}
            >
              <PanelIcon />
            </button>
          </div>

          {discussionError !== null && (
            <p className="banner error" role="alert">
              {discussionError}
            </p>
          )}

          {collaborationError !== null && (
            <p className="banner error" role="alert">
              {collaborationError}
            </p>
          )}

      <div className="chat-shell">
        <div className="chat-panel">
          <RoomTimeline
            room={room}
            messages={messages}
            groupedMessages={groupedMessages}
            messageById={messageById}
            agentNameById={agentNameById}
            builtinModeratorId={builtinModerator?.id ?? null}
            mentionNames={mentionNames}
            runDurations={runDurations}
            runIdByMessageId={runIdByMessageId}
            senderName={senderName}
            messageFilter={messageFilter}
            agentFilter={agentFilter}
            members={members}
            onMessageFilterChange={(filter) => {
              setMessageFilter(filter);
              setAgentFilter(null);
            }}
            onAgentFilterChange={(agentId) => {
              setAgentFilter(agentId);
              if (agentId !== null) {
                setMessageFilter("all");
              }
            }}
            listRef={messageListRef}
            onScroll={handleMessageListScroll}
            onLayoutChange={handleMessageLayoutChange}
            stickToBottom={stickToBottom}
            unseenCount={unseenCount}
            onJumpToLatest={jumpToLatest}
            copiedMessageId={copiedMessageId}
            copiedLinkMessageId={copiedLinkMessageId}
            reactionBusyId={reactionBusyId}
            flashMessageId={flashMessageId}
            onInspectRun={openRunPage}
            onReply={composer.startReply}
            onSideChat={startSideChat}
            onCopy={copyMessage}
            onCopyLink={copyMessageLink}
            onToggleReaction={toggleReaction}
            onJumpToMessage={jumpToMessage}
          />

          <ApprovalCard
            pending={pendingInteractions}
            onSelect={resolveInteraction}
          />

          {composer.composerError !== null && (
            <p className="banner error" role="alert">
              {composer.composerError}
            </p>
          )}

          {messageNotice !== null && (
            <p className="banner error" role="alert">
              {messageNotice}
            </p>
          )}

          <RoomComposer
            editingQueueJobId={editingQueueJobId}
            queueEditSaving={queueEditSaving}
            onCancelQueueJobEdit={cancelQueueJobEdit}
            attachmentInputRef={composer.attachmentInputRef}
            onFilesPicked={composer.addAttachments}
            pendingAttachments={composer.pendingAttachments}
            onRemoveAttachment={composer.removePendingAttachment}
            sending={composer.sending}
            suggestion={suggestion}
            onUseSuggestion={composer.applySuggestion}
            onDismissSuggestion={dismissSuggestion}
            discussionRunning={discussionRunning}
            replyTo={composer.replyTo}
            replyToName={
              composer.replyTo === null ? "" : senderName(composer.replyTo)
            }
            onCancelReply={() => composer.setReplyTo(null)}
            textareaRef={composer.textareaRef}
            draft={composer.draft}
            onChange={composer.handleComposerChange}
            onKeyDown={composer.handleComposerKeyDown}
            onPaste={composer.handleComposerPaste}
            onCursorChange={composer.setCursor}
            onSubmit={composer.send}
            onDrop={composer.handleComposerDrop}
            room={room}
            completionOpen={composer.completionOpen}
            completionKind={composer.completionKind}
            completionOptions={composer.completionOptions}
            activeCompletionIndex={composer.activeCompletionIndex}
            onApplyCompletion={composer.applyCompletion}
            uploading={composer.uploading}
            builtinModeratorName={builtinModerator?.name ?? null}
          />
        </div>
      </div>

        </div>

        <RoomSidebar
          room={room}
          connected={connected}
          members={members}
          builtinModerator={builtinModerator}
          sideTab={sideTab}
          onSideTabChange={setSideTab}
          onSideTabKeyDown={onSideTabKeyDown}
          closeButtonRef={sideCloseRef}
          onClose={() => setSidebarOpen(false)}
          permissionSaving={permissionSaving}
          onChangePermissionMode={changePermissionMode}
          contextAgentId={contextAgentId}
          contextPreview={contextPreview}
          contextLoading={contextLoading}
          runningRuns={runningRuns}
          onOpenRun={openRunPage}
          discussion={discussion}
          discussionRunning={discussionRunning}
          discussionParticipantNames={discussionParticipantNames}
          discussionStopReason={discussionStopReason}
          stoppingDiscussion={stoppingDiscussion}
          resumingDiscussion={resumingDiscussion}
          onStopDiscussion={stopDiscussion}
          onResumeDiscussion={resumeDiscussion}
          collaboration={collaboration}
          collaborationCounts={collaborationCounts}
          collaborationRunning={collaborationRunning}
          collaborationRoundAssignments={collaborationRoundAssignments}
          collaborationSummary={collaborationSummary}
          agentNameById={agentNameById}
          stoppingCollaboration={stoppingCollaboration}
          collaborationStopReason={collaborationStopReason}
          onStopCollaboration={stopCollaboration}
          queue={queue}
          queueNotice={queueNotice}
          queueError={queueError}
          queuePauseBusy={queuePauseBusy}
          onToggleQueuePaused={toggleQueuePaused}
          messages={messages}
          now={now}
          cancellingQueueJobId={cancellingQueueJobId}
          promotingQueueJobId={promotingQueueJobId}
          editingQueueJobId={editingQueueJobId}
          queueEditSaving={queueEditSaving}
          onCancelJob={cancelQueueJob}
          onPromoteJob={promoteQueueJob}
          onEditJob={startQueueJobEdit}
          roomId={roomId}
          files={files}
          filesError={filesError}
          onRefreshFiles={() => void refreshFiles()}
          onFilesError={setFilesError}
          onInsertMention={composer.insertMention}
        />
      </div>

      {sidebarOpen && (
        <button
          type="button"
          className="room-side-backdrop"
          aria-label="关闭房间侧栏"
          onClick={() => setSidebarOpen(false)}
        />
      )}

      {cleanupResult !== null && (
        <p className="banner success" role="status">
          {cleanupResult}
        </p>
      )}

      {sessionPanelOpen && (
        <SessionPanel
          roomId={roomId}
          members={members}
          onClose={() => setSessionPanelOpen(false)}
        />
      )}

      {cleanupOpen && (
        <CleanupDialog
          keepRecentInput={keepRecentInput}
          cleaning={cleaning}
          preview={preview}
          error={cleanupError}
          inputRef={cleanupInputRef}
          onKeepRecentChange={(value) => {
            setKeepRecentInput(value);
            setCleanupError(null);
          }}
          onClose={closeCleanup}
          onSubmit={() => void submitCleanup()}
        />
      )}
    </section>
  );
}
