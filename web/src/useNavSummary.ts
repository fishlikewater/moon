import { useEffect, useState } from "react";
import type { Agent, InboxCounts, Room, RoomOverview } from "@moon/shared";
import { api } from "./api/client";
import { sortRooms } from "./pages/roomList";

let pendingAgents: Promise<Agent[]> | undefined;

export function loadSidebarAgents(): Promise<Agent[]> {
  pendingAgents ??= api.agents.list().finally(() => {
    pendingAgents = undefined;
  });
  return pendingAgents;
}

export interface NavSummary {
  agentCount: number | null;
  roomCount: number | null;
  recentRooms: Room[];
  /** 房间 id → 服务端概览；概览失败时为空对象，侧栏不显示状态徽标。 */
  roomOverviews: Record<number, RoomOverview>;
  /** 收件箱「需要你」计数；失败时保持 null，侧栏显示 —。 */
  inboxNeedsYou: number | null;
}

interface NavSummaryDeps {
  listAgents: () => Promise<Agent[]>;
  listRooms: () => Promise<Room[]>;
  getOverview: () => Promise<RoomOverview[]>;
  getInboxCounts: () => Promise<InboxCounts>;
}

const EMPTY_SUMMARY: NavSummary = {
  agentCount: null,
  roomCount: null,
  recentRooms: [],
  roomOverviews: {},
  inboxNeedsYou: null,
};

/** 侧栏计数刷新间隔；与收件箱页保持一致。 */
export const NAV_SUMMARY_REFRESH_MS = 30_000;

/**
 * 并发读取侧栏需要的列表与收件箱计数；任一失败只影响对应区块。
 *
 * 返回 null 表示该数据不可用，界面显示为 `—` 而不是整页错误。
 */
export async function loadNavSummary(
  deps: NavSummaryDeps = {
    listAgents: loadSidebarAgents,
    listRooms: api.rooms.list,
    getOverview: api.rooms.overview,
    getInboxCounts: api.inbox.counts,
  },
): Promise<NavSummary> {
  const [agents, rooms, overviews, inboxCounts] = await Promise.allSettled([
    Promise.resolve().then(() => deps.listAgents()),
    Promise.resolve().then(() => deps.listRooms()),
    Promise.resolve().then(() => deps.getOverview()),
    Promise.resolve().then(() => deps.getInboxCounts()),
  ]);
  const roomOverviews =
    overviews.status === "fulfilled"
      ? Object.fromEntries(
          overviews.value.map((item) => [item.room.id, item]),
        )
      : {};

  return {
    agentCount: agents.status === "fulfilled" ? agents.value.length : null,
    roomCount: rooms.status === "fulfilled" ? rooms.value.length : null,
    recentRooms:
      rooms.status === "fulfilled"
        ? sortRooms(rooms.value, "activity").slice(0, 5)
        : [],
    roomOverviews,
    inboxNeedsYou:
      inboxCounts.status === "fulfilled" ? inboxCounts.value.needsYou : null,
  };
}

/**
 * 路由变化时刷新侧栏摘要；收件箱计数每 30 秒单独刷新。
 *
 * 计数失败保留上一次值，避免侧栏在短暂网络抖动时闪成不可用。
 */
export function useNavSummary(pathname: string): NavSummary {
  const [summary, setSummary] = useState<NavSummary>(EMPTY_SUMMARY);

  useEffect(() => {
    let cancelled = false;
    let sequence = 0;
    let lastCount = 0;
    void loadNavSummary().then((next) => {
      if (!cancelled) {
        setSummary((current) => lastCount > 0
          ? { ...next, inboxNeedsYou: current.inboxNeedsYou }
          : next);
      }
    });
    const timer = window.setInterval(() => {
      const request = ++sequence;
      void api.inbox
        .counts()
        .then((counts) => {
          if (!cancelled && request > lastCount) {
            lastCount = request;
            setSummary((current) => ({
              ...current,
              inboxNeedsYou: counts.needsYou,
            }));
          }
        })
        .catch(() => {
          // 计数失败保留上一次值。
        });
    }, NAV_SUMMARY_REFRESH_MS);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [pathname]);

  return summary;
}
