import { useCallback, useEffect, useMemo, useState } from "react";
import type { Message } from "@moon/shared";
import {
  filterMessages,
  groupMessages,
  type MessageFilter,
} from "../components/messageView";
import { mainlineMessages as toMainline } from "../features/room/threadView";
import type { ActiveRun } from "./roomChatReducer";

export interface UseRoomMessageViewOptions {
  messages: Message[];
  moderatorId: number | null;
  agentNameById: Map<number, string>;
  activeRuns: Record<number, ActiveRun>;
  runningCount: number;
  /** 来自 useRoomChat：筛选变化后回到最新。 */
  resetStick: () => void;
}

/** 房间消息视图：筛选状态、发送者名、消息索引、分组与运行列表。 */
export function useRoomMessageView({
  messages,
  moderatorId,
  agentNameById,
  activeRuns,
  runningCount,
  resetStick,
}: UseRoomMessageViewOptions) {
  const [messageFilter, setMessageFilter] = useState<MessageFilter>("all");
  const [agentFilter, setAgentFilter] = useState<number | null>(null);
  const [now, setNow] = useState(() => Date.now());

  /** 消息筛选：类别与成员两个轴，切换一轴会清掉另一轴。 */
  const changeMessageFilter = (filter: MessageFilter) => {
    setMessageFilter(filter);
    setAgentFilter(null);
  };
  const changeAgentFilter = (agentId: number | null) => {
    setAgentFilter(agentId);
    if (agentId !== null) {
      setMessageFilter("all");
    }
  };
  /** 房间重载：回到“全部消息”。 */
  const resetFilters = useCallback(() => {
    setMessageFilter("all");
    setAgentFilter(null);
  }, []);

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

  const mainlineMessages = useMemo(() => toMainline(messages), [messages]);
  const visibleMessages = useMemo(
    () =>
      filterMessages(mainlineMessages, messageFilter, {
        moderatorId,
        agentId: agentFilter,
      }),
    [mainlineMessages, messageFilter, agentFilter, moderatorId],
  );
  const groupedMessages = useMemo(
    () => groupMessages(visibleMessages),
    [visibleMessages],
  );

  const runningRuns = useMemo(
    () =>
      Object.values(activeRuns).map((run) => ({
        ...run,
        name: agentNameById.get(run.agentId) ?? `#${run.agentId}`,
        elapsedMs: Math.max(0, now - run.startedAt),
      })),
    [activeRuns, agentNameById, now],
  );

  return {
    now,
    messageFilter,
    agentFilter,
    changeMessageFilter,
    changeAgentFilter,
    resetFilters,
    senderName,
    messageById,
    mainlineMessages,
    groupedMessages,
    runningRuns,
  };
}
