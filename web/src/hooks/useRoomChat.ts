import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type Dispatch,
  type RefObject,
  type SetStateAction,
} from "react";
import type {
  InteractionRecord,
  Message,
  RoomEvent,
  RoomState,
  RoomSuggestion,
  RunActivity,
} from "@moon/shared";
import { api, errorMessage } from "../api/client";
import { useRoomEvents } from "../ws/useRoomEvents";
import {
  initialRoomChatState,
  roomChatReducer,
  type ActiveRun,
  type PendingInteraction,
  type RoomChatAction,
  type RoomChatEffect,
  type RoomChatState,
} from "./roomChatReducer";

// 既有导出位置保持不变：RoomPage 从这里 re-export，页面与测试都依赖它。
export { collectStreamingRuns, isEventForRoom, mergeMessages } from "./roomChatReducer";
export type { ActiveRun, PendingInteraction } from "./roomChatReducer";

export interface RoomChatOptions {
  /** 房间状态快照；状态由页面持有，hook 只上抛，合并规则由页面决定。 */
  onState?: (state: RoomState) => void;
  /** 实时链路要求重同步时回调；页面据此重拉讨论/委派等 REST 快照。 */
  onResync?: () => void;
  /** 历史消息加载或重拉失败时上报，由页面决定错误条展示。 */
  onError?: (message: string) => void;
  /** 是否收集 `run_activity` 并加载房间历史活动；默认关闭，房间页不因活动重渲染。 */
  collectActivities?: boolean;
  /**
   * 虚拟化列表：滚动停止后再判定贴底。
   *
   * 虚拟化测量会跨多帧改变总高并钳制 scrollTop，瞬时 distance 会把贴底误判成
   * 上滚；默认关闭，房间页保持逐事件判定。
   */
  deferScrollSettle?: boolean;
}

/**
 * 拉取房间级交互：一次请求同时恢复待审批与无主记录。
 *
 * 待审批只存在服务端内存，WS 断开期间产生的事件无法补发；页面加载与重同步
 * 都必须走这里恢复，否则卡片会缺失，运行只能等到超时被拒绝。无主记录来自
 * `interactions` 表，运行结束或进程重启后仍可重新运行/放弃。
 */
async function fetchRoomInteractions(roomId: number): Promise<{
  pending: PendingInteraction[];
  orphaned: InteractionRecord[];
}> {
  const records = await api.rooms.interactions(roomId);
  const pending: PendingInteraction[] = [];
  const orphaned: InteractionRecord[] = [];
  for (const record of records) {
    if (record.status === "pending") {
      pending.push({ runId: record.runId, request: record.request });
    } else {
      orphaned.push(record);
    }
  }
  return { pending, orphaned };
}

/** 活动不是审计账本：历史活动拉取失败时降级为缺省快照，不阻断消息加载。 */
async function fetchRoomActivities(
  roomId: number,
): Promise<RunActivity[] | undefined> {
  try {
    return await api.runs.activities(roomId);
  } catch {
    return undefined;
  }
}

type QueuedEventAction = Extract<RoomChatAction, { kind: "event" }>;

/** 帧调度：浏览器用 rAF，无 rAF 环境回退到 16ms 定时器。 */
function scheduleFrame(callback: () => void): number {
  if (
    typeof window !== "undefined" &&
    typeof window.requestAnimationFrame === "function"
  ) {
    return window.requestAnimationFrame(callback);
  }
  return globalThis.setTimeout(callback, 16) as unknown as number;
}

function cancelScheduledFrame(id: number): void {
  if (
    typeof window !== "undefined" &&
    typeof window.cancelAnimationFrame === "function"
  ) {
    window.cancelAnimationFrame(id);
  } else {
    globalThis.clearTimeout(id);
  }
}

export interface RoomChat {
  messages: Message[];
  setMessages: Dispatch<SetStateAction<Message[]>>;
  /** 事件处理里需要读最新消息（如表情回滚），避免额外依赖触发重建。 */
  messagesRef: RefObject<Message[]>;
  activeRuns: Record<number, ActiveRun>;
  runDurations: Record<number, number>;
  runIdByMessageId: Record<number, number>;
  /** 运行 id → 历史持久化与实时事件合并后的活动快照。 */
  activitiesByRun: Record<number, RunActivity[]>;
  announcement: string;
  unseenCount: number;
  /** 待审批交互，按过期时间升序；卡片据此渲染。 */
  pendingInteractions: PendingInteraction[];
  /** 无主/过期/取消的交互，按创建时间升序；卡片据此渲染。 */
  orphanedInteractions: InteractionRecord[];
  /** 重新运行无主审批的原成员；成功后从无主列表移除。 */
  retryInteraction: (interactionId: number) => Promise<void>;
  /** 放弃无主/过期/取消的审批；成功后从无主列表移除。 */
  abandonInteraction: (interactionId: number) => Promise<void>;
  /** 最近一次成功运行生成的建议；发送新消息、切房或关闭后为 null。 */
  suggestion: RoomSuggestion | null;
  /** 本页关闭建议条；不影响服务端缓存。 */
  dismissSuggestion: () => void;
  /** 提交所选审批选项；成功后等 `interaction_resolved` 移除卡片，失败抛给调用方。 */
  resolveInteraction: (
    interactionId: string,
    optionId: string,
  ) => Promise<void>;
  stickToBottom: boolean;
  runningCount: number;
  contextRefreshKey: number;
  queueRefreshKey: number;
  filesRefreshKey: number;
  /** 首次历史快照尚未落地时为 true，避免空态先闪一下。 */
  historyLoading: boolean;
  connected: boolean;
  /** 页面主动触发上下文用量/队列/文件刷新（发送消息、取消队列任务等）。 */
  refreshContext: () => void;
  refreshQueue: () => void;
  refreshFiles: () => void;
  /** 消息滚动容器；贴底判定与自动跟随都基于它。 */
  listRef: RefObject<HTMLDivElement | null>;
  onListScroll: () => void;
  onMessageLayout: () => void;
  jumpToLatest: () => void;
  /** 筛选变化后回到最新；已读由读位上报推进，不在此清零。 */
  resetStick: () => void;
  /** 用服务端 unreadCount 初始化/校正未读数。 */
  syncUnseenCount: (count: number) => void;
  /** 读位上报成功后清零未读数。 */
  markSeen: () => void;
  /** 虚拟化总高变化：进入几何稳定窗口，期间忽略瞬时滚动位置。 */
  beginGeometrySettle: () => void;
  /** 用户开始滚动：结束几何稳定窗口；上滚时立即取消贴底。 */
  endGeometrySettle: (up: boolean) => void;
  mergeMessage: (incoming: Message) => void;
  reloadMessages: () => Promise<void>;
}

/**
 * 房间聊天状态机：历史消息加载、实时事件分派、运行登记与滚动贴底。
 *
 * 状态变更全部交给纯函数 `roomChatReducer`，副作用以数据返回后在此统一应用；
 * RoomPage 与直聊页共用本 hook，讨论/委派快照通过 `onState` 上抛给页面。
 */
export function useRoomChat(
  roomId: number | null,
  options: RoomChatOptions = {},
): RoomChat {
  const [state, setState] = useState<RoomChatState>(initialRoomChatState);
  // 事件在同一 tick 内连续到达时必须读到最新状态，不能依赖渲染后的 state。
  const stateRef = useRef<RoomChatState>(initialRoomChatState);
  const [stickToBottom, setStickToBottom] = useState(true);
  const [contextRefreshKey, setContextRefreshKey] = useState(0);
  const [queueRefreshKey, setQueueRefreshKey] = useState(0);
  const [filesRefreshKey, setFilesRefreshKey] = useState(0);
  const [historyLoading, setHistoryLoading] = useState(roomId !== null);

  const messagesRef = useRef<Message[]>(initialRoomChatState.messages);
  const stickRef = useRef(true);
  const scrollSettleRef = useRef<number | null>(null);
  const geometrySettleRef = useRef<number | null>(null);
  const lastScrollHeightRef = useRef<number | null>(null);
  const lastScrollTopRef = useRef<number | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);
  const optionsRef = useRef(options);
  const reloadSequence = useRef(0);
  const reloadMessagesRef = useRef<() => Promise<void>>(async () => {});
  // 实时事件先入队，每帧只提交一次；非事件 action 会先冲刷队列。
  const eventQueueRef = useRef<QueuedEventAction[]>([]);
  const eventFrameRef = useRef<number | null>(null);

  // 回调可能每次渲染都是新函数；用 ref 承接，避免事件处理随之重建。
  useEffect(() => {
    optionsRef.current = options;
  });

  useEffect(() => {
    messagesRef.current = state.messages;
  }, [state.messages]);

  const applyEffect = useCallback((effect: RoomChatEffect) => {
    switch (effect.kind) {
      case "refresh":
        if (effect.target === "context") {
          setContextRefreshKey((key) => key + 1);
        } else if (effect.target === "queue") {
          setQueueRefreshKey((key) => key + 1);
        } else {
          setFilesRefreshKey((key) => key + 1);
        }
        return;
      case "reload_messages":
        void reloadMessagesRef.current();
        return;
      case "state":
        optionsRef.current.onState?.(effect.state);
        return;
      case "resync":
        optionsRef.current.onResync?.();
        return;
    }
  }, []);

  /**
   * 把队列中的实时事件按到达顺序折叠，只提交一次 state。
   *
   * reducer 仍是唯一语义来源；effects 按顺序收集后统一应用，避免同帧事件
   * 触发多次渲染，同时保持与逐条处理相同的副作用顺序。
   */
  const flushEventBatch = useCallback(() => {
    if (eventFrameRef.current !== null) {
      cancelScheduledFrame(eventFrameRef.current);
      eventFrameRef.current = null;
    }
    const queued = eventQueueRef.current;
    if (queued.length === 0) {
      return;
    }
    eventQueueRef.current = [];

    let next = stateRef.current;
    const effects: RoomChatEffect[] = [];
    for (const action of queued) {
      const result = roomChatReducer(next, action);
      next = result.state;
      effects.push(...result.effects);
    }
    if (next !== stateRef.current) {
      stateRef.current = next;
      setState(next);
    }
    for (const effect of effects) {
      applyEffect(effect);
    }
  }, [applyEffect]);

  /** 唯一的状态写入口：纯 reducer 计算后同步写入，再应用副作用。 */
  const dispatchAction = useCallback(
    (action: RoomChatAction) => {
      if (action.kind !== "event") {
        flushEventBatch();
      }
      const result = roomChatReducer(stateRef.current, action);
      stateRef.current = result.state;
      setState(result.state);
      for (const effect of result.effects) {
        applyEffect(effect);
      }
    },
    [applyEffect, flushEventBatch],
  );

  /** 历史清理后整体重拉；清理期间房间被判定为空闲，不存在流式消息。 */
  const reloadMessages = useCallback(async () => {
    if (roomId === null) {
      return;
    }
    const request = ++reloadSequence.current;
    const wantsActivities = optionsRef.current.collectActivities === true;
    try {
      const [messages, activities] = await Promise.all([
        api.messages.list(roomId),
        wantsActivities
          ? fetchRoomActivities(roomId)
          : Promise.resolve(undefined),
      ]);
      // 清理后的快照整体替换消息与活动，旧运行的活动随之清除。
      if (request !== reloadSequence.current) return;
      dispatchAction({ kind: "replace_history", messages, activities });
    } catch (cause) {
      if (request === reloadSequence.current) {
        optionsRef.current.onError?.(errorMessage(cause));
      }
    }
  }, [roomId, dispatchAction]);

  // effect 里通过 ref 触发重拉，避免 applyEffect 与 reloadMessages 互相依赖。
  useEffect(() => {
    reloadMessagesRef.current = reloadMessages;
    return () => {
      reloadSequence.current += 1;
    };
  }, [reloadMessages]);

  /** 页面侧的整表替换/补丁：读到最新消息表后写回。 */
  const setMessages = useCallback<Dispatch<SetStateAction<Message[]>>>((value) => {
    flushEventBatch();
    const current = stateRef.current;
    const next =
      typeof value === "function"
        ? (value as (previous: Message[]) => Message[])(current.messages)
        : value;
    if (next === current.messages) {
      return;
    }
    const updated = { ...current, messages: next };
    stateRef.current = updated;
    setState(updated);
  }, [flushEventBatch]);

  /** 按 id 合并：已存在则按状态优先级取更新的一份，否则按 seq 插入。 */
  const mergeMessage = useCallback(
    (incoming: Message) => {
      dispatchAction({ kind: "history", messages: [incoming] });
    },
    [dispatchAction],
  );

  const handleEvent = useCallback(
    (event: RoomEvent) => {
      if (roomId === null) {
        return;
      }
      eventQueueRef.current.push({
        kind: "event",
        event,
        roomId,
        atBottom: stickRef.current,
        now: Date.now(),
        collectActivities: optionsRef.current.collectActivities === true,
      });
      if (eventFrameRef.current !== null) {
        return;
      }
      eventFrameRef.current = scheduleFrame(() => {
        eventFrameRef.current = null;
        flushEventBatch();
      });
    },
    [flushEventBatch, roomId],
  );

  const { connected, resyncToken } = useRoomEvents(roomId, handleEvent);

  // 卸载时取消尚未提交的帧，避免回调读取已失效的页面状态。
  useEffect(() => {
    return () => {
      eventQueueRef.current = [];
      if (eventFrameRef.current !== null) {
        cancelScheduledFrame(eventFrameRef.current);
        eventFrameRef.current = null;
      }
    };
  }, []);

  // 服务端确认无法按 seq 补齐（或判定服务端序号已重置）：以服务端快照为准，
  // 合并消息并按 `streaming` 状态重建运行登记，再让页面重拉讨论/委派。
  const resyncSeenRef = useRef(0);
  useEffect(() => {
    if (resyncToken === resyncSeenRef.current) {
      return;
    }
    resyncSeenRef.current = resyncToken;
    if (roomId === null) {
      return;
    }

    const request = ++reloadSequence.current;
    let cancelled = false;
    void (async () => {
      const wantsActivities = optionsRef.current.collectActivities === true;
      const [messagesResult, activities] = await Promise.all([
        api.messages.list(roomId).then(
          (value) => ({ ok: true as const, value }),
          (cause: unknown) => ({ ok: false as const, cause }),
        ),
        wantsActivities
          ? fetchRoomActivities(roomId)
          : Promise.resolve(undefined),
      ]);
      if (cancelled) {
        return;
      }
      const current = request === reloadSequence.current;
      if (current && !messagesResult.ok) {
        optionsRef.current.onError?.(errorMessage(messagesResult.cause));
      }
      const messages = current && messagesResult.ok ? messagesResult.value : null;
      // 拉取失败也要派发：页面级重拉不依赖消息请求是否成功。
      dispatchAction({
        kind: "resync",
        messages,
        now: Date.now(),
        activities: current ? activities : undefined,
      });

      // 重同步以服务端交互表为准：WS 断线期间的结果事件已无法补发。
      try {
        const restored = await fetchRoomInteractions(roomId);
        if (!cancelled) {
          dispatchAction({
            kind: "interactions_restored",
            pending: restored.pending,
            orphaned: restored.orphaned,
            replace: true,
          });
        }
      } catch (cause) {
        if (!cancelled) {
          optionsRef.current.onError?.(errorMessage(cause));
        }
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [resyncToken, roomId, dispatchAction]);

  // 切房先丢弃旧房间尚未提交的实时事件，再清空聊天状态机。
  useEffect(() => {
    eventQueueRef.current = [];
    if (eventFrameRef.current !== null) {
      cancelScheduledFrame(eventFrameRef.current);
      eventFrameRef.current = null;
    }
    dispatchAction({ kind: "reset" });
    stickRef.current = true;
    setStickToBottom(true);

    if (roomId === null) {
      setHistoryLoading(false);
      return;
    }

    let cancelled = false;
    const request = reloadSequence.current;
    setHistoryLoading(true);
    void (async () => {
      try {
        const wantsActivities = optionsRef.current.collectActivities === true;
        const [history, activities] = await Promise.all([
          api.messages.list(roomId),
          wantsActivities
            ? fetchRoomActivities(roomId)
            : Promise.resolve(undefined),
        ]);
        if (cancelled || request !== reloadSequence.current) {
          return;
        }
        // 历史快照与已到达的实时消息/活动合并，避免覆盖流式增量与实时事件。
        dispatchAction({ kind: "history", messages: history, activities });
      } catch (cause) {
        if (!cancelled && request === reloadSequence.current) {
          optionsRef.current.onError?.(errorMessage(cause));
        }
      } finally {
        if (!cancelled) {
          setHistoryLoading(false);
        }
      }
    })();

    // 建议只存在服务端内存：进入房间补拉一次，过期判断交给 reducer。
    void (async () => {
      try {
        const response = await api.rooms.suggestion(roomId);
        if (!cancelled) {
          dispatchAction({
            kind: "restore_suggestion",
            suggestion: response.suggestion,
          });
        }
      } catch {
        // 建议是可降级能力：拉取失败不打扰用户。
      }
    })();

    // 页面加载时恢复服务端仍在等待的审批与无主记录；与实时先到的事件合并。
    void (async () => {
      try {
        const restored = await fetchRoomInteractions(roomId);
        if (!cancelled) {
          dispatchAction({
            kind: "interactions_restored",
            pending: restored.pending,
            orphaned: restored.orphaned,
            replace: false,
          });
        }
      } catch (cause) {
        if (!cancelled) {
          optionsRef.current.onError?.(errorMessage(cause));
        }
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [roomId, dispatchAction]);

  const runningCount = Object.keys(state.activeRuns).length;

  const pendingInteractions = useMemo(
    () =>
      Object.values(state.pendingInteractions).sort(
        (left, right) => left.request.expiresAt - right.request.expiresAt,
      ),
    [state.pendingInteractions],
  );

  const orphanedInteractions = useMemo(
    () =>
      Object.values(state.orphanedInteractions).sort(
        (left, right) => left.createdAt - right.createdAt,
      ),
    [state.orphanedInteractions],
  );

  const dismissSuggestion = useCallback(() => {
    dispatchAction({ kind: "dismiss_suggestion" });
  }, [dispatchAction]);

  const resolveInteraction = useCallback(
    async (interactionId: string, optionId: string) => {
      if (roomId === null) {
        return;
      }
      const entry = stateRef.current.pendingInteractions[interactionId];
      if (entry === undefined) {
        return;
      }
      // 成功后不本地删除：等 `interaction_resolved` 事件移除卡片，
      // 这样服务端决策与前端展示始终一致；失败抛给卡片提示并保留。
      await api.runs.resolveInteraction(roomId, entry.runId, interactionId, {
        action: "select",
        optionId,
      });
    },
    [roomId],
  );

  const scrollToBottom = useCallback((behavior: ScrollBehavior = "auto") => {
    const list = listRef.current;
    if (list === null) {
      return;
    }
    if (behavior === "smooth") {
      list.scrollTo({ top: list.scrollHeight, behavior });
      return;
    }
    list.scrollTop = list.scrollHeight;
  }, []);

  // Markdown chunk 加载完成后内容高度会变化；若仍贴底，再滚一次。
  useEffect(() => {
    let active = true;
    void import("../components/MarkdownContent").then(() => {
      if (!active || !stickRef.current) {
        return;
      }
      scrollToBottom();
    });
    return () => {
      active = false;
    };
  }, [scrollToBottom]);

  // messages 每次变化都代表内容高度可能变化；只有用户仍在底部时才跟随。
  useLayoutEffect(() => {
    if (!stickRef.current) {
      return;
    }
    scrollToBottom();
  }, [state.messages, stickToBottom, scrollToBottom]);

  // 运行状态条出现或消失会改变列表可视高度；仍在底部时重新贴底。
  useEffect(() => {
    if (!stickRef.current) {
      return;
    }
    scrollToBottom();
  }, [runningCount, scrollToBottom]);

  const applyScrollState = useCallback(() => {
    const list = listRef.current;
    if (list === null) {
      return;
    }
    const distance = list.scrollHeight - list.scrollTop - list.clientHeight;
    const nextStick = distance < 80;
    stickRef.current = nextStick;
    setStickToBottom(nextStick);
  }, []);

  const endGeometrySettle = useCallback(
    (up: boolean) => {
      if (geometrySettleRef.current !== null) {
        window.clearTimeout(geometrySettleRef.current);
        geometrySettleRef.current = null;
      }
      // 用户开始滚动：以当前几何为新基线，后续事件按真实方向判定。
      const list = listRef.current;
      if (list !== null) {
        lastScrollHeightRef.current = list.scrollHeight;
        lastScrollTopRef.current = list.scrollTop;
      }
      // 上滚意图先取消贴底，防止新挂载行的 Markdown 回调在滚动事件到达前
      // 把列表拉回底部；回到底部时 scroll 事件会立即恢复。
      if (up) {
        stickRef.current = false;
        setStickToBottom(false);
      }
    },
    [],
  );

  const beginGeometrySettle = useCallback(() => {
    if (!optionsRef.current.deferScrollSettle || !stickRef.current) {
      return;
    }
    if (geometrySettleRef.current !== null) {
      window.clearTimeout(geometrySettleRef.current);
    }
    // 虚拟化测量会跨多帧调整总高与 scrollTop；窗口内忽略瞬时位置，
    // 稳定后若仍贴底则重新贴底，避免把测量调整误判成用户上滚。
    geometrySettleRef.current = window.setTimeout(() => {
      geometrySettleRef.current = null;
      if (stickRef.current) {
        scrollToBottom();
      }
    }, 250);
  }, [scrollToBottom]);

  const scheduleScrollSettle = useCallback(() => {
    if (scrollSettleRef.current !== null) {
      window.clearTimeout(scrollSettleRef.current);
    }
    scrollSettleRef.current = window.setTimeout(() => {
      scrollSettleRef.current = null;
      const list = listRef.current;
      if (list === null) {
        return;
      }
      const distance = list.scrollHeight - list.scrollTop - list.clientHeight;
      if (distance < 80) {
        applyScrollState();
        return;
      }
      // 几何已稳定但仍不在底部：原本贴底时重新贴底，避免测量改变锚点；
      // 已上滚时保持不贴底，等用户自己回到最新。
      if (stickRef.current) {
        scrollToBottom();
      }
    }, 150);
  }, [applyScrollState, scrollToBottom]);

  const onListScroll = useCallback(() => {
    const list = listRef.current;
    if (list === null) {
      return;
    }
    if (geometrySettleRef.current !== null) {
      return;
    }
    if (!optionsRef.current.deferScrollSettle) {
      applyScrollState();
      return;
    }
    const height = list.scrollHeight;
    const top = list.scrollTop;
    const previousHeight = lastScrollHeightRef.current;
    const previousTop = lastScrollTopRef.current;
    lastScrollHeightRef.current = height;
    lastScrollTopRef.current = top;
    const distance = height - top - list.clientHeight;
    if (distance < 80) {
      // 已到真实底部：立即恢复贴底，不等几何稳定。
      if (scrollSettleRef.current !== null) {
        window.clearTimeout(scrollSettleRef.current);
        scrollSettleRef.current = null;
      }
      applyScrollState();
      return;
    }
    if (previousHeight === null) {
      // 首次事件可能仍在测量中，先等几何稳定。
      scheduleScrollSettle();
      return;
    }
    const geometryChanged = previousHeight !== height;
    const moved = previousTop !== null && previousTop !== top;
    if (!geometryChanged && moved) {
      // 总高不变而位置变化是用户滚动：立即更新贴底/回到最新。
      if (scrollSettleRef.current !== null) {
        window.clearTimeout(scrollSettleRef.current);
        scrollSettleRef.current = null;
      }
      applyScrollState();
      return;
    }
    // 总高变化（虚拟化测量/钳制）或位置未动：等停止后再判定，
    // 避免测量期瞬时 distance 把贴底永久置为 false。
    scheduleScrollSettle();
  }, [applyScrollState, scheduleScrollSettle]);

  useEffect(() => {
    return () => {
      if (scrollSettleRef.current !== null) {
        window.clearTimeout(scrollSettleRef.current);
        scrollSettleRef.current = null;
      }
      if (geometrySettleRef.current !== null) {
        window.clearTimeout(geometrySettleRef.current);
        geometrySettleRef.current = null;
      }
    };
  }, []);

  const jumpToLatest = useCallback(() => {
    stickRef.current = true;
    setStickToBottom(true);
    // 虚拟化列表的总高随测量变化，平滑滚动会被锚点调整打断；
    // 直接跳到末尾，下一帧由虚拟窗口补齐末行。
    scrollToBottom(optionsRef.current.deferScrollSettle ? "auto" : "smooth");
  }, [scrollToBottom]);

  const onMessageLayout = useCallback(() => {
    if (!stickRef.current) {
      return;
    }
    scrollToBottom();
  }, [scrollToBottom]);

  const resetStick = useCallback(() => {
    stickRef.current = true;
    setStickToBottom(true);
    scrollToBottom();
  }, [scrollToBottom]);

  const syncUnseenCount = useCallback(
    (count: number) => dispatchAction({ kind: "unseen_sync", count }),
    [dispatchAction],
  );
  const markSeen = useCallback(
    () => dispatchAction({ kind: "mark_seen" }),
    [dispatchAction],
  );

  const refreshContext = useCallback(() => {
    setContextRefreshKey((key) => key + 1);
  }, []);

  const refreshQueue = useCallback(() => {
    setQueueRefreshKey((key) => key + 1);
  }, []);

  const refreshFiles = useCallback(() => {
    setFilesRefreshKey((key) => key + 1);
  }, []);

  const retryInteraction = useCallback(
    async (interactionId: number) => {
      if (roomId === null) {
        return;
      }
      await api.rooms.retryInteraction(roomId, interactionId);
      dispatchAction({ kind: "interaction_removed", interactionId });
      // 新运行通过队列启动：刷新队列卡，运行本身由 WS 事件到达。
      refreshQueue();
    },
    [roomId, dispatchAction, refreshQueue],
  );

  const abandonInteraction = useCallback(
    async (interactionId: number) => {
      if (roomId === null) {
        return;
      }
      await api.rooms.abandonInteraction(roomId, interactionId);
      dispatchAction({ kind: "interaction_removed", interactionId });
    },
    [roomId, dispatchAction],
  );

  return {
    messages: state.messages,
    setMessages,
    messagesRef,
    activeRuns: state.activeRuns,
    runDurations: state.runDurations,
    runIdByMessageId: state.runIdByMessageId,
    activitiesByRun: state.activitiesByRun,
    announcement: state.announcement,
    unseenCount: state.unseenCount,
    pendingInteractions,
    orphanedInteractions,
    retryInteraction,
    abandonInteraction,
    suggestion: state.suggestion,
    dismissSuggestion,
    resolveInteraction,
    stickToBottom,
    runningCount,
    contextRefreshKey,
    queueRefreshKey,
    filesRefreshKey,
    historyLoading,
    connected,
    refreshContext,
    refreshQueue,
    refreshFiles,
    listRef,
    onListScroll,
    onMessageLayout,
    jumpToLatest,
    resetStick,
    syncUnseenCount,
    markSeen,
    beginGeometrySettle,
    endGeometrySettle,
    mergeMessage,
    reloadMessages,
  };
}
