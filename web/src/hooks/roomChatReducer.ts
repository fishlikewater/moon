import type {
  InteractionRecord,
  InteractionRequest,
  Message,
  MessageStatus,
  RoomEvent,
  RoomState,
  RoomSuggestion,
  RunActivity,
} from "@moon/shared";

/** 进行中的运行：运行状态条与耗时展示用。 */
export interface ActiveRun {
  runId: number;
  agentId: number;
  messageId: number;
  startedAt: number;
}

/** 一条待审批交互及其运行；提交接口需要 runId。 */
export interface PendingInteraction {
  runId: number;
  request: InteractionRequest;
}

/** 房间聊天状态：消息、运行登记与未读提示，全部由事件驱动。 */
export interface RoomChatState {
  messages: Message[];
  activeRuns: Record<number, ActiveRun>;
  /** 已结束运行的耗时（毫秒），按 runId 记录。 */
  runDurations: Record<number, number>;
  /** 消息 id → 运行 id；阶段消息没有 runId 时用它回溯所属运行。 */
  runIdByMessageId: Record<number, number>;
  /** 运行 id → 活动列表；历史持久化快照与实时事件按 runId、seq 合并后的有序快照。 */
  activitiesByRun: Record<number, RunActivity[]>;
  /** 屏幕阅读器播报文案。 */
  announcement: string;
  unseenCount: number;
  /** 待人工审批的交互，按请求 id；运行结束或提交成功后移除。 */
  pendingInteractions: Record<string, PendingInteraction>;
  /** 无主/过期/取消的交互，按持久化行 id；retry/abandon 后移除。 */
  orphanedInteractions: Record<number, InteractionRecord>;
  /** 最近一次成功运行生成的「建议下一提示」；发送新消息或切房后清除。 */
  suggestion: RoomSuggestion | null;
  /** 进入房间补拉的建议先暂存，等历史消息到达后再判断是否过期。 */
  pendingSuggestion: RoomSuggestion | null;
}

/**
 * 事件处理的副作用。
 *
 * reducer 只产出数据，由 `useRoomChat` 统一应用（刷新键、重拉、页面回调），
 * 保持 reducer 纯净、可单测。
 */
export type RoomChatEffect =
  | { kind: "refresh"; target: "context" | "queue" | "files" }
  | { kind: "reload_messages" }
  | { kind: "state"; state: RoomState }
  | { kind: "resync" };

export type RoomChatAction =
  | { kind: "reset" }
  /** 关闭建议条；不影响服务端缓存。 */
  | { kind: "dismiss_suggestion" }
  /** 已看到最新消息：未读数清零；仅由服务端读位上报成功后调用。 */
  | { kind: "mark_seen" }
  /** 服务端未读数初始化/校正；覆盖页面会话内的本地猜测值。 */
  | { kind: "unseen_sync"; count: number }
  /** 与已有消息合并（历史加载、重拉）；可选 activities 快照与现有实时活动合并。 */
  | {
      kind: "history";
      messages: Message[];
      activities?: readonly RunActivity[];
    }
  /** 整体替换（历史被清理后重拉）；activities 为新完整快照，缺省清空旧活动。 */
  | {
      kind: "replace_history";
      messages: Message[];
      activities?: readonly RunActivity[];
    }
  /** 重同步：messages 与 activities 为服务端快照，拉取失败时消息为 null、活动缺省。 */
  | {
      kind: "resync";
      messages: Message[] | null;
      now: number;
      activities?: readonly RunActivity[];
    }
  /** 进入房间时补拉的服务端建议；与当前消息不一致时丢弃。 */
  | { kind: "restore_suggestion"; suggestion: RoomSuggestion | null }
  /** 服务端待审批快照：`replace` 为 true 时整体替换（重同步），否则合并。 */
  | {
      kind: "interactions_restored";
      pending: PendingInteraction[];
      orphaned?: InteractionRecord[];
      replace: boolean;
    }
  /** retry/abandon 成功后本地移除无主记录。 */
  | { kind: "interaction_removed"; interactionId: number }
  | {
      kind: "event";
      event: RoomEvent;
      /** 当前房间；跨房事件直接丢弃。 */
      roomId: number;
      /** 收到事件时列表是否贴底；不贴底才累积未读数。 */
      atBottom: boolean;
      now: number;
      /** 直聊启用活动收集；房间默认关闭，避免逐条活动触发重渲染。 */
      collectActivities?: boolean;
    };

export interface RoomChatResult {
  state: RoomChatState;
  effects: RoomChatEffect[];
}

/** 最后一条 agent reply 所属运行；没有回复时返回 null。 */
function latestAgentReplyRunId(messages: readonly Message[]): number | null {
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    const message = messages[index];
    if (
      message.senderType === "agent" &&
      message.kind === "reply" &&
      message.runId !== null
    ) {
      return message.runId;
    }
  }
  return null;
}

/** 历史快照推进后，建议的 runId 不再对应最后一条回复即视为过期。 */
function pruneStaleSuggestion(
  suggestion: RoomSuggestion | null,
  messages: readonly Message[],
): RoomSuggestion | null {
  if (suggestion === null) {
    return null;
  }
  return latestAgentReplyRunId(messages) === suggestion.runId
    ? suggestion
    : null;
}

/** 同一房间的建议按 runId 单调接受：旧运行晚到的结果不覆盖新建议。 */
function pickNewerSuggestion(
  left: RoomSuggestion | null,
  right: RoomSuggestion | null,
): RoomSuggestion | null {
  if (left === null || right === null) {
    return left ?? right;
  }
  return right.runId >= left.runId ? right : left;
}

/** 历史到达后合并暂存建议，并按最后一条回复的 runId 丢弃过期项。 */
function applyHistorySuggestion(
  state: RoomChatState,
  messages: readonly Message[],
): {
  suggestion: RoomSuggestion | null;
  pendingSuggestion: RoomSuggestion | null;
} {
  const pending = state.pendingSuggestion;
  const merged =
    pending === null
      ? state.suggestion
      : pickNewerSuggestion(state.suggestion, pending);
  return {
    suggestion: pruneStaleSuggestion(merged, messages),
    pendingSuggestion: null,
  };
}

export const initialRoomChatState: RoomChatState = {
  messages: [],
  activeRuns: {},
  runDurations: {},
  runIdByMessageId: {},
  activitiesByRun: {},
  announcement: "",
  unseenCount: 0,
  pendingInteractions: {},
  orphanedInteractions: {},
  suggestion: null,
  pendingSuggestion: null,
};

/** 与服务端运行活动注册表一致：单运行最多保留 300 条。 */
export const MAX_ACTIVITIES_PER_RUN = 300;

/** 同一运行内按 seq 去重升序，并保留最新 300 条。 */
function sortAndCapActivities(
  bySeq: Map<number, RunActivity>,
): RunActivity[] {
  const sorted = [...bySeq.values()].sort(
    (left, right) => left.seq - right.seq,
  );
  return sorted.length > MAX_ACTIVITIES_PER_RUN
    ? sorted.slice(sorted.length - MAX_ACTIVITIES_PER_RUN)
    : sorted;
}

/** 同一运行内按 seq 去重升序，并保留最新 300 条。 */
function mergeRunActivities(
  current: readonly RunActivity[],
  incoming: RunActivity,
): RunActivity[] {
  const bySeq = new Map<number, RunActivity>();
  for (const activity of current) {
    bySeq.set(activity.seq, activity);
  }
  bySeq.set(incoming.seq, incoming);
  return sortAndCapActivities(bySeq);
}

/**
 * 把可选历史活动快照并入或替换 `activitiesByRun`。
 *
 * `merge=true`：保留现有实时活动再按 `runId`、`seq` 覆盖合并（`history`/`resync`），
 * 先到实时事件不会因快照后到而丢失；`merge=false`：以快照整体替换
 * （`replace_history`），缺省视为空快照以清掉已清理历史的旧活动。
 */
function applyActivitySnapshot(
  current: Readonly<Record<number, RunActivity[]>>,
  incoming: readonly RunActivity[] | undefined,
  merge: boolean,
): Record<number, RunActivity[]> {
  const byRun = new Map<number, Map<number, RunActivity>>();
  if (merge) {
    for (const [rawRunId, activities] of Object.entries(current)) {
      const bySeq = new Map<number, RunActivity>();
      for (const activity of activities) {
        bySeq.set(activity.seq, activity);
      }
      byRun.set(Number(rawRunId), bySeq);
    }
  }
  for (const activity of incoming ?? []) {
    let bySeq = byRun.get(activity.runId);
    if (bySeq === undefined) {
      bySeq = new Map<number, RunActivity>();
      byRun.set(activity.runId, bySeq);
    }
    bySeq.set(activity.seq, activity);
  }
  const result: Record<number, RunActivity[]> = {};
  for (const [runId, bySeq] of byRun) {
    const activities = sortAndCapActivities(bySeq);
    if (activities.length > 0 || merge) {
      result[runId] = activities;
    }
  }
  return result;
}

/** 消息状态优先级：终态（final/failed）高于流式中的占位消息。 */
const MESSAGE_STATUS_PRIORITY: Record<MessageStatus, number> = {
  streaming: 0,
  final: 1,
  failed: 1,
};

/**
 * 同一 id 的两份快照取“更新”的一份：终态优先于 streaming，
 * 同状态取内容更长的一份（流式增量只会增长）。
 *
 * 软删以清空正文表达，长度比较会丢弃删除状态：删除副本优先覆盖
 * 未删除副本，且删除状态不被更长的未删除副本“复活”。
 */
function pickNewerMessage(left: Message, right: Message): Message {
  const leftPriority = MESSAGE_STATUS_PRIORITY[left.status];
  const rightPriority = MESSAGE_STATUS_PRIORITY[right.status];
  if (leftPriority !== rightPriority) {
    return rightPriority > leftPriority ? right : left;
  }
  if (right.deletedAt != null && left.deletedAt == null) {
    return right;
  }
  if (left.deletedAt != null && right.deletedAt == null) {
    return left;
  }
  return right.content.length >= left.content.length ? right : left;
}

/**
 * 合并两份消息快照：按 id 去重、按 seq 升序。
 *
 * 历史加载完成时用它与已到达的实时消息合并，而不是直接覆盖状态；
 * 同一 id 的优先级规则见 `pickNewerMessage`。
 */
export function mergeMessages(
  current: readonly Message[],
  incoming: readonly Message[],
): Message[] {
  const byId = new Map<number, Message>();
  for (const message of current) {
    byId.set(message.id, message);
  }
  for (const message of incoming) {
    const existing = byId.get(message.id);
    byId.set(
      message.id,
      existing === undefined ? message : pickNewerMessage(existing, message),
    );
  }
  return [...byId.values()].sort((a, b) => a.seq - b.seq);
}

/**
 * 事件是否属于当前房间。契约要求所有事件都带 `roomId`，
 * 切换房间后旧连接可能仍投递事件，必须在此丢弃。
 */
export function isEventForRoom(
  event: RoomEvent,
  roomId: number | null,
): boolean {
  return roomId !== null && event.roomId === roomId;
}

/**
 * 从落库消息重建"仍在运行"的登记。
 *
 * 只有 `streaming` 消息代表运行未结束；断线期间完成的运行已经没有
 * `message_final` 可达，重同步后必须按服务端事实清掉，避免幽灵运行。
 */
export function collectStreamingRuns(
  messages: readonly Message[],
  previousRuns: Readonly<Record<number, ActiveRun>> = {},
): {
  runs: Record<number, ActiveRun>;
  byMessage: Record<number, number>;
} {
  const runs: Record<number, ActiveRun> = {};
  const byMessage: Record<number, number> = {};
  for (const message of messages) {
    if (
      message.status !== "streaming" ||
      message.runId === null ||
      message.senderAgentId === null
    ) {
      continue;
    }
    runs[message.runId] = {
      runId: message.runId,
      agentId: message.senderAgentId,
      messageId: message.id,
      // createdAt 会锚定到首片内容时刻；运行起点优先取服务端关联运行时间，
      // 其次保留本会话已登记的起点，最后才回退消息时间。
      startedAt:
        message.runStartedAt ??
        previousRuns[message.runId]?.startedAt ??
        message.createdAt,
    };
    byMessage[message.id] = message.runId;
  }
  return { runs, byMessage };
}

const REFRESH_ALL: RoomChatEffect[] = [
  { kind: "refresh", target: "context" },
  { kind: "refresh", target: "queue" },
  { kind: "refresh", target: "files" },
];

/** 房间聊天状态机：把实时事件与历史快照折算成新状态和副作用。 */
export function roomChatReducer(
  state: RoomChatState,
  action: RoomChatAction,
): RoomChatResult {
  switch (action.kind) {
    case "reset":
      return { state: initialRoomChatState, effects: [] };
    case "dismiss_suggestion":
      return state.suggestion === null && state.pendingSuggestion === null
        ? { state, effects: [] }
        : {
            state: { ...state, suggestion: null, pendingSuggestion: null },
            effects: [],
          };
    case "history": {
      const merged = mergeMessages(state.messages, action.messages);
      const { runs } = collectStreamingRuns(merged, state.activeRuns);
      return {
        state: {
          ...state,
          messages: merged,
          activeRuns: runs,
          activitiesByRun: applyActivitySnapshot(
            state.activitiesByRun,
            action.activities,
            true,
          ),
          ...applyHistorySuggestion(state, merged),
        },
        effects: [],
      };
    }
    case "replace_history": {
      const { runs } = collectStreamingRuns(action.messages, state.activeRuns);
      return {
        state: {
          ...state,
          messages: action.messages,
          activeRuns: runs,
          activitiesByRun: applyActivitySnapshot(
            state.activitiesByRun,
            action.activities,
            false,
          ),
          ...applyHistorySuggestion(state, action.messages),
        },
        effects: [],
      };
    }
    case "mark_seen":
      return state.unseenCount === 0
        ? { state, effects: [] }
        : { state: { ...state, unseenCount: 0 }, effects: [] };
    case "unseen_sync": {
      const count = Math.max(0, Math.trunc(action.count));
      return state.unseenCount === count
        ? { state, effects: [] }
        : { state: { ...state, unseenCount: count }, effects: [] };
    }
    case "resync":
      return applyResync(state, action.messages, action.activities);
    case "restore_suggestion":
      // 补拉通常先于历史返回：消息还没到时先暂存，等 history 到达再判断过期。
      return {
        state:
          state.messages.length === 0
            ? {
                ...state,
                pendingSuggestion: pickNewerSuggestion(
                  state.pendingSuggestion,
                  action.suggestion,
                ),
              }
            : {
                ...state,
                suggestion: pruneStaleSuggestion(
                  pickNewerSuggestion(state.suggestion, action.suggestion),
                  state.messages,
                ),
              },
        effects: [],
      };
    case "interactions_restored": {
      const pendingInteractions: Record<string, PendingInteraction> =
        action.replace ? {} : { ...state.pendingInteractions };
      for (const entry of action.pending) {
        pendingInteractions[entry.request.id] = entry;
      }
      const orphanedInteractions: Record<number, InteractionRecord> =
        action.replace ? {} : { ...state.orphanedInteractions };
      for (const entry of action.orphaned ?? []) {
        orphanedInteractions[entry.id] = entry;
      }
      return {
        state: { ...state, pendingInteractions, orphanedInteractions },
        effects: [],
      };
    }
    case "interaction_removed": {
      if (!(action.interactionId in state.orphanedInteractions)) {
        return { state, effects: [] };
      }
      const orphanedInteractions = { ...state.orphanedInteractions };
      delete orphanedInteractions[action.interactionId];
      return { state: { ...state, orphanedInteractions }, effects: [] };
    }
    case "event":
      return applyEvent(state, action);
  }
}

function applyResync(
  state: RoomChatState,
  messages: Message[] | null,
  activities: readonly RunActivity[] | undefined,
): RoomChatResult {
  // 页面级重拉即使消息拉取失败也必须执行：讨论/委派可能同样断线过。
  const effects: RoomChatEffect[] = [...REFRESH_ALL, { kind: "resync" }];
  if (messages === null) {
    return { state, effects };
  }
  const merged = mergeMessages(state.messages, messages);
  const { runs, byMessage } = collectStreamingRuns(merged, state.activeRuns);
  return {
    state: {
      ...state,
      messages: merged,
      activeRuns: runs,
      runIdByMessageId: byMessage,
      // 历史快照与先到的实时事件按 runId/seq 合并；拉取失败时保留现有活动。
      activitiesByRun: applyActivitySnapshot(
        state.activitiesByRun,
        activities,
        true,
      ),
      ...applyHistorySuggestion(state, merged),
    },
    effects,
  };
}

function applyEvent(
  state: RoomChatState,
  action: Extract<RoomChatAction, { kind: "event" }>,
): RoomChatResult {
  const { event, roomId, atBottom, now } = action;

  // 丢弃跨房间的过期事件：它们不属于当前页面展示的消息列表。
  if (!isEventForRoom(event, roomId)) {
    return { state, effects: [] };
  }

  // 状态快照由页面持有；聊天面板只上抛，不自留副本。
  if (event.type === "state_changed") {
    return { state, effects: [{ kind: "state", state: event.state }] };
  }

  // 运行活动优先按实时事件累积，历史快照通过 history/resync/replace_history 补齐；
  // 按 runId + seq 有序合并，供时间线活动组消费。房间未启用活动组时丢弃以保持渲染量。
  if (event.type === "run_activity") {
    if (action.collectActivities !== true) {
      return { state, effects: [] };
    }
    const { activity } = event;
    const current = state.activitiesByRun[activity.runId] ?? [];
    return {
      state: {
        ...state,
        activitiesByRun: {
          ...state.activitiesByRun,
          [activity.runId]: mergeRunActivities(current, activity),
        },
      },
      effects: [],
    };
  }

  // 待审批：同 id 重复投递保持后者；结果事件按 id 移除。
  if (event.type === "interaction_requested") {
    return {
      state: {
        ...state,
        pendingInteractions: {
          ...state.pendingInteractions,
          [event.request.id]: { runId: event.runId, request: event.request },
        },
      },
      effects: [],
    };
  }

  if (event.type === "interaction_resolved") {
    if (!(event.interactionId in state.pendingInteractions)) {
      return { state, effects: [] };
    }
    const pendingInteractions = { ...state.pendingInteractions };
    delete pendingInteractions[event.interactionId];
    return { state: { ...state, pendingInteractions }, effects: [] };
  }

  // 纯聊天历史已清理（可能来自其它标签页），整体重拉列表。
  if (event.type === "history_cleared") {
    return {
      state,
      effects: [...REFRESH_ALL, { kind: "reload_messages" }],
    };
  }

  // 反应只替换目标消息的 reactions，不动正文与运行状态。
  if (event.type === "message_reactions_changed") {
    return {
      state: {
        ...state,
        messages: state.messages.map((item) =>
          item.id === event.messageId
            ? { ...item, reactions: event.reactions }
            : item,
        ),
      },
      effects: [],
    };
  }

  // 新建议按 runId 单调接受，并与消息快照对齐：run_started 之后旧运行
  // 晚到的建议（runId 已不是最后一条回复）不再展示。
  if (event.type === "suggestion_updated") {
    if (state.messages.length === 0) {
      // 历史未到：先暂存，等 history 到达后再判断过期。
      return {
        state: {
          ...state,
          pendingSuggestion: pickNewerSuggestion(
            state.pendingSuggestion,
            event.suggestion,
          ),
        },
        effects: [],
      };
    }
    const incoming = pruneStaleSuggestion(event.suggestion, state.messages);
    if (incoming === null) {
      return { state, effects: [] };
    }
    const current = pickNewerSuggestion(
      state.suggestion,
      state.pendingSuggestion,
    );
    if (current !== null && current.runId > incoming.runId) {
      return { state, effects: [] };
    }
    return {
      state: { ...state, suggestion: incoming, pendingSuggestion: null },
      effects: [],
    };
  }

  // 执行器汇报驱动任务状态：服务端已落库并通过 state_changed 广播任务；
  // 聊天状态本身不需要增量动作。
  if (event.type === "run_report") {
    return { state, effects: [] };
  }

  if (event.type === "run_started") {
    const threadRun = event.message.threadRootId != null;
    return {
      state: {
        ...state,
        messages: mergeMessages(state.messages, [event.message]),
        activeRuns: {
          ...state.activeRuns,
          [event.runId]: {
            runId: event.runId,
            agentId: event.agentId,
            messageId: event.messageId,
            startedAt: now,
          },
        },
        runIdByMessageId: {
          ...state.runIdByMessageId,
          [event.messageId]: event.runId,
        },
        activitiesByRun: {
          ...state.activitiesByRun,
          [event.runId]: [],
        },
        // 话题运行不进入主线播报，也不清掉主线的建议。
        ...(threadRun
          ? {}
          : {
              announcement: "成员开始回复",
              suggestion: null,
              pendingSuggestion: null,
            }),
      },
      effects: [{ kind: "refresh", target: "queue" }],
    };
  }

  // 同一运行进入新阶段：登记新消息，运行状态保持不变。
  if (event.type === "message_started") {
    return {
      state: {
        ...state,
        messages: mergeMessages(state.messages, [event.message]),
        runIdByMessageId: {
          ...state.runIdByMessageId,
          [event.message.id]: event.runId,
        },
      },
      effects: [],
    };
  }

  if (event.type === "message_delta") {
    return {
      state: {
        ...state,
        messages: state.messages.map((item) =>
          item.id === event.messageId
            ? {
                ...item,
                content: item.content + event.text,
                ...(event.createdAt !== undefined
                  ? { createdAt: event.createdAt }
                  : {}),
              }
            : item,
        ),
      },
      effects: [],
    };
  }

  if (event.type === "message_deleted") {
    // 静默运行的占位回复已由服务端撤回：移除消息并清掉对应运行态，
    // 避免空气泡与幽灵「运行中」。
    const deletedRunId =
      event.runId ?? state.runIdByMessageId[event.messageId] ?? null;
    const activeRuns = { ...state.activeRuns };
    if (deletedRunId !== null) {
      delete activeRuns[deletedRunId];
    }
    const runIdByMessageId = { ...state.runIdByMessageId };
    delete runIdByMessageId[event.messageId];
    return {
      state: {
        ...state,
        messages: state.messages.filter((item) => item.id !== event.messageId),
        activeRuns,
        runIdByMessageId,
      },
      effects: [],
    };
  }

  // message_final：progress 只落定阶段消息；reply 才结束整个运行。
  const finishedRunId =
    event.message.runId ?? state.runIdByMessageId[event.message.id] ?? null;
  const finishedRun =
    finishedRunId === null ? undefined : state.activeRuns[finishedRunId];

  let next = state;
  if (event.message.kind === "reply" && finishedRunId !== null) {
    // 运行已落定 reply：服务端随后会把仍 pending 的审批标为无主并广播；
    // 这里本地兜底移除该运行的卡片，广播丢失或重连时也不残留不可应答项。
    const pendingInteractions: Record<string, PendingInteraction> = {};
    for (const [id, entry] of Object.entries(state.pendingInteractions)) {
      if (entry.runId !== finishedRunId) {
        pendingInteractions[id] = entry;
      }
    }
    next = { ...state, pendingInteractions };
  }
  if (finishedRun !== undefined && event.message.kind === "reply") {
    const activeRuns = { ...state.activeRuns };
    delete activeRuns[finishedRunId!];
    next = {
      ...next,
      activeRuns,
      runDurations: {
        ...next.runDurations,
        [finishedRunId!]: now - finishedRun.startedAt,
      },
    };
  }

  if (event.message.kind === "reply") {
    // 用户/系统/成员的任何 final reply 都会进入历史，统一刷新估算。
    // 话题回复只进入本地消息表供检查器派生，不增加主线未读/播报。
    if (event.message.senderType === "agent") {
      if (event.message.threadRootId == null) {
        next = {
          ...next,
          announcement: "成员回复已完成",
          unseenCount: atBottom ? next.unseenCount : next.unseenCount + 1,
        };
      }
    }
    return {
      state: {
        ...next,
        messages: mergeMessages(next.messages, [event.message]),
      },
      effects: [...REFRESH_ALL],
    };
  }

  return {
    state: {
      ...next,
      messages: mergeMessages(next.messages, [event.message]),
    },
    effects: [],
  };
}
