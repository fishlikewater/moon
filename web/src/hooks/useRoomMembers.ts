import { useMemo } from "react";
import type { Agent, Room } from "@moon/shared";

export interface RoomMember {
  id: number;
  name: string;
  builtinRole: Agent["builtinRole"];
}

export interface UseRoomMembersOptions {
  room: Room | null;
  agents: Agent[];
  agentNameById: Map<number, string>;
}

/** 房间成员派生：主持人优先排序、mention 名称与上下文 agent 选择。 */
export function useRoomMembers({
  room,
  agents,
  agentNameById,
}: UseRoomMembersOptions) {
  const members = useMemo<RoomMember[]>(
    () =>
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

  return { members, mentionNames, builtinModerator, contextAgentId };
}
