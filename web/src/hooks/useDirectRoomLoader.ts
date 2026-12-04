import { useEffect, useState } from "react";
import type { Agent, Room } from "@moon/shared";
import { api, errorMessage } from "../api/client";
import { useRoomChrome } from "../components/layout/roomChrome";

/** 解析直聊路由里的房间号：只接受正整数。 */
export function parseRoomId(raw: string | undefined): number | null {
  if (raw === undefined || !/^\d+$/.test(raw)) {
    return null;
  }
  const value = Number(raw);
  return Number.isSafeInteger(value) && value > 0 ? value : null;
}

export interface DirectRoomLoader {
  room: Room | null;
  setRoom: (room: Room | null) => void;
  agent: Agent | null;
  loading: boolean;
  error: string | null;
  setError: (error: string | null) => void;
}

/**
 * 直聊房间与成员加载：直聊是隐藏单成员房间，按房间号在直聊列表里定位后解析唯一成员。
 *
 * 顶栏身份只依赖 agent；加载与错误文案保持不变，便于页面直接渲染。
 */
export function useDirectRoomLoader(roomId: number | null): DirectRoomLoader {
  const { setChrome } = useRoomChrome();
  const [room, setRoom] = useState<Room | null>(null);
  const [agent, setAgent] = useState<Agent | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  // 直聊与智能体一一对应：从直聊列表里按 id 找到房间，再解析唯一成员。
  useEffect(() => {
    if (roomId === null) {
      setLoading(false);
      setError("非法的直聊地址");
      return;
    }

    let cancelled = false;
    setLoading(true);
    setError(null);
    setRoom(null);
    setAgent(null);
    void (async () => {
      try {
        const [directRooms, agents] = await Promise.all([
          // 归档直聊仍可打开，定位时不能只取活跃房间。
          api.rooms.list("direct", "all"),
          api.agents.list(),
        ]);
        if (cancelled) {
          return;
        }
        const found = directRooms.find((candidate) => candidate.id === roomId);
        if (found === undefined) {
          setError("直聊不存在或已被删除");
          return;
        }
        const memberId = found.memberIds[0];
        const member =
          memberId === undefined
            ? null
            : (agents.find((candidate) => candidate.id === memberId) ?? null);
        if (member === null) {
          setError("直聊成员不存在");
          return;
        }
        setRoom(found);
        setAgent(member);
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

  // 顶栏只显示智能体身份；状态与操作收进右侧图标栏和抽屉。
  useEffect(() => {
    setChrome(
      agent === null
        ? null
        : {
            title: `与 ${agent.name} 对话`,
            backTo: "/agents",
            backLabel: "返回智能体",
          },
    );
    return () => setChrome(null);
  }, [agent, setChrome]);

  return { room, setRoom, agent, loading, error, setError };
}
